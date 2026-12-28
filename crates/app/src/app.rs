use crate::{
    autosave::{Autosave, NotSaved},
    doc_view::{DocState, Status},
    documents::View,
    formatting::{self, Change},
    images::Images,
    pictures::{self, PasteKeys, Pictures},
    platform::{self, ALT, COMMAND},
    theme,
    workspace::WorkspaceView,
};
use eframe::egui::{self, Align2, Key, Modifiers, RichText};
use liquidnote_core::Settings;
use liquidnote_core::{
    export, model::PagePart, recent, search, store, Anchor, CardKind, Color, Document, History, Id,
    Library, Project, Rect, TextPos,
};
use liquidnote_pdf::{Event, PdfService};
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
};

/// What is selected in the document pane.
#[derive(Clone, Debug, PartialEq)]
pub enum Selection {
    Text { doc: Id, from: TextPos, to: TextPos },
    Area { doc: Id, page: usize, rect: Rect },
    Highlight(Id),
}

/// What the mouse is doing between press and release.
pub enum Drag {
    SelectText {
        from: TextPos,
    },
    SelectArea {
        page: usize,
        start: (f32, f32),
    },
    /// Start of the fold, in document y.
    Fold {
        from: f32,
    },
    /// The current selection, on its way to the workspace.
    Excerpt,
    PanDocument,
    /// A document from the list, on its way to a place among the open ones.
    Document(Id),
    PanWorkspace,
    Cards {
        ids: Vec<Id>,
        before: Box<Project>,
        moved: bool,
    },
    Resize {
        id: Id,
        before: Box<Project>,
    },
    Link(crate::links::NewLink),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Off,
    Highlights,
    Search,
}

pub struct Hit {
    pub doc: Id,
    pub page: usize,
    pub range: Range<usize>,
}

/// Something to do once unsaved changes have been dealt with.
#[derive(Clone)]
pub enum Next {
    Quit,
    New,
    Open(PathBuf),
    /// A safety copy from an earlier run.
    Recover(PathBuf),
    /// An earlier version of a project.
    Version {
        version: PathBuf,
        project: PathBuf,
    },
}

pub struct App {
    pub project: Project,
    pub history: History,
    pub dirty: bool,
    pub path: Option<PathBuf>,
    /// The fingerprint of the file at `path` when it was last read or written.
    pub print: Option<u64>,
    /// Whether an earlier version has been kept since the project was opened.
    pub kept_version: bool,
    /// The file is not as this app left it, and the user must say what to do.
    pub changed_elsewhere: bool,
    pub versions: Option<crate::autosave::Versions>,
    /// This computer's own copies of the PDFs.
    pub library: Library,
    /// What to tell about a file that was damaged or not complete.
    pub findings: Option<crate::autosave::Findings>,
    /// What to call a project that has no file yet.
    pub title: Option<String>,
    pub started: std::time::Instant,
    pub settings: Settings,
    pub show_preferences: bool,
    pub autosave: Autosave,
    pub pdf: PdfService,
    engine_error: Option<String>,
    pub docs: HashMap<Id, DocState>,
    /// Open documents, from the top down.
    pub views: Vec<View>,
    /// The open document used last.
    pub active: Option<Id>,
    /// Always draw boxes, even when a drag starts on words.
    pub box_tool: bool,
    /// The next drag from a card or a page draws a link.
    pub link_tool: bool,
    pub images: Images,
    pub pictures: Pictures,
    pub paste_keys: PasteKeys,
    /// Recent projects, and whether each is still there. Read when the menu
    /// opens, because looking for files can be slow.
    recent: Option<Vec<(PathBuf, bool)>>,
    pub selection: Option<Selection>,
    pub drag: Option<Drag>,
    /// The document the current drag began in.
    pub drag_doc: Option<Id>,
    pub focus: Focus,
    /// Points kept visible either side of each passage in Focus.
    pub context: f32,
    query: String,
    pub hits: Vec<Hit>,
    pub hit: Option<usize>,
    pub color: Color,
    pub workspace: WorkspaceView,
    message: Option<(String, f64)>,
    pub asking: Option<Next>,
    /// A workspace whose name is being typed.
    pub renaming: Option<crate::workspaces::Renaming>,
    /// A workspace to delete once the user has agreed.
    pub deleting: Option<Id>,
    quitting: bool,
    help: bool,
    shown_title: String,
}

/// Failing to remember a project must not get in the way of using it.
pub fn remember(project: &Path) {
    if let Some(list) = platform::recent_list() {
        // The new file takes the place of the old one it was made from.
        let _ = recent::remove(&list, &project.with_extension(store::OLD_EXTENSION));
        let _ = recent::add(&list, project);
    }
}

/// What a project without a file is called: after the first document added,
/// wherever it is in the list now.
pub fn name_of(project: &Project) -> String {
    let first = project.documents.iter().min_by_key(|d| d.id);
    first.map_or("Untitled".into(), |d| d.title.clone())
}

