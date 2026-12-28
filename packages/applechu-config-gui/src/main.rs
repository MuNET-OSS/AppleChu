// 发布版是 GUI 程序，不弹控制台窗口。
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod cli;
mod fonts;
mod http;
mod installer;
mod platform;
mod updater;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use applechu_config_gui::theme;
use clap::Parser;

pub(crate) const APP_TITLE: &str = "AppleChu 配置";
const ICON_ICO: &[u8] = include_bytes!("../assets/icon.ico");

#[used]
static BUILD_MARKER: [u8; applechu_config::BUILD_MARKER_LEN] = applechu_config::BUILD_MARKER_ARRAY;

fn main() {
    std::hint::black_box(BUILD_MARKER.as_ptr());
    platform::harden_dll_search_path();
    updater::clean_leftovers();

    let args = match cli::CliArgs::try_parse() {
        Ok(args) => args,
        Err(err) => {
            if err.use_stderr() {
                platform::show_error_dialog(APP_TITLE, &err.to_string());
                return;
            }
            let _ = err.print();
            return;
        }
    };

    if let Some(extra_exe) = args.cleanup_exe.as_deref() {
        updater::clean_leftovers_for(extra_exe);
    }

    let embed_parent = if cfg!(windows) {
        args.embed_parent.or_else(embed_parent_from_env)
    } else {
        None
    };
    if let Some(palette) = theme_from_env() {
        theme::set_palette(palette);
    }
    let launch = resolve_launch_target(args);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(APP_TITLE)
        .with_inner_size([760.0, 560.0])
        .with_min_inner_size([660.0, 480.0]);
    if embed_parent.is_some() {
        viewport = viewport
            .with_decorations(false)
            .with_taskbar(false)
            .with_visible(false);
    }
    if let Some(icon) = decode_ico_rgba(ICON_ICO) {
        viewport = viewport.with_icon(icon);
    }

    struct EframeHost {
        app: app::ConfigApp,
        managed_by_host: bool,
        is_docked: bool,
        force_close: bool,
        pending_cmds: Arc<Mutex<VecDeque<platform::HostWindowCommand>>>,
    }

    impl eframe::App for EframeHost {
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            let ctx = ui.ctx().clone();
            let cmds: Vec<_> = self
                .pending_cmds
                .lock()
                .map(|mut q| q.drain(..).collect())
                .unwrap_or_default();
            for cmd in cmds {
                match cmd {
                    platform::HostWindowCommand::Undock => {
                        if self.is_docked {
                            let scale = f64::from(ctx.pixels_per_point());
                            self.is_docked = false;
                            platform::detach_to_standalone();
                            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                            platform::place_undocked_window(scale);
                            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        }
                    }
                    platform::HostWindowCommand::Dock(parent) => {
                        platform::prepare_for_dock();
                        if platform::dock_window(parent) {
                            self.is_docked = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
                        } else {
                            let scale = f64::from(ctx.pixels_per_point());
                            platform::detach_to_standalone();
                            platform::place_undocked_window(scale);
                        }
                    }
                    platform::HostWindowCommand::ForceClose => {
                        self.force_close = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }

            // 弹出态点关闭转交宿主回嵌
            if self.managed_by_host
                && !self.is_docked
                && !self.force_close
                && ctx.input(|i| i.viewport().close_requested())
                && platform::request_host_reembed()
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }

            self.app.ui(ui);
        }
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    if let Err(error) = eframe::run_native(
        APP_TITLE,
        options,
        Box::new(move |cc| {
            fonts::install(&cc.egui_ctx);
            theme::apply(&cc.egui_ctx);

            let attached = platform::install_window_subclass(embed_parent);
            let is_docked = embed_parent.is_some() && attached;
            if is_docked {
                cc.egui_ctx
                    .send_viewport_cmd(egui::ViewportCommand::Visible(true));
            } else if embed_parent.is_some() {
                platform::detach_to_standalone();
                cc.egui_ctx
                    .send_viewport_cmd(egui::ViewportCommand::Decorations(true));
                cc.egui_ctx
                    .send_viewport_cmd(egui::ViewportCommand::Visible(true));
                platform::place_undocked_window(f64::from(cc.egui_ctx.pixels_per_point()));
            }

            let pending_cmds = Arc::new(Mutex::new(VecDeque::new()));
            let cmds_tx = pending_cmds.clone();
            let ctx_tx = cc.egui_ctx.clone();
            platform::set_host_command_handler(Box::new(move |cmd| {
                if let Ok(mut q) = cmds_tx.lock() {
                    q.push_back(cmd);
                }
                ctx_tx.request_repaint();
            }));

            let theme_dirty = app::spawn_theme_file_watcher(cc.egui_ctx.clone());
            Ok(Box::new(EframeHost {
                app: app::ConfigApp::new(launch, theme_dirty, is_docked),
                managed_by_host: is_docked,
                is_docked,
                force_close: false,
                pending_cmds,
            }))
        }),
    ) {
        platform::show_error_dialog(APP_TITLE, &format!("启动配置器失败：{error}"));
    }
}

fn embed_parent_from_env() -> Option<usize> {
    std::env::var("APPLECHU_EMBED_PARENT")
        .ok()
        .and_then(|val| val.trim().parse::<usize>().ok())
        .filter(|&hwnd| hwnd != 0)
}

fn theme_from_env() -> Option<theme::Palette> {
    if let Ok(path) = std::env::var("APPLECHU_THEME_FILE") {
        if let Ok(text) = std::fs::read_to_string(path.trim()) {
            if let Some(palette) = theme::Palette::from_spec(&text) {
                return Some(palette);
            }
        }
    }
    std::env::var("APPLECHU_THEME")
        .ok()
        .and_then(|spec| theme::Palette::from_spec(&spec))
}

fn resolve_launch_target(args: cli::CliArgs) -> app::LaunchTarget {
    let cli_dir = args.resolved_target_dir();
    let initial_install_dir = args.select_dir.filter(|dir| dir.is_dir());

    let exe_path = std::env::current_exe().ok();
    let exe_dir = exe_path
        .as_deref()
        .and_then(|exe| exe.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));

    app::LaunchTarget {
        cli_dir,
        exe_path,
        exe_dir,
        post_update_dlls: args.post_update_dlls,
        post_update_done: args.post_update_done,
        initial_install_dir,
    }
}

