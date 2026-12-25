//! Everything that differs between Windows and Mac belongs in this file.

use std::path::PathBuf;

pub const APP_NAME: &str = "LiquidNote";

/// Name of the main shortcut key. egui's `Modifiers::command` already means
/// Ctrl on Windows and Cmd on a Mac; this is only how it is written.
pub const COMMAND: &str = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
pub const ALT: &str = if cfg!(target_os = "macos") { "Option" } else { "Alt" };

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

/// For failures before there is a window to show them in.
pub fn show_error(text: &str) {
    eprintln!("{text}");
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(APP_NAME)
        .set_description(text)
        .show();
}
