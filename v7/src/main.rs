//! Media Downloader 7.1: a small, fast download manager in the look of IDM.
#![cfg_attr(not(test), windows_subsystem = "windows")]
#![allow(dead_code)]

mod app;
mod dialogs;
mod engine;
mod extension;
mod glide;
mod i18n;
mod icons;
mod launch;
mod model;
mod motion;
mod openpgp;
mod paths;
mod rec;
mod server;
mod settings;
mod ui;
mod update;
mod util;
#[cfg(windows)]
mod win;
mod winui;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // A start with Windows: the window waits in the tray (see App::update).
    let tray = args.iter().any(|a| a == "--tray" || a == "/startup");
    // The installer, before it replaces the program: the running copy saves and quits.
    if args.iter().any(|a| a.eq_ignore_ascii_case("/exit") || a == "--exit") {
        #[cfg(windows)]
        if !win::first_instance() {
            server::ask_exit();
        }
        return;
    }
    let links: Vec<String> = args.iter().filter(|a| a.starts_with("http://") || a.starts_with("https://")).cloned().collect();

    // One copy runs: a second start brings the first to the front (with its links).
    #[cfg(windows)]
    if !win::first_instance() {
        // The running copy may bring its window to the front (Windows lets only the program
        // in front do that).
        win::allow_foreground();
        if server::ask_running(&links) {
            return;
        }
        // The first copy is still starting (or stuck): wait a little and ask again.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        if server::ask_running(&links) {
            return;
        }
    }
    std::panic::set_hook(Box::new(|info| {
        util::log(&format!("crash: {info}"));
    }));
    util::log(&format!("start {VERSION}"));

    let s = settings::Settings::load();
    let size = [
        s.window_size.map(|w| w[0]).unwrap_or(1000.0).max(640.0),
        s.window_size.map(|w| w[1]).unwrap_or(600.0).max(400.0),
    ];
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(app::main_title())
            .with_inner_size(size)
            .with_min_inner_size([640.0, 380.0])
            .with_icon(dialogs::app_icon()),
        renderer: eframe::Renderer::Glow,
        // Every window (the list, each progress window, Download complete...) is drawn in the
        // main window's pass, one after the other. With vsync each waited for the screen's next
        // refresh, so a frame cost a refresh per open window: moving a progress window (each
        // move draws a frame) felt heavy and jerky. The app draws only when something changed.
        vsync: false,
        persist_window: false,
        ..Default::default()
    };
    let r = eframe::run_native(&app::main_title(), options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, tray, links)))));
    if let Err(e) = r {
        util::log(&format!("window: {e}"));
    }
}