/// 纯 Rust 解码 32bpp DIB 格式 ICO，优先选用 64x64 帧作为窗口/任务栏图标。
fn decode_ico_rgba(bytes: &[u8]) -> Option<egui::IconData> {
    if bytes.len() < 6 {
        return None;
    }
    let ico_type = u16::from_le_bytes([bytes[2], bytes[3]]);
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    if ico_type != 1 || count == 0 || bytes.len() < 6 + count * 16 {
        return None;
    }

    let mut best: Option<(u32, u32, usize, usize)> = None;
    for i in 0..count {
        let entry = &bytes[6 + i * 16..6 + (i + 1) * 16];
        let w = if entry[0] == 0 {
            256
        } else {
            u32::from(entry[0])
        };
        let h = if entry[1] == 0 {
            256
        } else {
            u32::from(entry[1])
        };
        let bpp = u16::from_le_bytes([entry[6], entry[7]]);
        let size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        if (bpp != 0 && bpp != 32) || offset.checked_add(size).is_none_or(|end| end > bytes.len()) {
            continue;
        }
        let img = &bytes[offset..offset + size];
        if img.len() < 40 {
            continue;
        }
        let header_size = u32::from_le_bytes([img[0], img[1], img[2], img[3]]) as usize;
        let img_bpp = u16::from_le_bytes([img[14], img[15]]);
        let compression = u32::from_le_bytes([img[16], img[17], img[18], img[19]]);
        if header_size < 40 || header_size > img.len() || img_bpp != 32 || compression != 0 {
            continue;
        }
        let candidate = (w, h, offset + header_size, size - header_size);
        match best {
            Some((64, 64, _, _)) => {}
            _ if w == 64 && h == 64 => best = Some(candidate),
            Some((bw, bh, _, _)) if w * h <= bw * bh => {}
            _ => best = Some(candidate),
        }
    }

    let (width, height, pixels_start, pixels_avail) = best?;
    let row_bytes = (width as usize).checked_mul(4)?;
    let needed = row_bytes.checked_mul(height as usize)?;
    if pixels_avail < needed {
        return None;
    }

    let src = &bytes[pixels_start..pixels_start + needed];
    let mut rgba = Vec::with_capacity(needed);
    // ICO DIB 像素按自底向上 BGRA 存储，转换为自顶向下 RGBA。
    for y in (0..height as usize).rev() {
        let row = &src[y * row_bytes..(y + 1) * row_bytes];
        for px in row.as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }

    Some(egui::IconData {
        rgba,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_ico_decodes_to_non_empty_rgba() {
        let icon = decode_ico_rgba(ICON_ICO).expect("icon.ico 必须能解码为 RGBA");
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
        assert!(icon.rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0));
    }
}
