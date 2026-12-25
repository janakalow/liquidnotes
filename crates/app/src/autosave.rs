//! Keeping work safe: autosave, safety copies for when the app or the computer
//! stops, and earlier versions of saved projects.

use crate::{
    app::{name_of, App, Next},
    platform, theme,
};
use eframe::egui::{self, RichText};
use liquidnote_core::{
    disk, recovery,
    store::{self, Origin},
    versions::{self, Version},
    Project,
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        mpsc::{channel, Sender},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime},
};

/// The most work that a crash can take.
const COPY_EVERY: Duration = Duration::from_secs(10);
/// Told to the app that takes over after a failure.
const RESTARTED: &str = "LIQUIDNOTE_RESTARTED";

#[derive(Default)]
pub struct Autosave {
    /// When the oldest unsaved change was made, or last saved by itself.
    since: Option<Instant>,
    /// The safety copy of the unsaved work, and what is in it.
    copy: Option<Arc<recovery::Copy>>,
    copied: Option<Project>,
    copy_due: Option<Instant>,
    writer: Writer,
    /// Whether the user knows that this project has no file yet.
    told: bool,
    /// Safety copies of earlier runs, still to be decided on.
    pub found: Vec<Found>,
}

pub struct Found {
    path: PathBuf,
    text: String,
}

/// The file on disk is not the one that was opened or saved last.
pub enum NotSaved {
    ChangedElsewhere,
    Failed(io::Error),
}

/// Earlier versions to choose from.
pub struct Versions {
    project: PathBuf,
    /// Why they are offered, if the project itself could not be opened.
    damaged: Option<String>,
    list: Vec<Version>,
}

enum Task {
    Write(Arc<recovery::Copy>, Box<Project>, Option<Origin>),
    Discard(Arc<recovery::Copy>),
}

/// Writes safety copies in the background, one after another.
struct Writer {
    tasks: Option<Sender<Task>>,
    thread: Option<JoinHandle<()>>,
    trouble: Arc<Mutex<Option<String>>>,
}

impl Default for Writer {
    fn default() -> Self {
        let (tx, rx) = channel();
        let trouble = Arc::new(Mutex::new(None));
        let report = trouble.clone();
        let thread = std::thread::spawn(move || {
            for task in rx {
                match task {
                    Task::Write(copy, project, origin) => {
                        if let Err(e) = copy.write(&project, origin) {
                            *report.lock().unwrap_or_else(|e| e.into_inner()) = Some(e.to_string());
                        }
                    }
                    Task::Discard(copy) => {
                        if let Some(c) = Arc::into_inner(copy) {
                            c.discard();
                        }
                    }
                }
            }
        });
        Self { tasks: Some(tx), thread: Some(thread), trouble }
    }
}

impl Writer {
    fn add(&self, t: Task) {
        if let Some(tasks) = &self.tasks {
            let _ = tasks.send(t);
        }
    }

