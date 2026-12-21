//! 独立桌面配置器外壳：复用 `applechu_config_gui::ConfigEditor`，负责本机环境、文件读写与弹窗。

use std::path::{Path, PathBuf};

use applechu_config::{
    verify_dll_consistency, AimeMode, DllConsistencyReport, DllStatus, LoadedConfig,
};
use applechu_config_gui::{
    is_config_file, theme, ConfigEditor, DropTarget, EditorAction, EditorShowOptions,
    EnvironmentOptions, FilePickKind,
};
use eframe::egui::{self, Align2, Color32, CornerRadius, Rect, RichText, Stroke, StrokeKind, Vec2};

use crate::platform;

const BANNER_WARN_BG: Color32 = Color32::from_rgb(0xFF, 0xF1, 0xC9);
const BANNER_WARN_TEXT: Color32 = Color32::from_rgb(0x7A, 0x52, 0x00);
const BANNER_ERR_BG: Color32 = Color32::from_rgb(0xFD, 0xE4, 0xE4);
const BANNER_ERR_TEXT: Color32 = Color32::from_rgb(0x9E, 0x1C, 0x1C);
const BANNER_INFO_BG: Color32 = Color32::from_rgb(0xE3, 0xF0, 0xFD);
const BANNER_INFO_TEXT: Color32 = Color32::from_rgb(0x16, 0x4E, 0x87);

const DROP_OK_FILL: Color32 = Color32::from_rgba_premultiplied(7, 24, 10, 38);
const DROP_OK_STROKE: Color32 = Color32::from_rgb(0x2E, 0xA0, 0x43);
const DROP_BAD_FILL: Color32 = Color32::from_rgba_premultiplied(32, 7, 5, 38);
const DROP_BAD_STROKE: Color32 = Color32::from_rgb(0xD9, 0x30, 0x25);
const DROP_TOML_FILL: Color32 = Color32::from_rgba_premultiplied(3, 12, 24, 26);
const DROP_TOML_STROKE: Color32 = Color32::from_rgb(0x1A, 0x73, 0xE8);

#[derive(Clone, Debug)]
enum PendingAction {
    Close,
    SwitchDir(PathBuf),
    Reload,
}

pub struct ConfigApp {
    dir: PathBuf,
    editor: ConfigEditor,
    dll_report: DllConsistencyReport,
    aime_card_path: PathBuf,
    status: Option<(String, bool)>,
    drop_rects: Vec<(DropTarget, Rect)>,
    pending_action: Option<PendingAction>,
    confirm_error: Option<String>,
    allow_close: bool,
}

impl ConfigApp {
    pub fn new(initial_dir: PathBuf) -> Self {
        let loaded = LoadedConfig::load_from_dir(&initial_dir);
        let dll_report = verify_dll_consistency(&initial_dir);
        let env = EnvironmentOptions {
            com_ports: platform::enumerate_com_ports(),
            monitors: platform::enumerate_monitors(),
            local_dlls: platform::scan_local_dlls(&initial_dir),
        };
        let aime_card_path = initial_dir.join(loaded.effective_aime_path().replace('\\', "/"));
        let aime_card = platform::read_aime_card(&aime_card_path);
        let mut editor = ConfigEditor::from_loaded(loaded, env);
        editor.set_aime_card(aime_card);

        Self {
            dir: initial_dir,
            editor,
            dll_report,
            aime_card_path,
            status: None,
            drop_rects: Vec::new(),
            pending_action: None,
            confirm_error: None,
            allow_close: false,
        }
    }

    fn reload_dir(&mut self, dir: PathBuf, status: &str) {
        let page = self.editor.page();
        *self = Self::new(dir);
        self.editor.set_page(page);
        self.set_status(status, false);
    }

    fn set_status(&mut self, text: impl Into<String>, is_error: bool) {
        self.status = Some((text.into(), is_error));
    }

    fn refresh_aime_card_path(&mut self) {
        let rel = self
            .editor
            .loaded()
            .effective_aime_path()
            .replace('\\', "/");
        let new_path = self.dir.join(rel);
        if new_path != self.aime_card_path {
            self.aime_card_path = new_path;
            let card = platform::read_aime_card(&self.aime_card_path);
            self.editor.set_aime_card(card);
        }
    }

