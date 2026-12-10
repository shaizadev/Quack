mod app;
mod art;
mod card;
mod logic;
mod main_window;
mod runner;
mod screens;
mod setup;
mod theme;
mod widgets;
mod window;

use eframe::egui;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (path, sheet) = logic::parse_args(&args);
    let mini = args.iter().any(|a| a == "--start-minimized");
    // `--setup DIR` opens the setup screens for that folder.
    let setup_dir = args.iter().position(|a| a == "--setup").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from);
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size(app::QuackApp::FULL_SIZE)
        .with_min_inner_size(app::QuackApp::MIN_SIZE)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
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
