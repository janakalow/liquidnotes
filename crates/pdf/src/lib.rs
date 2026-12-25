//! PDF loading, rendering and text, in the background.
//!
//! The rest of the app only sees the types in this file. PDFium itself is
//! confined to `engine.rs`, so another engine could replace it, and runs in a
//! separate process, started and watched by `remote.rs`.

mod engine;
mod remote;

#[doc(hidden)]
pub use remote::serve_with;
pub use remote::{serve, Host};

use liquidnote_core::{Id, PageText, Rect};
use remote::{Remote, Switch};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        mpsc::{channel, Receiver, Sender},
        Arc, Condvar, Mutex, MutexGuard,
    },
    thread::JoinHandle,
};

/// RGBA pixels, not premultiplied.
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderRequest {
    pub doc: Id,
    pub page: usize,
    /// Part of the page in points, or the whole page.
    pub crop: Option<Rect>,
    /// Pixels per point.
    pub scale: f32,
}

pub enum Event {
    /// PDFium could not be started, so nothing can be shown.
    EngineFailed(String),
    Opened {
        doc: Id,
        sizes: Vec<(f32, f32)>,
    },
    OpenFailed {
        doc: Id,
        error: String,
    },
    Text {
        doc: Id,
        page: usize,
        text: PageText,
    },
    Rendered {
        request: RenderRequest,
        image: Image,
    },
    RenderFailed {
        request: RenderRequest,
    },
}

enum Command {
    Open(Id, PathBuf),
    Close(Id),
}

#[derive(Default)]
struct Queue {
    commands: VecDeque<Command>,
    renders: Vec<RenderRequest>,
    /// Being drawn right now, so not to be queued again.
    drawing: Option<RenderRequest>,
    stop: bool,
}

/// Handle to the PDF thread. Dropping it stops the thread.
pub struct PdfService {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
    switch: Switch,
}

impl PdfService {
    /// `wake` is called after each event so the interface can repaint.
    pub fn start(host: Host, wake: impl Fn() + Send + 'static) -> Self {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (tx, events) = channel();
        let (worker_queue, switch) = (queue.clone(), Switch::default());
        let off = switch.clone();
        let thread = std::thread::spawn(move || {
            worker(|| Remote::new(host, off), &worker_queue, &tx, &wake)
        });
        Self { queue, events, thread: Some(thread), switch }
    }

    pub fn open(&self, doc: Id, path: PathBuf) {
        self.push(Command::Open(doc, path));
    }

    pub fn close(&self, doc: Id) {
        self.push(Command::Close(doc));
    }

    fn push(&self, c: Command) {
        lock(&self.queue.0).commands.push_back(c);
        self.queue.1.notify_one();
    }

    /// Replace the list of wanted images, most urgent first. Requests from an
    /// earlier call that have scrolled out of sight are simply forgotten.
    pub fn want(&self, mut renders: Vec<RenderRequest>) {
        let mut q = lock(&self.queue.0);
        renders.retain(|r| Some(*r) != q.drawing);
        if q.renders != renders {
            q.renders = renders;
            self.queue.1.notify_one();
        }
    }

    pub fn poll(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    pub fn wait(&self, timeout: std::time::Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }
}

impl Drop for PdfService {
    fn drop(&mut self) {
        lock(&self.queue.0).stop = true;
        self.queue.1.notify_one();
        // Do not wait for a page that is still being drawn.
        self.switch.turn_off();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

enum Job {
    Command(Command),
    Render(RenderRequest),
    Text(Id, usize),
}

/// Trouble in one thread must not spread to another through the lock.
fn lock(queue: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    queue.lock().unwrap_or_else(|e| e.into_inner())
}

fn worker(
    start: impl FnOnce() -> Result<Remote, String>,
    queue: &(Mutex<Queue>, Condvar),
    tx: &Sender<Event>,
    wake: &dyn Fn(),
) {
    let send = |e| {
        let _ = tx.send(e);
        wake();
    };
    let mut engine = match start() {
        Ok(e) => e,
        Err(e) => return send(Event::EngineFailed(e)),
    };
    // Pages whose text has not been read yet, done when nothing else is waiting.
    let mut unread: VecDeque<(Id, usize)> = VecDeque::new();
    loop {
        let job = {
            let mut q = lock(&queue.0);
            q.drawing = None;
            loop {
                if q.stop {
                    return;
                }
                if let Some(c) = q.commands.pop_front() {
                    break Job::Command(c);
                }
                if !q.renders.is_empty() {
                    let r = q.renders.remove(0);
                    q.drawing = Some(r);
                    break Job::Render(r);
                }
                if let Some((d, p)) = unread.pop_front() {
                    break Job::Text(d, p);
                }
                q = queue.1.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        match job {
            Job::Command(Command::Open(doc, path)) => match engine.open(doc, &path) {
                Ok(sizes) => {
                    unread.extend((0..sizes.len()).map(|p| (doc, p)));
                    send(Event::Opened { doc, sizes });
                }
                Err(error) => send(Event::OpenFailed { doc, error }),
            },
            Job::Command(Command::Close(doc)) => {
                engine.close(doc);
                unread.retain(|u| u.0 != doc);
            }
            Job::Render(request) => send(match engine.render(&request) {
                Some(image) => Event::Rendered { request, image },
                None => Event::RenderFailed { request },
            }),
            Job::Text(doc, page) => {
                let text = engine.text(doc, page).unwrap_or_default();
                send(Event::Text { doc, page, text });
            }
        }
    }
}