    fn save(&mut self) -> Result<(), String> {
        self.editor.sync_explicit_and_validate();
        if !self.editor.is_valid() {
            let msg = self
                .editor
                .errors()
                .first()
                .map(|d| d.message.clone())
                .unwrap_or_else(|| "配置存在错误，无法保存".to_owned());
            return Err(msg);
        }
        if let Some(err) = self.editor.aime_card_error() {
            return Err(err.to_owned());
        }

        // 先更新卡号文件再落盘配置，避免卡号写入失败却提前改动 AppleChu.toml
        if matches!(self.editor.config().cabinet.aime, AimeMode::File(_))
            && self.editor.aime_card_dirty()
        {
            let card = self.editor.aime_card().trim().to_owned();
            if card.is_empty() {
                if self.aime_card_path.exists() {
                    std::fs::remove_file(&self.aime_card_path)
                        .map_err(|err| format!("删除卡号文件失败：{err}"))?;
                }
            } else {
                platform::write_aime_card(&self.aime_card_path, &card)
                    .map_err(|err| format!("保存卡号文件失败：{err}"))?;
            }
            self.editor.clear_aime_card_dirty();
        }

        let (wrote, backup) = self
            .editor
            .loaded()
            .save_if_needed()
            .map_err(|err| format!("保存 AppleChu.toml 失败：{err}"))?;

        self.editor.mark_saved();

        if let Some(backup_path) = backup {
            let name = backup_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("AppleChu.toml.v1.bak");
            self.set_status(format!("已保存并备份旧配置为 {name}"), false);
        } else if wrote {
            self.set_status("已保存", false);
        } else {
            self.set_status("配置无变化", false);
        }
        Ok(())
    }

    fn apply_dropped_file(&mut self, target: DropTarget, path: &Path) -> Result<(), String> {
        if !target.accepts_path(path) {
            return Err(target.rejected_hint().to_owned());
        }
        let rel = platform::to_relative_if_inside(&self.dir, path);
        self.editor.apply_file_path(target, rel)?;
        self.refresh_aime_card_path();
        Ok(())
    }

    fn handle_editor_action(&mut self, action: EditorAction) {
        match action {
            EditorAction::RefreshComPorts => {
                self.editor.environment_mut().com_ports = platform::enumerate_com_ports();
            }
            EditorAction::PickFile(kind) => {
                let (title, filter_name, exts, target): (&str, &str, &[&str], DropTarget) =
                    match kind {
                        FilePickKind::AimeFileOrDll => (
                            "选择卡号文件或 AimeIO DLL",
                            "Aime 文件",
                            &["txt", "dll"],
                            DropTarget::Aime,
                        ),
                        FilePickKind::AimeDll => {
                            ("选择 AimeIO DLL", "DLL", &["dll"], DropTarget::Aime)
                        }
                        FilePickKind::ControllerDll => (
                            "选择 ChuniIO DLL",
                            "DLL",
                            &["dll"],
                            DropTarget::ControllerDll,
                        ),
                        FilePickKind::ChuniIo32 => (
                            "选择 32 位 ChuniIO DLL",
                            "DLL",
                            &["dll"],
                            DropTarget::ChuniIo32,
                        ),
                        FilePickKind::ChuniIo64 => (
                            "选择 64 位 ChuniIO DLL",
                            "DLL",
                            &["dll"],
                            DropTarget::ChuniIo64,
                        ),
                    };
                if let Some(file) = platform::pick_file(title, Some(&self.dir), filter_name, exts) {
                    if let Err(err) = self.apply_dropped_file(target, &file) {
                        self.set_status(err, true);
                    }
                }
            }
        }
    }

    fn request_action(&mut self, action: PendingAction) {
        if self.editor.is_dirty() {
            self.confirm_error = None;
            self.pending_action = Some(action);
        } else {
            self.run_action(action, None);
        }
    }

