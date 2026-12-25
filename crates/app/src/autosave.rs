//! Saving by itself, and offering back work that was never saved.

use crate::{
    app::{name_of, App, Next},
    platform,
};
use eframe::egui;
use liquidnote_core::{recovery, store};
use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

#[derive(Default)]
pub struct Autosave {
    /// When the oldest unsaved change was made, or last saved by itself.
    since: Option<Instant>,
    /// The safety copy of a project that has no file yet.
    copy: Option<recovery::Copy>,
    /// Safety copies of earlier runs, still to be decided on.
    pub found: Vec<Found>,
}

pub struct Found {
    path: PathBuf,
    name: String,
    age: String,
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

impl App {
    pub fn find_unsaved_work(&mut self) {
        let Some(folder) = platform::recovery_folder() else { return };
        let found = recovery::left_behind(&folder).into_iter().filter_map(|path| {
            // One that cannot be read is left where it is.
            let project = store::load(&path).ok()?;
            let changed = path.metadata().and_then(|m| m.modified()).ok()?;
            let age = ago(SystemTime::now().duration_since(changed).unwrap_or_default());
            Some(Found { name: name_of(&project), age, path })
        });
        self.autosave.found = found.collect();
    }

    /// Save when work has gone unsaved for as long as the user allows.
    pub fn autosave(&mut self, ctx: &egui::Context) {
        let writing = self.workspace.editing.as_ref().is_some_and(|e| e.changed(&self.project));
        if !self.dirty && !writing {
            self.autosave.since = None;
            return;
        }
        let since = *self.autosave.since.get_or_insert_with(Instant::now);
        let Some(after) = self.settings.autosave_after() else { return };
        let left = after.saturating_sub(since.elapsed());
        if !left.is_zero() {
            ctx.request_repaint_after(left);
            return;
        }
        if self.drag.is_some() || self.asking.is_some() {
            // Halfway through something; the next frame will do.
            return;
        }
        self.autosave.since = Some(Instant::now());
        if let Some(path) = &self.path {
            match store::save(&self.project, path) {
                // Words still being written stay part of an edit to finish.
                Ok(()) => self.dirty = false,
                Err(e) => self.say(ctx, format!("Autosave did not work: {e}")),
            }
            return;
        }
        let first = self.autosave.copy.is_none();
        match self.keep_copy() {
            Ok(()) if first => self.say(
                ctx,
                "Autosave kept a safety copy. Save this project to give it a file of its own.",
            ),
            Ok(()) => {}
            Err(e) => self.say(ctx, format!("Autosave did not work: {e}")),
        }
    }

    fn keep_copy(&mut self) -> std::io::Result<()> {
        if self.autosave.copy.is_none() {
            let folder = platform::recovery_folder()
                .ok_or_else(|| std::io::Error::other("there is no settings folder"))?;
            self.autosave.copy = Some(recovery::Copy::new(&folder)?);
        }
        match &self.autosave.copy {
            Some(c) => c.write(&self.project),
            None => Ok(()),
        }
    }

    /// The project has its own file now, or was given up on purpose.
    pub fn drop_copy(&mut self) {
        if let Some(c) = self.autosave.copy.take() {
            c.discard();
        }
    }

    pub fn recover(&mut self, ctx: &egui::Context, path: PathBuf) {
        let copy = recovery::Copy::take(path.clone());
        match (store::load(&path), copy) {
            (Ok(project), Ok(copy)) => {
                self.replace_project(ctx, project, None);
                self.dirty = true;
                self.autosave.copy = Some(copy);
            }
            (Err(e), _) | (_, Err(e)) => {
                self.say(ctx, format!("The safety copy could not be opened: {e}"));
            }
        }
    }

    pub fn offer_unsaved_work(&mut self, ctx: &egui::Context) {
        let Some(f) = self.autosave.found.first() else { return };
        let (path, text) = (
            f.path.clone(),
            format!(
                "“{}” was never saved before LiquidNote closed. Autosave kept a copy {}.",
                f.name, f.age
            ),
        );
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
}
