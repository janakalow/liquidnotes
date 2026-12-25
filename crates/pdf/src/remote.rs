//! Runs PDFium in a process of its own. A damaged PDF can crash PDFium, and
//! nothing can catch that from inside the same process. Here it only ends the
//! helper, which is started again without the page that caused it.
//!
//! Every message is a length and JSON, then a length and raw bytes.

use crate::{engine::Engine, Image, RenderRequest};
use liquidnote_core::{Id, PageText, Rect};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    ffi::OsString,
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc::{channel, Receiver, RecvTimeoutError, TryRecvError},
        Arc, Mutex, MutexGuard,
    },
    time::Duration,
};

/// How to start the helper: a program that calls [`crate::serve`].
#[derive(Clone)]
pub struct Host {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

/// No page should take this long, so PDFium must be stuck.
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Serialize, Deserialize)]
enum Ask {
    Open { doc: Id, path: PathBuf },
    Close { doc: Id },
    Render { doc: Id, page: usize, crop: Option<Rect>, scale: f32 },
    Text { doc: Id, page: usize },
}

#[derive(Serialize, Deserialize)]
enum Answer {
    Ready(Result<(), String>),
    Opened(Result<Vec<(f32, f32)>, String>),
    Closed,
    /// Width and height; the pixels follow as bytes.
    Image(Option<(usize, usize)>),
    Text(Option<PageText>),
}

fn send(to: &mut impl Write, message: &impl Serialize, bytes: &[u8]) -> io::Result<()> {
    let json = serde_json::to_vec(message)?;
    for part in [&json[..], bytes] {
        to.write_all(&(part.len() as u32).to_le_bytes())?;
        to.write_all(part)?;
    }
    to.flush()
}

fn receive<T: for<'a> Deserialize<'a>>(from: &mut impl Read) -> io::Result<(T, Vec<u8>)> {
    let mut part = || {
        let mut n = [0; 4];
        from.read_exact(&mut n)?;
        let n = u32::from_le_bytes(n);
        if n > 1 << 30 {
            return Err(io::Error::other("not a message"));
        }
        let mut b = vec![0; n as usize];
        from.read_exact(&mut b)?;
        Ok(b)
    };
    let (json, bytes) = (part()?, part()?);
    Ok((serde_json::from_slice(&json)?, bytes))
}

/// The helper's whole life: answer until the app goes away.
pub fn serve() {
    serve_with(|_, _| {});
}

/// `before` is told what is about to be done, and to which document. Tests use
/// it to crash on purpose.
#[doc(hidden)]
pub fn serve_with(before: impl Fn(&str, Id)) {
    let mut from = BufReader::new(io::stdin().lock());
    let mut to = BufWriter::new(io::stdout().lock());
    let engine = Engine::new();
    let ready = Answer::Ready(engine.as_ref().map(|_| ()).map_err(Clone::clone));
    if send(&mut to, &ready, &[]).is_err() {
        return;
    }
    let Ok(mut engine) = engine else { return };
    while let Ok((ask, _)) = receive::<Ask>(&mut from) {
        let mut bytes = vec![];
        match &ask {
            Ask::Open { doc, .. } => before("open", *doc),
            Ask::Close { doc } => before("close", *doc),
            Ask::Render { doc, .. } => before("render", *doc),
            Ask::Text { doc, .. } => before("text", *doc),
        }
        let answer = match ask {
            Ask::Open { doc, path } => Answer::Opened(engine.open(doc, &path)),
            Ask::Close { doc } => {
                engine.close(doc);
                Answer::Closed
            }
            Ask::Render { doc, page, crop, scale } => {
                let image = engine.render(&RenderRequest { doc, page, crop, scale });
                Answer::Image(image.map(|i| {
                    bytes = i.rgba;
                    (i.width, i.height)
                }))
            }
            Ask::Text { doc, page } => Answer::Text(engine.text(doc, page)),
        };
        if send(&mut to, &answer, &bytes).is_err() {
            return;
        }
    }
}

/// Lets another thread end the helper, whatever it is doing.
#[derive(Clone, Default)]
pub struct Switch {
    off: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}