    fn run_action(&mut self, action: PendingAction, ctx: Option<&egui::Context>) {
        match action {
            PendingAction::Close => {
                self.allow_close = true;
                if let Some(ctx) = ctx {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            PendingAction::SwitchDir(dir) => {
                self.reload_dir(dir, "已切换目录");
            }
            PendingAction::Reload => {
                let dir = self.dir.clone();
                self.reload_dir(dir, "已重新加载配置");
            }
        }
    }

    fn draw_confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending_action.clone() else {
            return;
        };
        if !self.editor.is_dirty() {
            self.pending_action = None;
            self.confirm_error = None;
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.pending_action = None;
            self.confirm_error = None;
            return;
        }

        // 半透明遮罩拦截背景点击，避免用户在弹窗未处理时继续改动表单
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::new("close_confirm_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter()
                    .rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(70));
            });

        let can_save = self.editor.can_save();
        let (body, save_label, discard_label) = match action {
            PendingAction::Close => (
                "当前配置尚未保存，是否保存后再退出？",
                "保存并退出",
                "不保存退出",
            ),
            PendingAction::SwitchDir(_) => (
                "当前配置尚未保存，切换目录会丢失更改。",
                "保存并切换",
                "放弃修改",
            ),
            PendingAction::Reload => (
                "当前配置尚未保存，重新加载会丢失更改。",
                "保存并重载",
                "放弃修改",
            ),
        };
        let mut save_and_run = false;
        let mut discard_and_run = false;
        let mut cancel = false;