fn start_pdf(ctx: &egui::Context) -> PdfService {
    let ctx = ctx.clone();
    let program = std::env::current_exe().unwrap_or_default();
    let host = liquidnote_pdf::Host { program, args: vec![crate::PDF_HOST.into()] };
    PdfService::start(host, move || ctx.request_repaint())
}

impl App {
    pub fn new(ctx: &egui::Context, files: Vec<PathBuf>) -> Self {
        let settings = platform::settings_file().map(|f| Settings::load(&f)).unwrap_or_default();
        theme::apply(ctx, settings.dark);
        theme::set_link(settings.link_color);
        formatting::install_fonts(ctx);
        // Ctrl + and Ctrl - zoom the document here, not the whole interface.
        ctx.options_mut(|o| {
            o.zoom_with_keyboard = false;
            // About 15% for each notch of the wheel.
            o.input_options.scroll_zoom_speed = 1.0 / 350.0;
        });
        let mut app = Self {
            project: Project::default(),
            history: History::default(),
            dirty: false,
            path: None,
            print: None,
            kept_version: false,
            changed_elsewhere: false,
            versions: None,
            library: crate::autosave::start_library(),
            findings: None,
            title: None,
            started: std::time::Instant::now(),
            settings,
            show_preferences: false,
            autosave: Autosave::default(),
            pdf: start_pdf(ctx),
            engine_error: None,
            docs: HashMap::new(),
            views: Vec::new(),
            active: None,
            box_tool: false,
            link_tool: false,
            images: Images::default(),
            pictures: Pictures::default(),
            paste_keys: PasteKeys::default(),
            recent: None,
            selection: None,
            drag: None,
            drag_doc: None,
            focus: Focus::Off,
            context: 24.0,
            query: String::new(),
            hits: Vec::new(),
            hit: None,
            color: Color::default(),
            workspace: WorkspaceView::default(),
            message: None,
            asking: None,
            renaming: None,
            deleting: None,
            quitting: false,
            help: false,
            shown_title: String::new(),
        };
        let project = files.iter().any(|f| store::is_project(f));
        app.open_files(ctx, files);
        // Only looking at a PDF is nothing to save.
        app.dirty &= project;
        app.find_unsaved_work(ctx);
        app
    }

    // ---- Changing the project ----

    /// Make a change that can be undone.
    pub fn edit<R>(&mut self, change: impl FnOnce(&mut Project) -> R) -> R {
        let before = self.project.clone();
        let r = change(&mut self.project);
        self.commit(before);
        r
    }

    /// Finish a change made in steps, such as a drag, that began at `before`.
    pub fn commit(&mut self, before: Project) {
        if before != self.project {
            self.history.record(before);
            self.dirty = true;
        }
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    fn step_history(&mut self, back: bool) {
        self.workspace.finish_editing(&mut self.project, &mut self.history, &mut self.dirty);
        let done = if back {
            self.history.undo(&mut self.project)
        } else {
            self.history.redo(&mut self.project)
        };
        if done {
            self.dirty = true;
            self.selection = None;
            self.sync_documents();
        }
    }

    pub fn say(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        self.message = Some((text.into(), ctx.input(|i| i.time)));
    }

    // ---- Files ----

    pub fn open_files(&mut self, ctx: &egui::Context, files: Vec<PathBuf>) {
        let is = |p: &Path, e: &str| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(e));
        if let Some(p) = files.iter().find(|p| store::is_project(p)) {
            return self.ask_then(ctx, Next::Open(p.clone()));
        }
        let (pdfs, other): (Vec<_>, Vec<_>) = files.into_iter().partition(|p| is(p, "pdf"));
        let (images, other): (Vec<_>, Vec<_>) =
            other.into_iter().partition(|p| pictures::is_picture(p));
        if !images.is_empty() {
            self.add_picture_files(ctx, &images);
        }
        if !other.is_empty() {
            self.say(ctx, "Only PDFs, pictures and LiquidNote projects can be opened for now.");
        }
        if pdfs.is_empty() {
            return;
        }
        let mut trouble = None;
        let pdfs: Vec<_> = pdfs
            .into_iter()
            .map(|f| {
                let content = self.library.put_file(&f).map_err(|e| trouble = Some(e)).ok();
                // Absolute, so it does not depend on where the app started.
                (std::path::absolute(&f).unwrap_or(f), content)
            })
            .collect();
        if let Some(e) = trouble {
            self.say(ctx, format!("A PDF could not be copied into the project yet: {e}"));
        }
        let first =
            self.edit(|p| pdfs.into_iter().map(|(f, c)| p.add_pdf(f, c)).reduce(|first, _| first));
        self.sync_documents();
        if let Some(d) = first {
            self.show(d);
        }
    }