    fn trouble(&self) -> Option<String> {
        self.trouble.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Wait until everything is on the disk.
    fn finish(&mut self) {
        self.tasks = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.finish();
    }
}

fn ago(t: Duration) -> String {
    let minutes = t.as_secs() / 60;
    let (n, unit) = match minutes {
        0 => return "less than a minute ago".into(),
        1..60 => (minutes, "minute"),
        60..1440 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

impl App {
    pub fn find_unsaved_work(&mut self, ctx: &egui::Context) {
        if std::env::var_os(RESTARTED).is_some() {
            self.say(ctx, "LiquidNote ran into a problem and had to restart.");
        }
        let Some(folder) = platform::recovery_folder() else { return };
        let found = recovery::left_behind(&folder).into_iter().filter_map(|path| {
            // One that cannot be read is left where it is.
            let (project, origin) = store::load_copy(&path).ok()?;
            let changed = path.metadata().and_then(|m| m.modified()).ok()?;
            let age = ago(SystemTime::now().duration_since(changed).unwrap_or_default());
            let text = match origin {
                Some(o) => format!(
                    "LiquidNote closed before the last changes to “{}” were saved. It kept a \
                     copy of them {age}.",
                    stem(&o.path)
                ),
                None => format!(
                    "“{}” was never saved before LiquidNote closed. It kept a copy {age}.",
                    name_of(&project)
                ),
            };
            Some(Found { text, path })
        });
        self.autosave.found = found.collect();
    }

    fn is_unsaved(&self) -> bool {
        let writing = self.workspace.editing.as_ref().is_some_and(|e| e.changed(&self.project));
        self.dirty || writing
    }

    /// Write the project to a file, without losing what is there now.
    pub fn write_file(&mut self, path: &Path) -> Result<(), NotSaved> {
        let old = match std::fs::read(path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(NotSaved::Failed(e)),
        };
        let same = self.path.as_deref() == Some(path);
        if let (true, Some(print), Some(old)) = (same, self.print, &old) {
            if disk::fingerprint(old) != print {
                return Err(NotSaved::ChangedElsewhere);
            }
        }
        if let (Some(old), Some(folder)) = (&old, platform::versions_folder()) {
            // The first save after opening always keeps what was there before.
            let always = !same || !self.kept_version;
            // Not being able to keep a version must not stop the save itself.
            let _ = versions::keep(&folder, path, old, always);
        }
        let print = store::save(&self.project, path).map_err(NotSaved::Failed)?;
        self.print = Some(print);
        self.kept_version = true;
        Ok(())
    }

    /// Save when work has gone unsaved for as long as the user allows.
    pub fn autosave(&mut self, ctx: &egui::Context) {
        if !self.is_unsaved() {
            self.autosave.since = None;
            self.autosave.copy_due = None;
            return;
        }
        self.copy_in_time(ctx);
        let since = *self.autosave.since.get_or_insert_with(Instant::now);
        let Some(after) = self.settings.autosave_after() else { return };
        let left = after.saturating_sub(since.elapsed());
        if !left.is_zero() {
            ctx.request_repaint_after(left);
            return;
        }
        if self.drag.is_some() || self.asking.is_some() || self.changed_elsewhere {
            // Halfway through something; the next frame will do.
            return;
        }
        self.autosave.since = Some(Instant::now());
        let Some(path) = self.path.clone() else {
            if !self.autosave.told {
                self.autosave.told = true;
                self.say(
                    ctx,
                    "Save this project to give it a file of its own. Until then, LiquidNote \
                     keeps a safety copy.",
                );
            }
            return;
        };
        match self.write_file(&path) {
            // Words still being written stay part of an edit to finish.
            Ok(()) => {
                self.dirty = false;
                self.drop_copy();
            }
            Err(NotSaved::ChangedElsewhere) => self.changed_elsewhere = true,
            Err(NotSaved::Failed(e)) => self.say(ctx, format!("Autosave did not work: {e}")),
        }
    }

    /// Whatever the preferences say, a crash should not take much work.
    fn copy_in_time(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let due = *self.autosave.copy_due.get_or_insert(now + COPY_EVERY);
        if due > now {
            ctx.request_repaint_after(due - now);
        } else if self.drag.is_none() {
            self.autosave.copy_due = Some(now + COPY_EVERY);
            ctx.request_repaint_after(COPY_EVERY);
            if let Err(e) = self.keep_copy() {
                self.say(ctx, format!("A safety copy could not be kept: {e}"));
            }
        }
        if let Some(e) = self.autosave.writer.trouble() {
            self.autosave.copied = None;
            self.say(ctx, format!("A safety copy could not be kept: {e}"));
        }
    }

    fn keep_copy(&mut self) -> io::Result<()> {
        if self.autosave.copied.as_ref() == Some(&self.project) {
            return Ok(());
        }
        let copy = match &self.autosave.copy {
            Some(c) => c.clone(),
            None => {
                let folder = platform::recovery_folder()
                    .ok_or_else(|| io::Error::other("there is no settings folder"))?;
                let c = Arc::new(recovery::Copy::new(&folder)?);
                self.autosave.copy = Some(c.clone());
                c
            }
        };
        let origin = self.path.clone().map(|path| Origin { path, print: self.print });
        let project = Box::new(self.project.clone());
        self.autosave.writer.add(Task::Write(copy, project, origin));
        self.autosave.copied = Some(self.project.clone());
        Ok(())
    }

    /// The work is in the project's own file now, or was given up on purpose.
    pub fn drop_copy(&mut self) {
        self.autosave.copied = None;
        if let Some(c) = self.autosave.copy.take() {
            self.autosave.writer.add(Task::Discard(c));
        }
    }

    pub fn finish_copies(&mut self) {
        self.autosave.writer.finish();
    }

    /// Something in the app itself went wrong. Keep the work and start afresh.
    pub fn start_afresh(&mut self) -> ! {
        let unsaved = self.is_unsaved();
        let kept = if unsaved { self.keep_copy() } else { Ok(()) };
        self.autosave.writer.finish();
        let trouble = kept.err().map(|e| e.to_string()).or(self.autosave.writer.trouble());
        // Let go of the copy, so that the next app can offer it.
        self.autosave.copy = None;
        let again = std::env::current_exe().and_then(|exe| {
            let mut next = std::process::Command::new(exe);
            next.env(RESTARTED, "1");
            // Not if it may have been opening this project that went wrong.
            if let (false, Some(p), true) =
                (unsaved, &self.path, self.started.elapsed() > Duration::from_secs(30))
            {
                next.arg(p);
            }
            next.spawn()
        });
        if let Some(e) = trouble {
            platform::show_error(&format!(
                "LiquidNote ran into a problem, and the latest changes could not be kept.\n\n{e}"
            ));
        } else if again.is_err() {
            platform::show_error(
                "LiquidNote ran into a problem and had to close. It offers any unsaved work \
                 back when you open it again.",
            );
        }
        std::process::exit(1);
    }

    pub fn recover(&mut self, ctx: &egui::Context, path: PathBuf) {
        let copy = recovery::Copy::take(path.clone());
        match (store::load_copy(&path), copy) {
            (Ok((project, origin)), Ok(copy)) => {
                let (file, print) = origin.map_or((None, None), |o| (Some(o.path), o.print));
                self.replace_project(ctx, project, file);
                self.print = print;
                self.dirty = true;
                self.autosave.copied = Some(self.project.clone());
                self.autosave.copy = Some(Arc::new(copy));
            }
            (Err(e), _) | (_, Err(e)) => {
                self.say(ctx, format!("The safety copy could not be opened: {e}"));
            }
        }
    }

    pub fn offer_unsaved_work(&mut self, ctx: &egui::Context) {
        let Some(f) = self.autosave.found.first() else { return };
        let (path, text) = (f.path.clone(), f.text.clone());
        egui::Modal::new(egui::Id::unique("unsaved-work")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading("Open your unsaved work?");
            ui.label(text);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Open it").clicked() {
                    // Any others are offered again next time.
                    self.autosave.found.clear();
                    self.ask_then(ctx, Next::Recover(path.clone()));
                }
                if ui.button("Not now").clicked() {
                    self.autosave.found.remove(0);
                }
                if ui.button("Delete the copy").clicked() {
                    self.autosave.found.remove(0);
                    if let Ok(c) = recovery::Copy::take(path.clone()) {
                        c.discard();
                    }
                }
            });
        });
    }

    /// The file was changed by another window or another computer.
    pub fn settle_change(&mut self, ctx: &egui::Context) {
        if !self.changed_elsewhere {
            return;
        }
        egui::Modal::new(egui::Id::unique("changed-elsewhere")).show(ctx, |ui| {
            ui.set_width(430.0);
            ui.heading("This project was changed somewhere else");
            ui.label(format!(
                "The file of “{}” is not as you left it. Another window or another computer may \
                 have saved it. Your own latest changes are not in the file yet.",
                self.name()
            ));
            ui.add_space(4.0);
            let note = "If you replace it, the other one is kept in File > Earlier versions.";
            ui.label(RichText::new(note).color(theme::muted()));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Save mine as a new file...").clicked() {
                    self.changed_elsewhere = false;
                    self.save(ctx, true);
                }
                if ui.button("Replace it with mine").clicked() {
                    self.changed_elsewhere = false;
                    self.print = None;
                    self.kept_version = false;
                    self.save(ctx, false);
                }
                if ui.button("Cancel").clicked() {
                    self.changed_elsewhere = false;
                }
            });
        });
    }

    /// Offer the earlier versions of a project. `damaged` says why it could
    /// not be opened, if that is the reason.
    pub fn show_versions(&mut self, project: &Path, damaged: Option<String>) {
        let folder = platform::versions_folder();
        let list = folder.map(|f| versions::list(&f, project)).unwrap_or_default();
        self.versions = Some(Versions { project: project.into(), damaged, list });
    }

    pub fn choose_version(&mut self, ctx: &egui::Context) {
        let Some(v) = &self.versions else { return };
        let (mut open, mut close) = (None, false);
        let modal = egui::Modal::new(egui::Id::unique("versions")).show(ctx, |ui| {
            ui.set_width(430.0);
            let name = stem(&v.project);
            match &v.damaged {
                Some(why) => {
                    ui.heading(format!("“{name}” could not be opened"));
                    ui.label(format!("The file has a problem: {why}."));
                }
                None => {
                    ui.heading(format!("Earlier versions of “{name}”"));
                }
            }
            ui.add_space(4.0);
            ui.label(if v.list.is_empty() {
                "There are no earlier versions of it on this computer."
            } else {
                "An earlier version opens as a new project. The file itself stays as it is."
            });
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for old in &v.list {
                    ui.horizontal(|ui| {
                        if ui.button("Open").clicked() {
                            open = Some(old.path.clone());
                        }
                        let age = SystemTime::now().duration_since(old.made).unwrap_or_default();
                        ui.label(format!("Replaced {}", ago(age)));
                    });
                }
            });
            ui.add_space(8.0);
            close = ui.button("Close").clicked();
        });
        close |= modal.should_close();
        if let Some(version) = open {
            let project = v.project.clone();
            self.versions = None;
            self.ask_then(ctx, Next::Version { version, project });
        } else if close {
            self.versions = None;
        }
    }

    pub fn open_version(&mut self, ctx: &egui::Context, version: &Path, project: &Path) {
        match versions::load(version, project) {
            Ok(p) => {
                self.replace_project(ctx, p, None);
                self.title = Some(format!("{} (earlier version)", stem(project)));
                self.dirty = true;
                self.say(ctx, "This is an earlier version. Save it to keep it.");
            }
            Err(e) => self.say(ctx, format!("That version could not be opened: {e}")),
        }
    }
}