impl Switch {
    fn child(&self) -> MutexGuard<'_, Option<Child>> {
        self.child.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn end(&self) {
        if let Some(mut c) = self.child().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    pub fn turn_off(&self) {
        self.off.store(true, SeqCst);
        self.end();
    }
}

type Answers = Receiver<(Answer, Vec<u8>)>;

/// Has the same methods as [`Engine`], and never brings the app down.
pub struct Remote {
    host: Host,
    switch: Switch,
    link: Option<(ChildStdin, Answers)>,
    open: Vec<(Id, PathBuf)>,
    /// Pages that ended the helper: not to be drawn, or read, again.
    bad_images: HashSet<(Id, usize)>,
    bad_texts: HashSet<(Id, usize)>,
}

impl Remote {
    pub fn new(host: Host, switch: Switch) -> Result<Self, String> {
        let mut r = Self {
            host,
            switch,
            link: None,
            open: vec![],
            bad_images: HashSet::new(),
            bad_texts: HashSet::new(),
        };
        r.start()?;
        Ok(r)
    }

    fn start(&mut self) -> Result<(), String> {
        self.link = None;
        self.switch.end();
        let mut slot = self.switch.child();
        if self.switch.off.load(SeqCst) {
            return Err("closing".into());
        }
        let child = Command::new(&self.host.program)
            .args(&self.host.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = child.map_err(|e| format!("The PDF reader did not start: {e}"))?;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        *slot = Some(child);
        drop(slot);
        let (Some(stdin), Some(stdout)) = (stdin, stdout) else {
            return Err("The PDF reader did not start.".into());
        };
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut from = BufReader::new(stdout);
            while let Ok(m) = receive::<Answer>(&mut from) {
                if tx.send(m).is_err() {
                    return;
                }
            }
        });
        self.link = Some((stdin, rx));
        match self.answer() {
            Some((Answer::Ready(r), _)) => r,
            _ => Err("The PDF reader stopped as it started.".into()),
        }
    }

    fn answer(&mut self) -> Option<(Answer, Vec<u8>)> {
        let (_, answers) = self.link.as_ref()?;
        match answers.recv_timeout(PATIENCE) {
            Ok(a) => Some(a),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                self.link = None;
                self.switch.end();
                None
            }
        }
    }

    /// `None` means that the helper ended or got stuck over this.
    fn ask(&mut self, ask: &Ask) -> Option<(Answer, Vec<u8>)> {
        // It may have ended since the last answer, which is not this one's fault.
        let ended = |a: &Answers| matches!(a.try_recv(), Err(TryRecvError::Disconnected));
        if self.link.as_ref().is_none_or(|l| ended(&l.1)) {
            self.restart();
        }
        let (stdin, _) = self.link.as_mut()?;
        // If this fails the helper has ended, and `answer` finds that out.
        let _ = send(stdin, ask, &[]);
        self.answer()
    }

    fn restart(&mut self) {
        if self.start().is_err() {
            self.link = None;
            return;
        }
        for (doc, path) in self.open.clone() {
            let Some((stdin, _)) = self.link.as_mut() else { return };
            let _ = send(stdin, &Ask::Open { doc, path }, &[]);
            if self.answer().is_none() {
                // It opened before, so its file must have changed since.
                self.open.retain(|o| o.0 != doc);
                return self.restart();
            }
        }
    }

    pub fn open(&mut self, doc: Id, path: &Path) -> Result<Vec<(f32, f32)>, String> {
        self.close(doc);
        match self.ask(&Ask::Open { doc, path: path.into() }) {
            Some((Answer::Opened(r), _)) => {
                if r.is_ok() {
                    self.open.push((doc, path.into()));
                }
                r
            }
            _ => Err("it is damaged in a way that stops the PDF reader".into()),
        }
    }

    pub fn close(&mut self, doc: Id) {
        self.bad_images.retain(|b| b.0 != doc);
        self.bad_texts.retain(|b| b.0 != doc);
        if self.open.iter().any(|o| o.0 == doc) {
            self.open.retain(|o| o.0 != doc);
            self.ask(&Ask::Close { doc });
        }
    }

    pub fn render(&mut self, r: &RenderRequest) -> Option<Image> {
        if self.bad_images.contains(&(r.doc, r.page)) {
            return None;
        }
        let ask = Ask::Render { doc: r.doc, page: r.page, crop: r.crop, scale: r.scale };
        match self.ask(&ask) {
            Some((Answer::Image(size), rgba)) => {
                let (width, height) = size?;
                (width * height * 4 == rgba.len()).then_some(Image { width, height, rgba })
            }
            _ => {
                self.bad_images.insert((r.doc, r.page));
                None
            }
        }
    }

    pub fn text(&mut self, doc: Id, page: usize) -> Option<PageText> {
        if self.bad_texts.contains(&(doc, page)) {
            return None;
        }
        match self.ask(&Ask::Text { doc, page }) {
            Some((Answer::Text(t), _)) => t,
            _ => {
                self.bad_texts.insert((doc, page));
                None
            }
        }
    }
}
