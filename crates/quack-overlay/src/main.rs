// A Windows release build is a GUI program: no console window behind it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod art;
mod bg;
mod bugs;
mod card;
mod cli;
mod logic;
mod main_window;
mod runner;
mod save_results;
mod screens;
mod selftest;
mod setup;
mod theme;
mod widgets;
mod window;

use eframe::egui;

/// The app icon (64 x 64 RGBA, made from `brand/logo/quack-mark.svg` by `assets/make_icon.py`).
pub(crate) fn window_icon() -> egui::IconData {
    egui::IconData { rgba: include_bytes!("../assets/quack-icon-64.rgba").to_vec(), width: 64, height: 64 }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match cli::Cli::parse(&args) {
        Ok(c) => c,
        Err(e) => {
            cli::attach_console();
            eprintln!("{e}\n{}", cli::USAGE);
            std::process::exit(2);
        }
    };
    if cli.version || cli.help || cli.self_test {
        cli::attach_console();
        if cli.version {
            println!("{}", cli::version_line());
            return Ok(());
        }
        if cli.help {
            println!("{}\n{}", cli::version_line(), cli::USAGE);
            return Ok(());
        }
        match selftest::run() {
            Ok(()) => {
                println!("self-test ok");
                return Ok(());
            }
            Err(e) => {
                eprintln!("self-test failed: {e}");
                std::process::exit(1);
            }
        }
    }
    let (path, sheet, mini, setup_dir) = (cli.path, cli.sheet, cli.start_minimized, cli.setup_dir);
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size(app::QuackApp::FULL_SIZE)
        .with_min_inner_size(app::QuackApp::MIN_SIZE)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_icon(window_icon())
        .with_title("Quack");
    // The window is placed by Quack (docking, fitting to content), not remembered by eframe.
    let options = eframe::NativeOptions { viewport, persist_window: false, ..Default::default() };
    eframe::run_native(
        "Quack",
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            let mut app = app::QuackApp::new(path, sheet, mini);
            app.load_storage(cc.storage);
            if let Some(d) = &setup_dir {
                app = app.with_setup(d);
            }
            Ok(Box::new(app))
        }),
    )
}
