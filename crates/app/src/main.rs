// No console window behind the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autosave;
mod doc_view;
mod documents;
mod formatting;
mod images;
mod links;
mod pictures;
mod platform;
mod preferences;
mod theme;
mod workspace;

use eframe::egui;

/// Set on the second attempt, after the preferred graphics system failed.
const RETRY: &str = "LIQUIDNOTE_GRAPHICS_RETRY";

fn main() {
    let files: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(platform::APP_NAME)
            .with_maximized(true)
            // For when the window is no longer maximised.
            .with_inner_size([1400.0, 880.0])
            .with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    let result = eframe::run_native(
        platform::APP_NAME,
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx, files)))),
    );
    let Err(error) = result else { return };

    // Some computers offer a graphics system that then fails to start. Try
    // once more with the older ones before giving up.
    if std::env::var_os(RETRY).is_none() {
        let again = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe)
                .args(std::env::args_os().skip(1))
                .env(RETRY, "1")
                .env("WGPU_BACKEND", "vulkan,gl")
                .spawn()
        });
        if again.is_ok() {
            return;
        }
    }
    platform::show_error(&format!("LiquidNote could not start its window.\n\n{error}"));
    std::process::exit(1);
}