    /// Open and close PDFs to match the project.
    fn sync_documents(&mut self) {
        let gone: Vec<Id> =
            self.docs.keys().copied().filter(|d| self.project.document(*d).is_none()).collect();
        for d in gone {
            self.docs.remove(&d);
            self.pdf.close(d);
            self.images.forget(d);
            self.hits.retain(|h| h.doc != d);
        }
        for d in &self.project.documents {
            if !self.docs.contains_key(&d.id) {
                self.pdf.open(d.id, self.pdf_path(d));
                self.docs.insert(d.id, DocState::default());
            }
        }
        self.check_views();
    }

    /// The file to read a document from.
    fn pdf_path(&self, d: &Document) -> PathBuf {
        let copy = d.content.filter(|c| self.library.has(c)).map(|c| self.library.path(&c));
        copy.unwrap_or_else(|| d.path.clone())
    }

    pub fn replace_project(
        &mut self,
        ctx: &egui::Context,
        project: Project,
        path: Option<PathBuf>,
    ) {
        self.drop_copy();
        // A fresh PDF thread, so no late answer about the old project arrives.
        self.pdf = start_pdf(ctx);
        self.images = Images::default();
        self.pictures = Pictures::default();
        self.docs.clear();
        self.views.clear();
        self.active = None;
        self.project = project;
        self.path = path;
        self.print = None;
        self.kept_version = false;
        self.changed_elsewhere = false;
        self.findings = None;
        self.title = None;
        self.history = History::default();
        self.dirty = false;
        self.selection = None;
        self.drag = None;
        self.link_tool = false;
        self.focus = Focus::Off;
        self.query.clear();
        self.hits.clear();
        self.hit = None;
        self.workspace = WorkspaceView::default();
        self.renaming = None;
        self.deleting = None;
        self.sync_documents();
    }

    fn has_project(&self) -> bool {
        self.path.is_some() || self.dirty || self.project != Project::default()
    }

    /// Leaves the app open with nothing in it.
    fn close_project(&mut self, ctx: &egui::Context) {
        if self.has_project() {
            self.ask_then(ctx, Next::New);
        }
    }

    pub fn ask_then(&mut self, ctx: &egui::Context, next: Next) {
        self.finish_renaming();
        self.workspace.finish_editing(&mut self.project, &mut self.history, &mut self.dirty);
        if self.dirty {
            self.asking = Some(next);
        } else {
            self.proceed(ctx, next);
        }
    }

