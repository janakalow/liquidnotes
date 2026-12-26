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
mod workspaces;

use eframe::egui;

/// Set on the second attempt, after the preferred graphics system failed.
const RETRY: &str = "LIQUIDNOTE_GRAPHICS_RETRY";

/// Makes this program the PDF helper instead of the app.
pub const PDF_HOST: &str = "--pdf-host";

/// Write down any failure inside the app before dealing with it.
fn log_problems() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |problem| {
        if let Some(log) = platform::problem_log() {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            let text = format!(
                "LiquidNote {} at {}\n{problem}\n{}\n\n",
                env!("CARGO_PKG_VERSION"),
                now.unwrap_or_default().as_secs(),
                std::backtrace::Backtrace::force_capture(),
            );
            let _ = log.parent().map(std::fs::create_dir_all);
            let long = log.metadata().is_ok_and(|m| m.len() > 200_000);
            let file = std::fs::File::options()
                .create(true)
                .write(true)
                .append(!long)
                .truncate(long)
                .open(log);
            let _ = file.and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()));
        }
        usual(problem);
    }));
}

fn main() {
    if std::env::args_os().nth(1).is_some_and(|a| a == PDF_HOST) {
        return liquidnote_pdf::serve();
    }
    log_problems();
    let files: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"));
    let icon = icon.unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(platform::APP_NAME)
            .with_icon(icon)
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