        egui::Window::new("未保存的修改")
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(360.0)
            .show(ctx, |ui| {
                ui.set_min_width(320.0);
                ui.set_max_width(360.0);
                ui.add_space(4.0);
                ui.label(body);
                if let Some(err) = self
                    .confirm_error
                    .as_deref()
                    .or_else(|| self.editor.aime_card_error())
                {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).color(BANNER_ERR_TEXT).size(12.5));
                } else if !self.editor.is_valid() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("当前配置存在校验错误，无法直接保存")
                            .color(BANNER_ERR_TEXT)
                            .size(12.5),
                    );
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let clicked = if can_save {
                            primary_button(ui, save_label)
                        } else {
                            ui.add_enabled(false, egui::Button::new(save_label))
                                .clicked()
                        };
                        if clicked {
                            save_and_run = true;
                        }
                        if ui.button(discard_label).clicked() {
                            discard_and_run = true;
                        }
                        if ui.button("取消").clicked() {
                            cancel = true;
                        }
                    });
                });
            });

        if save_and_run {
            match self.save() {
                Ok(()) => {
                    self.pending_action = None;
                    self.confirm_error = None;
                    self.run_action(action, Some(ctx));
                }
                Err(err) => {
                    self.confirm_error = Some(err);
                }
            }
        } else if discard_and_run {
            self.pending_action = None;
            self.confirm_error = None;
            self.run_action(action, Some(ctx));
        } else if cancel {
            self.pending_action = None;
            self.confirm_error = None;
        }
    }

    fn hovered_drag_path(&self, ctx: &egui::Context) -> Option<PathBuf> {
        ctx.input(|i| {
            i.raw
                .hovered_files
                .first()
                .and_then(|file| file.path.clone())
                .or_else(|| (!i.raw.hovered_files.is_empty()).then(PathBuf::new))
        })
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        let pointer = ctx.input(|i| i.pointer.latest_pos().or(i.pointer.hover_pos()));
        for file in dropped {
            let path = file.path().to_path_buf();
            if is_config_file(&path) {
                if let Some(parent) = path.parent() {
                    self.request_action(PendingAction::SwitchDir(parent.to_path_buf()));
                    return;
                }
            }
            if let Some(pos) = pointer {
                if let Some((target, _)) =
                    self.drop_rects.iter().find(|(_, rect)| rect.contains(pos))
                {
                    match self.apply_dropped_file(*target, &path) {
                        Ok(()) => self.set_status("已填入拖入的文件路径", false),
                        Err(msg) => self.set_status(msg, true),
                    }
                    return;
                }
            }
            self.set_status(
                "请将文件拖放到对应的输入框上，或拖入 AppleChu.toml 切换目录",
                true,
            );
        }
    }

    fn draw_drag_overlays(&self, ctx: &egui::Context) {
        let Some(dragged) = self.hovered_drag_path(ctx) else {
            return;
        };
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("drag_overlay"),
        ));

        if !dragged.as_os_str().is_empty() && is_config_file(&dragged) {
            let screen = ctx.content_rect().shrink(3.0);
            painter.rect(
                screen,
                CornerRadius::same(8),
                DROP_TOML_FILL,
                Stroke::new(2.5, DROP_TOML_STROKE),
                StrokeKind::Inside,
            );
            return;
        }

        let pointer = ctx.input(|i| i.pointer.latest_pos().or(i.pointer.hover_pos()));
        let unknown_path = dragged.as_os_str().is_empty();
        for (target, rect) in &self.drop_rects {
            let is_hovered = pointer.is_some_and(|p| rect.contains(p));
            let accepted = !unknown_path && target.accepts_path(&dragged);
            let width = if is_hovered { 2.5 } else { 1.5 };
            let (fill, stroke) = if accepted {
                (DROP_OK_FILL, Stroke::new(width, DROP_OK_STROKE))
            } else {
                (DROP_BAD_FILL, Stroke::new(width, DROP_BAD_STROKE))
            };
            painter.rect(
                rect.expand(2.0),
                CornerRadius::same(6),
                fill,
                stroke,
                StrokeKind::Inside,
            );
        }
    }

    fn draw_top_banners(&self, ui: &mut egui::Ui) {
        let has_dll_banner = !self.dll_report.is_ok();
        let has_migration = self.editor.migrated_from_v1();
        let errors: Vec<String> = self
            .editor
            .errors()
            .into_iter()
            .map(|d| d.message.clone())
            .collect();
        if !has_dll_banner && !has_migration && errors.is_empty() {
            return;
        }

        egui::Panel::top("banners")
            .frame(
                egui::Frame::new()
                    .fill(theme::PAGE_BG)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if self.dll_report.has_read_error() {
                    let details: Vec<String> = self
                        .dll_report
                        .read_errors()
                        .into_iter()
                        .map(|(name, err)| format!("{name}: {err}"))
                        .collect();
                    banner_box(
                        ui,
                        BANNER_ERR_BG,
                        BANNER_ERR_TEXT,
                        &format!("无法读取 DLL 版本信息（{}）", details.join("；")),
                    );
                } else if self.dll_report.has_mismatch() {
                    let mut parts = Vec::new();
                    if matches!(self.dll_report.winhttp, DllStatus::Mismatch { .. }) {
                        parts.push("winhttp.dll");
                    }
                    if matches!(self.dll_report.winmm, DllStatus::Mismatch { .. }) {
                        parts.push("winmm.dll");
                    }
                    banner_box(
                        ui,
                        BANNER_ERR_BG,
                        BANNER_ERR_TEXT,
                        &format!(
                            "配置器与当前目录中的 {} 版本不一致，请重新解压同一份发布包",
                            parts.join("、")
                        ),
                    );
                } else if self.dll_report.has_missing() {
                    let mut parts = Vec::new();
                    if self.dll_report.winhttp == DllStatus::Missing {
                        parts.push("winhttp.dll");
                    }
                    if self.dll_report.winmm == DllStatus::Missing {
                        parts.push("winmm.dll");
                    }
                    banner_box(
                        ui,
                        BANNER_WARN_BG,
                        BANNER_WARN_TEXT,
                        &format!(
                            "未在当前目录找到 {}，请将配置器放在游戏 bin 目录中",
                            parts.join("、")
                        ),
                    );
                }

                if has_migration {
                    banner_box(
                        ui,
                        BANNER_INFO_BG,
                        BANNER_INFO_TEXT,
                        "已转换旧版配置，点击保存将备份原文件为 AppleChu.toml.v1.bak",
                    );
                }

                if !errors.is_empty() {
                    let text = if errors.len() == 1 {
                        errors[0].clone()
                    } else {
                        errors.join("\n")
                    };
                    banner_box(ui, BANNER_ERR_BG, BANNER_ERR_TEXT, &text);
                }
            });
    }

    fn draw_bottom_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("bottom_bar")
            .frame(
                egui::Frame::new()
                    .fill(theme::BOTTOM_BG)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), theme::CONTROL_HEIGHT),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        let dir_text = self.dir.to_string_lossy().to_string();
                        ui.add(
                            egui::Label::new(
                                RichText::new(&dir_text).size(12.5).color(theme::TEXT_MUTED),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&dir_text);
                        if ui.button("切换目录").clicked() {
                            if let Some(dir) =
                                platform::pick_folder("选择游戏 bin 目录", Some(&self.dir))
                            {
                                self.request_action(PendingAction::SwitchDir(dir));
                            }
                        }

                        if let Some((msg, is_err)) = &self.status {
                            let color = if *is_err {
                                BANNER_ERR_TEXT
                            } else {
                                Color32::from_rgb(0x1F, 0x6F, 0x3D)
                            };
                            ui.label(RichText::new(msg).small().color(color));
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let can_save = self.editor.can_save();
                            let needs_save = self.editor.is_dirty();
                            let save_label = if needs_save { "保存 *" } else { "保存" };
                            let save_clicked = if needs_save && can_save {
                                primary_button(ui, save_label)
                            } else {
                                ui.add_enabled(can_save, egui::Button::new(save_label))
                                    .clicked()
                            };
                            if save_clicked {
                                if let Err(err) = self.save() {
                                    self.set_status(err, true);
                                }
                            }
                            if ui.button("重新加载").clicked() {
                                self.request_action(PendingAction::Reload);
                            }
                            if ui.button("打开配置文件").clicked() {
                                let path = self.editor.loaded().config_path();
                                if !path.exists() {
                                    if let Err(err) = self.save() {
                                        self.set_status(err, true);
                                    }
                                }
                                if let Err(err) = platform::open_file_default(&path) {
                                    self.set_status(err, true);
                                }
                            }
                        });
                    },
                );
            });
    }
}