    fn proceed(&mut self, ctx: &egui::Context, next: Next) {
        match next {
            Next::Quit => {
                self.drop_copy();
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Next::Recover(path) => self.recover(ctx, path),
            Next::Version { version, project } => self.open_version(ctx, &version, &project),
            Next::New => self.replace_project(ctx, Project::default(), None),
            Next::Open(path) => match store::open(&path, &self.library, None) {
                Ok(o) => {
                    let path = std::path::absolute(&path).unwrap_or(path);
                    self.show_opened(ctx, o, path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                    let path = std::path::absolute(&path).unwrap_or(path);
                    self.show_versions(&path, Some(e.to_string()));
                }
                Err(e) => self.say(ctx, format!("{} could not be opened: {e}", path.display())),
            },
        }
    }

    pub fn name(&self) -> String {
        let from_path = self.path.as_deref().and_then(Path::file_stem);
        let from_path = from_path.map(|s| s.to_string_lossy().into_owned());
        from_path.or(self.title.clone()).unwrap_or_else(|| name_of(&self.project))
    }

    /// Returns whether the project is now safely on disk.
    pub fn save(&mut self, ctx: &egui::Context, choose: bool) -> bool {
        self.finish_renaming();
        self.workspace.finish_editing(&mut self.project, &mut self.history, &mut self.dirty);
        let path = match &self.path {
            Some(p) if !choose => p.clone(),
            _ => match platform::save_as("LiquidNote project", store::EXTENSION, &self.name()) {
                Some(p) => p,
                None => return false,
            },
        };
        match self.write_file(&path, false) {
            Ok(absent) => {
                let mut text = format!("Saved to {}", path.display());
                if !absent.is_empty() {
                    text = format!("Saved without {}, not found.", absent.join(", "));
                }
                self.say(ctx, text);
                remember(&path);
                self.drop_copy();
                self.path = Some(path);
                self.dirty = false;
                true
            }
            Err(NotSaved::ChangedElsewhere) => {
                self.changed_elsewhere = true;
                false
            }
            Err(NotSaved::Failed(e)) => {
                self.say(ctx, format!("Not saved: {e}"));
                false
            }
        }
    }

    fn recent_menu(&mut self, ui: &mut egui::Ui) {
        let recent = self.recent.get_or_insert_with(|| {
            let all = platform::recent_list().map(|l| recent::load(&l)).unwrap_or_default();
            all.into_iter().map(|p| (p.is_file(), p)).map(|(there, p)| (p, there)).collect()
        });
        let current = self.path.clone();
        let others: Vec<_> =
            recent.iter().filter(|(p, _)| Some(p) != current.as_ref()).cloned().collect();
        if others.is_empty() {
            ui.add_enabled(false, egui::Button::new("No other recent projects"));
            return;
        }
        let mut open = None;
        for (path, there) in others {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            let folder = path.parent().and_then(Path::file_name).unwrap_or_default();
            let note = if there { folder.to_string_lossy() } else { "not found".into() };
            let name = RichText::new(name);
            let name = if there { name } else { name.color(theme::muted()) };
            let b = ui.add(egui::Button::new(name).shortcut_text(note));
            if b.on_hover_text(path.display().to_string()).clicked() {
                open = Some(path);
            }
        }
        ui.separator();
        if ui.button("Clear this list").clicked() {
            if let Some(list) = platform::recent_list() {
                let _ = recent::clear(&list);
            }
        }
        let Some(path) = open else { return };
        let ctx = &ui.ctx().clone();
        if path.is_file() {
            self.ask_then(ctx, Next::Open(path));
        } else {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            let text = format!("“{name}” was moved, renamed or deleted, so it left this list.");
            self.say(ctx, text);
            if let Some(list) = platform::recent_list() {
                let _ = recent::remove(&list, &path);
            }
        }
    }

    fn export(&mut self, ctx: &egui::Context) {
        self.finish_renaming();
        self.workspace.finish_editing(&mut self.project, &mut self.history, &mut self.dirty);
        let name = self.name();
        if let Some(p) = platform::save_as("Markdown", "md", &name) {
            // Pictures go in a folder beside the text.
            let stem = p.file_stem().unwrap_or_default().to_string_lossy();
            let folder = format!("{stem} pictures");
            let text = export::markdown(&self.project, &name, &folder);
            let folder = p.with_file_name(folder);
            let write = || {
                let pictures = export::pictures(&self.project);
                if !pictures.is_empty() {
                    std::fs::create_dir_all(&folder)?;
                }
                for (name, data) in pictures {
                    std::fs::write(folder.join(name), data)?;
                }
                std::fs::write(&p, text)
            };
            match write() {
                Ok(()) => self.say(ctx, format!("Exported to {}", p.display())),
                Err(e) => self.say(ctx, format!("Not exported: {e}")),
            }
        }
    }

    /// Point a document whose file has moved at its new place.
    pub fn locate(&mut self, ctx: &egui::Context, doc: Id) {
        let Some(path) = platform::pick_pdf() else { return };
        let content = match self.library.put_file(&path) {
            Ok(c) => Some(c),
            Err(e) => {
                self.say(ctx, format!("The PDF could not be copied into the project yet: {e}"));
                None
            }
        };
        self.edit(|p| {
            if let Some(d) = p.documents.iter_mut().find(|d| d.id == doc) {
                (d.path, d.content) = (path, content);
            }
        });
        self.pdf.close(doc);
        if let Some(d) = self.project.document(doc) {
            self.pdf.open(doc, self.pdf_path(d));
        }
        self.docs.insert(doc, DocState::default());
    }

    pub fn remove_document(&mut self, doc: Id) {
        self.edit(|p| p.remove_document(doc));
        self.selection = None;
        self.sync_documents();
    }

    fn poll_pdf(&mut self, ctx: &egui::Context) {
        while let Some(e) = self.pdf.poll() {
            match e {
                Event::EngineFailed(e) => self.engine_error = Some(e),
                Event::Opened { doc, sizes } => {
                    if let Some(d) = self.docs.get_mut(&doc) {
                        d.opened(sizes);
                    }
                }
                Event::OpenFailed { doc, error } => {
                    if let Some(d) = self.docs.get_mut(&doc) {
                        d.status = Status::Failed(error);
                    }
                }
                Event::Text { doc, page, text } => {
                    if let Some(d) = self.docs.get_mut(&doc) {
                        for range in search::find(&text, &self.query) {
                            self.hits.push(Hit { doc, page, range });
                        }
                        if let Some(t) = d.texts.get_mut(page) {
                            *t = Some(text);
                        }
                    }
                }
                Event::Rendered { request, image } => self.images.insert(ctx, request, image),
                Event::RenderFailed { request } => self.images.fail(&request),
            }
        }
    }

    // ---- Search ----

    fn run_search(&mut self) {
        self.hits.clear();
        self.hit = None;
        for d in &self.project.documents {
            let Some(state) = self.docs.get(&d.id) else { continue };
            for (page, text) in state.texts.iter().enumerate() {
                if let Some(text) = text {
                    let found = search::find(text, &self.query);
                    self.hits.extend(found.into_iter().map(|range| Hit { doc: d.id, page, range }));
                }
            }
        }
        if self.focus == Focus::Search && self.query.trim().is_empty() {
            self.focus = Focus::Off;
        }
    }

    fn next_hit(&mut self, back: bool) {
        if self.hits.is_empty() {
            return;
        }
        let n = self.hits.len();
        let i = match (self.hit, back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, _) => self.hits.iter().position(|h| Some(h.doc) == self.active).unwrap_or(0),
        };
        self.hit = Some(i);
        let h = &self.hits[i];
        let (doc, page) = (h.doc, h.page);
        let text = self.docs.get(&doc).and_then(|d| d.texts[page].as_ref());
        let Some(rects) = text.map(|t| t.rects(h.range.start, h.range.end)) else { return };
        self.jump_to(&Anchor { doc, parts: vec![PagePart { page, rects }] });
    }

    // ---- Selection ----

    /// The selected passage and its text, if there is one to act on.
    pub fn passage(&self) -> Option<(Anchor, String)> {
        match self.selection.as_ref()? {
            Selection::Text { doc, from, to } => {
                let (a, b) = if from <= to { (*from, *to) } else { (*to, *from) };
                let texts = &self.docs.get(doc)?.texts;
                let (mut parts, mut quote) = (Vec::new(), String::new());
                for page in a.page..=b.page {
                    let Some(t) = texts.get(page)?.as_ref() else { continue };
                    let start = if page == a.page { a.index } else { 0 };
                    let end = if page == b.page { b.index } else { t.chars.len() };
                    let rects = t.rects(start, end);
                    if !rects.is_empty() {
                        if !quote.is_empty() {
                            quote.push(' ');
                        }
                        quote += &t.quote(start, end);
                        parts.push(PagePart { page, rects });
                    }
                }
                (!quote.is_empty()).then_some((Anchor { doc: *doc, parts }, quote))
            }
            Selection::Area { doc, page, rect } => {
                let parts = vec![PagePart { page: *page, rects: vec![*rect] }];
                Some((Anchor { doc: *doc, parts }, String::new()))
            }
            Selection::Highlight(id) => {
                let h = self.project.highlights.iter().find(|h| h.id == *id)?;
                Some((h.anchor.clone(), h.text.clone()))
            }
        }
    }

    fn excerpt_kind(&self) -> Option<CardKind> {
        let (source, text) = self.passage()?;
        Some(match self.selection {
            Some(Selection::Area { .. }) => CardKind::Area { source },
            _ => CardKind::Quote { text, source },
        })
    }

    /// Put the selection in the workspace: at a point, or in the first gap.
    pub fn excerpt(&mut self, ctx: &egui::Context, at: Option<(f32, f32)>) {
        let Some(kind) = self.excerpt_kind() else { return };
        let before = self.project.clone();
        let width = match &kind {
            CardKind::Area { source } => crate::workspace::area_width(source),
            _ => crate::workspace::CARD_WIDTH,
        };
        let id = self.project.add_card(kind, 0.0, 0.0, width);
        self.workspace.measure(ctx, &mut self.project, id);
        match at {
            Some((x, y)) => {
                if let Some(c) = self.project.card_mut(id) {
                    (c.x, c.y) = (x - width / 2.0, y - 12.0);
                }
                self.project.drop_card(id);
            }
            None => self.workspace.place_in_gap(&mut self.project, id),
        }
        self.workspace.select(id);
        self.selection = None;
        self.commit(before);
    }

    pub fn highlight(&mut self, color: Color) {
        self.color = color;
        if let Some(Selection::Highlight(id)) = self.selection {
            self.edit(|p| {
                if let Some(h) = p.highlights.iter_mut().find(|h| h.id == id) {
                    h.color = color;
                }
            });
        } else if let Some((anchor, text)) = self.passage() {
            if !text.is_empty() {
                self.edit(|p| p.add_highlight(anchor, color, text));
                self.selection = None;
            }
        }
    }

    pub fn copy(&self, ctx: &egui::Context) {
        if let Some((_, text)) = self.passage() {
            if !text.is_empty() {
                ctx.copy_text(text);
            }
        }
    }

    fn delete(&mut self) {
        if let Some(Selection::Highlight(id)) = self.selection.take() {
            self.edit(|p| p.highlights.retain(|h| h.id != id));
        } else {
            let (cards, link) = self.workspace.take_selected();
            self.edit(|p| {
                cards.into_iter().for_each(|c| p.remove_card(c));
                link.into_iter().for_each(|l| p.remove_link(l));
            });
        }
    }

    // ---- Keyboard ----

    fn keys(&mut self, ctx: &egui::Context) {
        let command = |k| ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, k));
        let shifted =
            |k| ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, k));
        if shifted(Key::S) {
            self.save(ctx, true);
        }
        if command(Key::S) {
            self.save(ctx, false);
        }
        if shifted(Key::O) {
            if let Some(p) = platform::pick_project() {
                self.ask_then(ctx, Next::Open(p));
            }
        }
        if command(Key::Comma) {
            self.show_preferences = true;
        }
        if command(Key::W) {
            self.close_project(ctx);
        }
        if command(Key::O) {
            self.open_files(ctx, platform::pick_pdfs());
        }
        if command(Key::F) {
            ctx.memory_mut(|m| m.request_focus(egui::Id::unique("search")));
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F11)) {
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }
        // These work while writing too, although a text box would select a word
        // with them: a shortcut that depends on the focus seems broken.
        let toggled = |f, arrow| {
            ctx.input_mut(|i| {
                let f = pressed_once(i, Modifiers::NONE, f);
                pressed_once(i, Modifiers::COMMAND | Modifiers::SHIFT, arrow) || f
            })
        };
        if toggled(Key::F9, Key::ArrowLeft) {
            self.show_list(ctx, !self.settings.show_list);
        }
        if toggled(Key::F8, Key::ArrowRight) {
            self.show_workspace_list(ctx, !self.settings.show_workspaces);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F1)) {
            self.help = !self.help;
        }
        for (key, change) in
            [(Key::B, Change::Bold), (Key::I, Change::Italic), (Key::U, Change::Underline)]
        {
            if command(key) {
                self.format(change);
            }
        }
        // For trying out what happens after a failure.
        if std::env::var_os("LIQUIDNOTE_TEST_FAILURE").is_some() && shifted(Key::F12) {
            panic!("a failure on purpose");
        }
        self.paste_keys(ctx);
        // Editing can go on without the focus for a moment, as when the
        // formatting bar is clicked. The keys below must not act then.
        if ctx.text_edit_focused() || self.workspace.editing.is_some() {
            return;
        }
        if shifted(Key::Z) || command(Key::Y) {
            self.step_history(false);
        }
        if command(Key::Z) {
            self.step_history(true);
        }
        // The system turns Ctrl+C into a copy event rather than a key press.
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
            self.copy(ctx);
        }
        let plain = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if plain(Key::E) {
            self.excerpt(ctx, None);
        }
        if plain(Key::B) {
            self.box_tool = !self.box_tool;
        }
        if plain(Key::L) {
            self.link_tool = !self.link_tool;
        }
        if plain(Key::H) {
            self.highlight(self.color);
        }
        if plain(Key::N) {
            self.new_note(ctx, None);
        }
        if plain(Key::Delete) || plain(Key::Backspace) {
            self.delete();
        }
        if plain(Key::Enter) || plain(Key::F2) {
            self.workspace.edit_selected(&self.project);
        }
        if plain(Key::Escape) {
            self.selection = None;
            self.workspace.clear_selection();
            self.help = false;
            self.link_tool = false;
            self.drag = None;
        }
        self.document_keys(ctx);
    }

    pub fn new_note(&mut self, ctx: &egui::Context, at: Option<(f32, f32)>) {
        let before = self.project.clone();
        let id = self.project.add_card(CardKind::Note, 0.0, 0.0, crate::workspace::CARD_WIDTH);
        self.workspace.measure(ctx, &mut self.project, id);
        match at {
            Some((x, y)) => {
                if let Some(c) = self.project.card_mut(id) {
                    (c.x, c.y) = (x, y);
                }
            }
            None => self.workspace.place_in_gap(&mut self.project, id),
        }
        self.workspace.select(id);
        self.workspace.start_editing(id, before);
    }

    // ---- Interface around the two panes ----

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            let file = ui.menu_button("File", |ui| {
                let item = |ui: &mut egui::Ui, text: &str, keys: String| {
                    ui.add(egui::Button::new(text).shortcut_text(keys)).clicked()
                };
                if item(ui, "Add PDFs...", format!("{COMMAND}+O")) {
                    self.open_files(&ctx, platform::pick_pdfs());
                }
                ui.separator();
                if item(ui, "New project", String::new()) {
                    self.ask_then(&ctx, Next::New);
                }
                if item(ui, "Open project...", format!("{COMMAND}+Shift+O")) {
                    if let Some(p) = platform::pick_project() {
                        self.ask_then(&ctx, Next::Open(p));
                    }
                }
                ui.menu_button("Open recent", |ui| self.recent_menu(ui));
                if item(ui, "Save project", format!("{COMMAND}+S")) {
                    self.save(&ctx, false);
                }
                if item(ui, "Save project as...", format!("{COMMAND}+Shift+S")) {
                    self.save(&ctx, true);
                }
                ui.add_enabled_ui(self.path.is_some(), |ui| {
                    if item(ui, "Earlier versions...", String::new()) {
                        if let Some(path) = self.path.clone() {
                            self.show_versions(&path, None);
                        }
                    }
                });
                ui.add_enabled_ui(self.has_project(), |ui| {
                    if item(ui, "Close project", format!("{COMMAND}+W")) {
                        self.close_project(&ctx);
                    }
                });
                ui.separator();
                let list = if self.settings.show_list { "Hide PDF list" } else { "Show PDF list" };
                if item(ui, list, format!("{COMMAND}+Shift+Left")) {
                    self.show_list(&ctx, !self.settings.show_list);
                }
                let shown = self.settings.show_workspaces;
                let list = if shown { "Hide workspaces" } else { "Show workspaces" };
                if item(ui, list, format!("{COMMAND}+Shift+Right")) {
                    self.show_workspace_list(&ctx, !shown);
                }
                if item(ui, "Preferences...", format!("{COMMAND}+,")) {
                    self.show_preferences = true;
                }
                ui.separator();
                if item(ui, "Export notes as Markdown...", String::new()) {
                    self.export(&ctx);
                }
            });
            if file.inner.is_none() {
                self.recent = None;
            }
            let undo = ui.add_enabled(self.history.can_undo(), egui::Button::new("Undo"));
            if undo.on_hover_text(format!("{COMMAND}+Z")).clicked() {
                self.step_history(true);
            }
            let redo = ui.add_enabled(self.history.can_redo(), egui::Button::new("Redo"));
            if redo.on_hover_text(format!("{COMMAND}+Y")).clicked() {
                self.step_history(false);
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.theme_switch(ui);
                if ui.button("Help").on_hover_text("F1").clicked() {
                    self.help = !self.help;
                }
                ui.separator();
                if !self.query.trim().is_empty() {
                    if ui.button("Next").on_hover_text("Enter").clicked() {
                        self.next_hit(false);
                    }
                    if ui.button("Previous").on_hover_text("Shift+Enter").clicked() {
                        self.next_hit(true);
                    }
                    let count = match (self.hit, self.hits.len()) {
                        (_, 0) => "No results".into(),
                        (Some(i), n) => format!("{} of {n}", i + 1),
                        (None, n) => format!("{n} found"),
                    };
                    ui.label(RichText::new(count).color(theme::muted()));
                }
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .id(egui::Id::unique("search"))
                        .hint_text(format!("Search all documents ({COMMAND}+F)"))
                        .desired_width(230.0),
                );
                if search.changed() {
                    self.run_search();
                }
                if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    self.next_hit(ui.input(|i| i.modifiers.shift));
                    search.request_focus();
                }
            });
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(next) = self.asking.clone() {
            egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
                ui.set_width(340.0);
                ui.heading("Save your changes?");
                ui.label(format!("“{}” has changes that have not been saved.", self.name()));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() && self.save(ctx, false) {
                        self.asking = None;
                        self.proceed(ctx, next.clone());
                    }
                    if ui.button("Discard changes").clicked() {
                        self.asking = None;
                        self.proceed(ctx, next.clone());
                    }
                    if ui.button("Cancel").clicked() {
                        self.asking = None;
                    }
                });
            });
        }
        if self.help {
            let mut open = true;
            let title = concat!("How to use LiquidNote ", env!("CARGO_PKG_VERSION"));
            egui::Window::new(title)
                .vscroll(true)
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    egui::Grid::new("help").num_columns(2).spacing([24.0, 7.0]).show(ui, |ui| {
                        for (what, how) in help_lines() {
                            if how.is_empty() {
                                ui.label(RichText::new(what).strong().color(theme::accent()));
                            } else {
                                ui.label(what);
                                ui.label(how);
                            }
                            ui.end_row();
                        }
                    });
                });
            self.help &= open;
        }
        if let Some((text, since)) = &self.message {
            let age = ctx.input(|i| i.time) - since;
            if age > 5.0 {
                self.message = None;
            } else {
                egui::Area::new(egui::Id::unique("message"))
                    .order(egui::Order::Foreground)
                    .interactable(false)
                    .anchor(Align2::CENTER_BOTTOM, [0.0, -28.0])
                    .show(ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(text));
                    });
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            }
        }
    }

    fn title(&self) -> String {
        let star = if self.dirty { "*" } else { "" };
        format!("{}{star} - {}", self.name(), platform::APP_NAME)
    }
}

