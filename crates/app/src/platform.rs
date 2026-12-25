//! Everything that differs between Windows and Mac belongs in this file.

use crate::pictures;
use liquidnote_core::Picture;
use std::path::PathBuf;

pub const APP_NAME: &str = "LiquidNote";

/// Name of the main shortcut key. egui's `Modifiers::command` already means
/// Ctrl on Windows and Cmd on a Mac; this is only how it is written.
pub const COMMAND: &str = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
pub const ALT: &str = if cfg!(target_os = "macos") { "Option" } else { "Alt" };

/// Where the system keeps a bold font for Chinese and Japanese; first found wins.
pub const BOLD_EAST_ASIAN_FONTS: &[&str] = if cfg!(target_os = "windows") {
    &[
        r"C:\Windows\Fonts\msyhbd.ttc",
        r"C:\Windows\Fonts\msjhbd.ttc",
        r"C:\Windows\Fonts\simhei.ttf",
    ]
} else if cfg!(target_os = "macos") {
    &["/System/Library/Fonts/STHeiti Medium.ttc"]
} else {
    &["/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc"]
};

pub fn pick_pdfs() -> Vec<PathBuf> {
    rfd::FileDialog::new().add_filter("PDF documents", &["pdf"]).pick_files().unwrap_or_default()
}

pub fn pick_pdf() -> Option<PathBuf> {
    rfd::FileDialog::new().add_filter("PDF documents", &["pdf"]).pick_file()
}

pub fn pick_project() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("LiquidNote projects", &[liquidnote_core::store::EXTENSION])
        .pick_file()
}

pub fn save_as(kind: &str, extension: &str, name: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter(kind, &[extension])
        .set_file_name(format!("{name}.{extension}"))
        .save_file()
        .map(|p| if p.extension().is_some() { p } else { p.with_extension(extension) })
}

/// Where preferences, recent projects and safety copies are kept.
pub fn settings_folder() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let settings = if cfg!(target_os = "windows") {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))
    };
    settings.map(|s| s.join(APP_NAME))
}

pub fn recent_list() -> Option<PathBuf> {
    settings_folder().map(|f| f.join("recent.json"))
}

pub fn settings_file() -> Option<PathBuf> {
    settings_folder().map(|f| f.join("settings.json"))
}

pub fn recovery_folder() -> Option<PathBuf> {
    settings_folder().map(|f| f.join("Unsaved"))
}

pub fn versions_folder() -> Option<PathBuf> {
    settings_folder().map(|f| f.join("Versions"))
}

/// What went wrong inside the app, for finding and fixing it. It stays on
/// this computer.
pub fn problem_log() -> Option<PathBuf> {
    settings_folder().map(|f| f.join("problems.txt"))
}

/// Pictures on the clipboard: copied image files, or one image.
pub fn clipboard_pictures() -> Vec<Picture> {
    let Ok(mut clipboard) = arboard::Clipboard::new() else { return vec![] };
    let files = clipboard.get().file_list().unwrap_or_default();
    let files: Vec<_> = files
        .iter()
        .filter(|f| pictures::is_picture(f))
        .filter_map(|f| pictures::from_file(f))
        .collect();
    if !files.is_empty() {
        return files;
    }
    let image = clipboard.get_image().ok();
    let picture =
        image.and_then(|i| pictures::from_pixels(i.width, i.height, i.bytes.into_owned()));
    picture.into_iter().collect()
}

/// For failures before there is a window to show them in.
pub fn show_error(text: &str) {
    eprintln!("{text}");
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(APP_NAME)
        .set_description(text)
        .show();
}
