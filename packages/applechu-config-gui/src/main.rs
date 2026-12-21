// 发布版是 GUI 程序，不弹控制台窗口。
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod fonts;
mod keys;
mod platform;
mod state;
mod theme;

use std::path::PathBuf;

use eframe::egui;

const APP_TITLE: &str = "AppleChu 配置";

fn main() {
    let initial_dir = resolve_initial_dir();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_TITLE)
            .with_inner_size([760.0, 560.0])
            .with_min_inner_size([660.0, 480.0]),
        ..Default::default()
    };

    if let Err(error) = eframe::run_native(
        APP_TITLE,
        options,
        Box::new(move |cc| {
            fonts::install(&cc.egui_ctx);
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::ConfigApp::new(initial_dir)))
        }),
    ) {
        platform::show_error_dialog(APP_TITLE, &format!("启动配置器失败：{error}"));
    }
}

fn resolve_initial_dir() -> PathBuf {
    if let Some(arg) = std::env::args_os().nth(1) {
        let path = PathBuf::from(arg);
        if path.is_file() {
            if let Some(parent) = path.parent() {
                return parent.to_path_buf();
            }
        }
        if path.is_dir() {
            return path;
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}