impl eframe::App for ConfigApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drop_rects.clear();

        self.draw_top_banners(ui);
        self.draw_bottom_bar(ui);

        let options = EditorShowOptions {
            use_builtin_theme: false,
            show_banners: false,
            show_aime_card: true,
            show_file_browse: true,
            show_com_refresh: true,
            show_drop_hints: true,
        };
        let output = self.editor.show_with_options(ui, &options);
        if output.changed {
            self.refresh_aime_card_path();
        }
        if let Some(hint) = output.status_hint {
            self.set_status(hint, true);
        }
        if let Some(action) = output.action {
            self.handle_editor_action(action);
        }
        self.drop_rects = output.drop_rects;

        if !output.recording_key_before
            && !self.editor.is_recording_key()
            && ctx.input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::S,
                ))
            })
        {
            if let Err(err) = self.save() {
                self.set_status(err, true);
            }
        }

        self.draw_drag_overlays(&ctx);
        self.handle_dropped_files(&ctx);

        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_close
            && self.editor.is_dirty()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_error = None;
            self.pending_action = Some(PendingAction::Close);
        }
        self.draw_confirm_dialog(&ctx);
    }
}

fn primary_button(ui: &mut egui::Ui, text: &str) -> bool {
    ui.scope(|ui| {
        let visuals = &mut ui.style_mut().visuals;
        visuals.widgets.inactive.weak_bg_fill = theme::PRIMARY_BTN_BG;
        visuals.widgets.inactive.bg_fill = theme::PRIMARY_BTN_BG;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, theme::ACCENT);
        visuals.widgets.hovered.weak_bg_fill = theme::PRIMARY_BTN_HOVER;
        visuals.widgets.hovered.bg_fill = theme::PRIMARY_BTN_HOVER;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, theme::ACCENT_DEEP);
        ui.add(egui::Button::new(
            RichText::new(text).strong().color(theme::TEXT_PRIMARY),
        ))
        .clicked()
    })
    .inner
}

fn banner_box(ui: &mut egui::Ui, bg: Color32, fg: Color32, text: &str) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(fg).size(12.5));
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_aime_card_removes_existing_card_file() {
        let dir = std::env::temp_dir().join(format!("applechu-gui-card-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("DEVICE")).unwrap();
        let card_path = dir.join("DEVICE").join("aime.txt");
        std::fs::write(&card_path, "01234567890123456789\r\n").unwrap();

        let mut app = ConfigApp::new(dir.clone());
        app.editor.loaded_mut().config.server.keychip = "A69E-01A88888888".to_owned();
        app.editor.loaded_mut().config.cabinet.aime = AimeMode::File(None);
        app.editor.edit_aime_card(String::new());
        app.save().unwrap();
        assert!(!card_path.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