fn help_lines() -> Vec<(&'static str, String)> {
    let head = |s| (s, String::new());
    let line = |a, b: &str| (a, b.to_string());
    vec![
        head("In the document"),
        line("Take an excerpt", "Select text, then drag it to the workspace, or press E"),
        line("Select an area", "Choose Box (B), or drag from a figure or blank paper"),
        line("Take it to the workspace", "Drag from inside the box, or drag its Excerpt button"),
        line("Highlight", "Select text, then press H"),
        line("Fold pages away", "Drag down the strip on the left edge; click a fold to open it"),
        ("Show more or less in Focus", format!("{ALT}+wheel")),
        line("Change the order of documents", "Drag them up or down the list"),
        (
            "Hide or show the list",
            format!("The round button on its edge, {COMMAND}+Shift+Left or F9"),
        ),
        line("Read several together", "Drag a document from the list onto the pages"),
        head("In the workspace"),
        line("Write a note", "Double-click an empty spot, or press N"),
        (
            "Add a picture",
            format!("Copy it, then press {COMMAND}+V or Paste; or drop its file here"),
        ),
        line("Go to the source", "Click the green bar on an excerpt, or double-click it"),
        line("Add your words to an excerpt", "Select it, then press Enter"),
        line("Format text", "Select a card for the whole text, or Edit it and select words"),
        line("Link a card to a page", "Press Link (L), then drag from the card to the page"),
        line("Link two cards", "Press Link (L), then drag from one card to the other"),
        line("Follow or move a link", "Click an end to go across; drag an end to move it"),
        line("Remove a link", "Click its line, then the trashcan"),
        line("Group cards", "Drop one beside another; drag it away to separate"),
        line("Move around", "Drag with the right mouse button, or use the wheel"),
        head("Several workspaces"),
        line("Add one, or go to another", "The list on the right"),
        line("Rename or delete one", "The three dots beside its name"),
        line("Move cards to another", "Drag them onto its name"),
        (
            "Hide or show the list",
            format!("The round button on its edge, {COMMAND}+Shift+Right or F8"),
        ),
        head("Everywhere"),
        ("Zoom", format!("{COMMAND}+wheel")),
        ("Close the project", format!("{COMMAND}+W")),
        line("Fill the whole screen, or stop", "F11"),
        ("Preferences", format!("{COMMAND}+,")),
        ("Undo and redo", format!("{COMMAND}+Z and {COMMAND}+Y")),
    ]
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let whole = std::panic::AssertUnwindSafe(|| self.everything(ui));
        if std::panic::catch_unwind(whole).is_err() {
            self.start_afresh();
        }
    }

    fn on_exit(&mut self) {
        self.finish_copies();
    }
}

impl App {
    fn everything(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        self.poll_pdf(ctx);
        self.pictures.begin_frame(ctx);

        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            self.finish_renaming();
            self.workspace.finish_editing(&mut self.project, &mut self.history, &mut self.dirty);
            if self.dirty {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.asking = Some(Next::Quit);
            }
        }
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.open_files(ctx, dropped);
        }
        let choosing = self.deleting.is_some()
            || self.changed_elsewhere
            || self.versions.is_some()
            || self.findings.is_some();
        if self.asking.is_none()
            && !self.show_preferences
            && !choosing
            && self.autosave.found.is_empty()
        {
            self.keys(ctx);
        }

        let bar = egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(10, 7))
            .fill(ui.visuals().panel_fill);
        egui::Panel::top("toolbar").frame(bar).show(ui, |ui| self.toolbar(ui));
        if let Some(e) = &self.engine_error {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.centered_and_justified(|ui| ui.label(format!("PDFs cannot be shown. {e}")));
            });
            return;
        }
        let mut list_edge = None;
        if !self.project.documents.is_empty() {
            // Dragging its edge far enough also closes it, or opens it again.
            let before = self.settings.show_list;
            let mut show = before;
            egui::Panel::left("documents")
                .frame(egui::Frame::new().inner_margin(8.0).fill(ui.visuals().panel_fill))
                .resizable(true)
                .default_size(230.0)
                .size_range(215.0..=340.0)
                .show_collapsible(ui, &mut show, |ui| self.document_list(ui));
            if show != before {
                self.show_list(ctx, show);
            }
            list_edge = Some(ui.available_rect_before_wrap().left());
        }
        let before = self.settings.show_workspaces;
        let mut show = before;
        egui::Panel::right("workspaces")
            .frame(egui::Frame::new().inner_margin(8.0).fill(ui.visuals().panel_fill))
            .resizable(true)
            .default_size(190.0)
            .size_range(150.0..=320.0)
            .show_collapsible(ui, &mut show, |ui| self.workspace_list(ui));
        // Unless the round button or a key has just changed it.
        if show != before {
            self.show_workspace_list(ctx, show);
        }
        for d in self.docs.values_mut() {
            d.out_of_view();
        }
        let half = ui.available_width() * 0.55;
        egui::Panel::left("document")
            .frame(egui::Frame::NONE)
            .resizable(true)
            .default_size(half)
            .size_range(320.0..=(ui.available_width() - 280.0).max(321.0))
            .show(ui, |ui| self.document_pane(ui));
        egui::CentralPanel::no_frame().show(ui, |ui| self.workspace_pane(ui));
        self.page_links(ui);
        self.list_buttons(ui, list_edge);

        // A drag that ended outside both panes, or in a dialog, is over.
        if !ctx.input(|i| i.pointer.any_down()) {
            self.drag = None;
        }
        self.dialogs(ctx);
        self.confirm_deleting(ctx);
        self.preferences(ctx);
        self.offer_unsaved_work(ctx);
        self.choose_version(ctx);
        self.show_findings(ctx);
        self.settle_change(ctx);
        self.autosave(ctx);
        self.images.end_frame(&self.pdf);

        // Sending a title makes the window repaint, so only when it changes.
        let title = self.title();
        if title != self.shown_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.shown_title = title;
        }
    }
}

/// Take a key press, and say whether it is a new one. A key that is held down
/// repeats, which would switch something back and forth.
fn pressed_once(i: &mut egui::InputState, modifiers: Modifiers, wanted: Key) -> bool {
    let mut new = false;
    i.events.retain(|e| match e {
        egui::Event::Key { key, modifiers: m, pressed: true, repeat, .. }
            if *key == wanted && m.matches_logically(modifiers) =>
        {
            new |= !repeat;
            false
        }
        _ => true,
    });
    new
}
