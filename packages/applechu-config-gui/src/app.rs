//! AppleChuConfig 主界面：左侧 10 项分类导航 + 右侧卡片化滚动表单 + 绿/红/蓝文件拖放反馈。

use std::path::PathBuf;

use applechu_config::{AimeMode, CabinetMode, ControllerMode, DllStatus};
use eframe::egui::{self, Align2, Color32, CornerRadius, Rect, RichText, Stroke, StrokeKind, Vec2};

use crate::keys::egui_key_to_vk;
use crate::platform;
use crate::state::{is_config_file, AppState, DropTarget, KeySlot, Page};
use crate::theme;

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

#[derive(Clone, Copy, Eq, PartialEq)]
enum AimeKind {
    Com,
    ComRedirect,
    DefaultFile,
    CustomFile,
    Dll,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ControllerKind {
    Keyboard,
    Native,
    Dll,
    Split,
}

#[derive(Clone, Debug)]
enum PendingAction {
    Close,
    SwitchDir(PathBuf),
    Reload,
}

pub struct ConfigApp {
    state: AppState,
    drop_rects: Vec<(DropTarget, Rect)>,
    pending_action: Option<PendingAction>,
    confirm_error: Option<String>,
    allow_close: bool,
}

impl ConfigApp {
    pub fn new(initial_dir: PathBuf) -> Self {
        Self {
            state: AppState::load(initial_dir),
            drop_rects: Vec::new(),
            pending_action: None,
            confirm_error: None,
            allow_close: false,
        }
    }

    fn has_unsaved_changes(&self) -> bool {
        self.state.dirty || self.state.aime_card_dirty || self.state.loaded.migrated_from_v1
    }

    fn request_action(&mut self, action: PendingAction) {
        if self.has_unsaved_changes() {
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
                self.state.switch_dir(dir);
            }
            PendingAction::Reload => {
                self.state.reload();
            }
        }
    }

    fn draw_confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending_action.clone() else {
            return;
        };
        if !self.has_unsaved_changes() {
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

        let can_save = self.state.can_save();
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
                    .or_else(|| self.state.aime_card_error())
                {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).color(BANNER_ERR_TEXT).size(12.5));
                } else if !self.state.loaded.is_valid() {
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
            match self.state.save() {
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

    fn capture_recording_key(&mut self, ctx: &egui::Context) {
        let Some(slot) = self.state.recording_key else {
            return;
        };
        let events = ctx.input(|i| i.events.clone());
        for event in events {
            if let egui::Event::Key {
                key, pressed: true, ..
            } = event
            {
                if key == egui::Key::Escape {
                    self.state.recording_key = None;
                    return;
                }
                if let Some(vk) = egui_key_to_vk(key) {
                    self.state.set_key(slot, Some(vk));
                    self.state.recording_key = None;
                    return;
                }
            }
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
                    match self.state.apply_dropped_file(*target, &path) {
                        Ok(()) => self.state.set_status("已填入拖入的文件路径", false),
                        Err(msg) => self.state.set_status(msg, true),
                    }
                    return;
                }
            }
            self.state.set_status(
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

    fn draw_top_banners(&mut self, ui: &mut egui::Ui) {
        let has_dll_banner = !self.state.dll_report.is_ok();
        let has_migration = self.state.loaded.migrated_from_v1;
        let errors: Vec<String> = self
            .state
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
                if self.state.dll_report.has_read_error() {
                    let details: Vec<String> = self
                        .state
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
                } else if self.state.dll_report.has_mismatch() {
                    let mut parts = Vec::new();
                    if matches!(self.state.dll_report.winhttp, DllStatus::Mismatch { .. }) {
                        parts.push("winhttp.dll");
                    }
                    if matches!(self.state.dll_report.winmm, DllStatus::Mismatch { .. }) {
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
                } else if self.state.dll_report.has_missing() {
                    let mut parts = Vec::new();
                    if self.state.dll_report.winhttp == DllStatus::Missing {
                        parts.push("winhttp.dll");
                    }
                    if self.state.dll_report.winmm == DllStatus::Missing {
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
                        let dir_text = self.state.dir.to_string_lossy().to_string();
                        ui.add(
                            egui::Label::new(
                                RichText::new(&dir_text).size(12.5).color(theme::TEXT_MUTED),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&dir_text);
                        if ui.button("切换目录").clicked() {
                            if let Some(dir) =
                                platform::pick_folder("选择游戏 bin 目录", Some(&self.state.dir))
                            {
                                self.request_action(PendingAction::SwitchDir(dir));
                            }
                        }

                        if let Some((msg, is_err)) = &self.state.status {
                            let color = if *is_err {
                                BANNER_ERR_TEXT
                            } else {
                                Color32::from_rgb(0x1F, 0x6F, 0x3D)
                            };
                            ui.label(RichText::new(msg).small().color(color));
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let can_save = self.state.can_save();
                            let needs_save = self.has_unsaved_changes();
                            let save_label = if needs_save { "保存 *" } else { "保存" };
                            let save_clicked = if needs_save && can_save {
                                primary_button(ui, save_label)
                            } else {
                                ui.add_enabled(can_save, egui::Button::new(save_label))
                                    .clicked()
                            };
                            if save_clicked {
                                if let Err(err) = self.state.save() {
                                    self.state.set_status(err, true);
                                }
                            }
                            if ui.button("重新加载").clicked() {
                                self.request_action(PendingAction::Reload);
                            }
                            if ui.button("打开配置文件").clicked() {
                                let path = self.state.loaded.config_path();
                                if !path.exists() {
                                    if let Err(err) = self.state.save() {
                                        self.state.set_status(err, true);
                                    }
                                }
                                if let Err(err) = platform::open_file_default(&path) {
                                    self.state.set_status(err, true);
                                }
                            }
                        });
                    },
                );
            });
    }

    fn draw_sidebar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("sidebar")
            .exact_size(152.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::SIDEBAR_BG)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(8, 10)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                for page in Page::ALL {
                    let selected = self.state.page == page;
                    if sidebar_item(ui, page.label(), selected).clicked() {
                        self.state.page = page;
                        self.state.recording_key = None;
                    }
                }
            });
    }

    fn draw_content(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::PAGE_BG)
                    .inner_margin(egui::Margin::symmetric(20, 16)),
            )
            .show(ui, |ui| {
                ui.label(
                    RichText::new(self.state.page.label())
                        .size(19.0)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.add_space(10.0);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    match self.state.page {
                        Page::Server => self.draw_server(ui),
                        Page::Cabinet => self.draw_cabinet(ui),
                        Page::Input => self.draw_input(ui),
                        Page::Display => self.draw_display(ui),
                        Page::Audio => self.draw_audio(ui),
                        Page::Gameplay => self.draw_gameplay(ui),
                        Page::Unlocker => self.draw_unlocker(ui),
                        Page::Debug => self.draw_debug(ui),
                        Page::Advanced => self.draw_advanced(ui),
                        Page::DoNotDisable => self.draw_do_not_disable(ui),
                    }
                });
            });
    }

    fn draw_server(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        section_card(ui, None, |ui| {
            egui::Grid::new("server_grid")
                .num_columns(2)
                .spacing([16.0, 10.0])
                .show(ui, |ui| {
                    ui.label("服务器地址");
                    changed |= ui
                        .add(text_input(
                            &mut self.state.loaded.config.server.default,
                            320.0,
                        ))
                        .changed();
                    ui.end_row();

                    ui.label("AimeDB 地址");
                    if ui
                        .add(
                            text_input(&mut self.state.aimedb_input, 320.0)
                                .hint_text("留空则跟随服务器地址"),
                        )
                        .changed()
                    {
                        let trimmed = self.state.aimedb_input.trim();
                        self.state.loaded.config.server.aimedb =
                            (!trimmed.is_empty()).then(|| trimmed.to_owned());
                        changed = true;
                    }
                    ui.end_row();

                    ui.label("狗号");
                    changed |= ui
                        .add(text_input(
                            &mut self.state.loaded.config.server.keychip,
                            320.0,
                        ))
                        .changed();
                    ui.end_row();

                    ui.label("游戏代号");
                    changed |= ui
                        .add(text_input(
                            &mut self.state.loaded.config.server.game_id,
                            140.0,
                        ))
                        .changed();
                    ui.end_row();
                });
        });
        if changed {
            self.state.mark_changed();
        }
    }

    fn draw_cabinet(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        section_card(ui, None, |ui| {
            egui::Grid::new("cabinet_grid")
                .num_columns(2)
                .spacing([16.0, 10.0])
                .show(ui, |ui| {
                    ui.label("机台模式");
                    let current_label = match self.state.loaded.config.cabinet.mode {
                        CabinetMode::Sp => "SP (120Hz)",
                        CabinetMode::Cvt => "CVT (60Hz)",
                    };
                    combo_box("cabinet_mode", current_label).show_ui(ui, |ui| {
                        if ui
                            .selectable_value(
                                &mut self.state.loaded.config.cabinet.mode,
                                CabinetMode::Sp,
                                "SP (120Hz)",
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .selectable_value(
                                &mut self.state.loaded.config.cabinet.mode,
                                CabinetMode::Cvt,
                                "CVT (60Hz)",
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    });
                    ui.end_row();
                });

            ui.add_space(6.0);
            changed |= ui
                .checkbox(&mut self.state.loaded.config.cabinet.lan_slave, "联机从机")
                .changed();
            changed |= ui
                .checkbox(
                    &mut self.state.loaded.config.cabinet.auto_start_amdaemon,
                    "自动启动 AM Daemon",
                )
                .changed();
        });
        if changed {
            self.state.mark_changed();
        }
    }

    fn draw_input(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;

        let mut drop_rects = Vec::new();

        section_card(ui, Some("读卡器"), |ui| {
            let mut aime_kind = match &self.state.loaded.config.cabinet.aime {
                AimeMode::Com => AimeKind::Com,
                AimeMode::ComRedirect(_) => AimeKind::ComRedirect,
                AimeMode::File(None) => AimeKind::DefaultFile,
                AimeMode::File(Some(_)) => AimeKind::CustomFile,
                AimeMode::Dll(_) => AimeKind::Dll,
            };
            let prev_aime_kind = aime_kind;
            combo_box(
                "aime_mode",
                match aime_kind {
                    AimeKind::Com => "串口读卡器（默认）",
                    AimeKind::ComRedirect => "串口读卡器（指定端口）",
                    AimeKind::DefaultFile => "虚拟读卡器（aime.txt）",
                    AimeKind::CustomFile => "自定义卡号文件",
                    AimeKind::Dll => "外部 AimeIO DLL",
                },
            )
            .width(240.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut aime_kind, AimeKind::Com, "串口读卡器（默认）");
                ui.selectable_value(
                    &mut aime_kind,
                    AimeKind::ComRedirect,
                    "串口读卡器（指定端口）",
                );
                ui.selectable_value(
                    &mut aime_kind,
                    AimeKind::DefaultFile,
                    "虚拟读卡器（aime.txt）",
                );
                ui.selectable_value(&mut aime_kind, AimeKind::CustomFile, "自定义卡号文件");
                ui.selectable_value(&mut aime_kind, AimeKind::Dll, "外部 AimeIO DLL");
            });
            if aime_kind != prev_aime_kind {
                self.state.loaded.config.cabinet.aime = match aime_kind {
                    AimeKind::Com => AimeMode::Com,
                    AimeKind::ComRedirect => {
                        let port = self
                            .state
                            .com_redirect_input
                            .trim()
                            .parse::<u32>()
                            .ok()
                            .filter(|p| (1..=255).contains(p))
                            .unwrap_or(4);
                        self.state.com_redirect_input = port.to_string();
                        AimeMode::ComRedirect(port)
                    }
                    AimeKind::DefaultFile => AimeMode::File(None),
                    AimeKind::CustomFile => {
                        let path = if self
                            .state
                            .aime_custom_path
                            .to_ascii_lowercase()
                            .ends_with(".txt")
                        {
                            self.state.aime_custom_path.clone()
                        } else {
                            "DEVICE\\aime.txt".to_owned()
                        };
                        self.state.aime_custom_path = path.clone();
                        AimeMode::File(Some(path))
                    }
                    AimeKind::Dll => {
                        let path = if self
                            .state
                            .aime_custom_path
                            .to_ascii_lowercase()
                            .ends_with(".dll")
                        {
                            self.state.aime_custom_path.clone()
                        } else {
                            self.state
                                .local_dlls
                                .first()
                                .cloned()
                                .unwrap_or_else(|| "aimeio.dll".to_owned())
                        };
                        self.state.aime_custom_path = path.clone();
                        AimeMode::Dll(path)
                    }
                };
                changed = true;
            }

            match aime_kind {
                AimeKind::ComRedirect => {
                    ui.horizontal(|ui| {
                        ui.label("COM 端口");
                        let current_port = self.state.com_redirect_input.trim().parse::<u32>().ok();
                        let selected_label = current_port
                            .and_then(|port| {
                                self.state
                                    .com_ports
                                    .iter()
                                    .find(|info| info.port == port)
                                    .map(|info| info.display_label())
                            })
                            .unwrap_or_else(|| format!("COM{}", self.state.com_redirect_input));
                        combo_box("com_port_pick", selected_label)
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                if self.state.com_ports.is_empty() {
                                    ui.label("未检测到串口");
                                }
                                for info in self.state.com_ports.clone() {
                                    if ui
                                        .selectable_label(
                                            current_port == Some(info.port),
                                            info.display_label(),
                                        )
                                        .clicked()
                                    {
                                        self.state.com_redirect_input = info.port.to_string();
                                        self.state.loaded.config.cabinet.aime =
                                            AimeMode::ComRedirect(info.port);
                                        changed = true;
                                    }
                                }
                            });
                        if ui
                            .add(text_input(&mut self.state.com_redirect_input, 60.0))
                            .changed()
                        {
                            if let Ok(port) = self.state.com_redirect_input.trim().parse::<u32>() {
                                if (1..=255).contains(&port) {
                                    self.state.loaded.config.cabinet.aime =
                                        AimeMode::ComRedirect(port);
                                    changed = true;
                                }
                            }
                        }
                        if ui.button("刷新").clicked() {
                            self.state.com_ports = platform::enumerate_com_ports();
                        }
                    });
                }
                AimeKind::DefaultFile | AimeKind::CustomFile => {
                    if aime_kind == AimeKind::CustomFile {
                        let resp = ui.horizontal(|ui| {
                            let edit = ui.add(
                                text_input(&mut self.state.aime_custom_path, 280.0)
                                    .hint_text("拖入 .txt 或 .dll 文件"),
                            );
                            if edit.changed() {
                                if let Ok(mode) = AimeMode::parse_str(&self.state.aime_custom_path)
                                {
                                    self.state.loaded.config.cabinet.aime = mode;
                                    changed = true;
                                }
                            }
                            if ui.button("浏览").clicked() {
                                if let Some(file) = platform::pick_file(
                                    "选择卡号文件或 AimeIO DLL",
                                    Some(&self.state.dir),
                                    "Aime 文件",
                                    &["txt", "dll"],
                                ) {
                                    if let Err(err) =
                                        self.state.apply_dropped_file(DropTarget::Aime, &file)
                                    {
                                        self.state.set_status(err, true);
                                    }
                                }
                            }
                        });
                        drop_rects.push((DropTarget::Aime, resp.response.rect));
                    }
                    let card_resp = ui.horizontal(|ui| {
                        ui.label("虚拟卡号");
                        let edit = ui.add(
                            text_input(&mut self.state.aime_card, 220.0).hint_text("20 位数字"),
                        );
                        if edit.changed() {
                            self.state.aime_card.retain(|ch| ch.is_ascii_digit());
                            self.state.aime_card.truncate(20);
                            self.state.aime_card_dirty = true;
                            self.state.dirty = true;
                        }
                        if ui.button("随机生成").clicked() {
                            self.state.aime_card = platform::random_aime_card();
                            self.state.aime_card_dirty = true;
                            self.state.dirty = true;
                        }
                    });
                    if aime_kind == AimeKind::DefaultFile {
                        drop_rects.push((DropTarget::Aime, card_resp.response.rect));
                    }
                }
                AimeKind::Dll => {
                    let resp = ui.horizontal(|ui| {
                        let edit = ui.add(
                            text_input(&mut self.state.aime_custom_path, 260.0)
                                .hint_text("拖入 .dll 或 .txt 文件"),
                        );
                        if edit.changed() {
                            if let Ok(mode) = AimeMode::parse_str(&self.state.aime_custom_path) {
                                self.state.loaded.config.cabinet.aime = mode;
                                changed = true;
                            }
                        }
                        if let Some(picked) =
                            local_dll_combo(ui, &self.state.local_dlls, "aime_dll_combo")
                        {
                            self.state.aime_custom_path = picked.clone();
                            self.state.loaded.config.cabinet.aime = AimeMode::Dll(picked);
                            changed = true;
                        }
                        if ui.button("浏览").clicked() {
                            if let Some(file) = platform::pick_file(
                                "选择 AimeIO DLL",
                                Some(&self.state.dir),
                                "DLL",
                                &["dll"],
                            ) {
                                if let Err(err) =
                                    self.state.apply_dropped_file(DropTarget::Aime, &file)
                                {
                                    self.state.set_status(err, true);
                                }
                            }
                        }
                    });
                    drop_rects.push((DropTarget::Aime, resp.response.rect));
                }
                AimeKind::Com => {
                    // 即使在默认模式下也留出拖放入口，方便直接拖入 DLL 或 txt
                    let resp = ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("可拖入 .dll 或 .txt 文件到此区域快速切换")
                                .small()
                                .color(theme::TEXT_MUTED),
                        );
                    });
                    drop_rects.push((DropTarget::Aime, resp.response.rect));
                }
            }
        });

        section_card(ui, Some("控制器"), |ui| {
            let mut ctrl_kind = match &self.state.loaded.config.cabinet.controller {
                ControllerMode::Keyboard => ControllerKind::Keyboard,
                ControllerMode::Native => ControllerKind::Native,
                ControllerMode::Dll(_) => ControllerKind::Dll,
                ControllerMode::Split => ControllerKind::Split,
            };
            let prev_ctrl_kind = ctrl_kind;
            combo_box(
                "controller_mode",
                match ctrl_kind {
                    ControllerKind::Keyboard => "键盘模拟",
                    ControllerKind::Native => "原装串口",
                    ControllerKind::Dll => "外部 ChuniIO DLL",
                    ControllerKind::Split => "32 / 64 位分离 DLL",
                },
            )
            .width(240.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut ctrl_kind, ControllerKind::Keyboard, "键盘模拟");
                ui.selectable_value(&mut ctrl_kind, ControllerKind::Native, "原装串口");
                ui.selectable_value(&mut ctrl_kind, ControllerKind::Dll, "外部 ChuniIO DLL");
                ui.selectable_value(&mut ctrl_kind, ControllerKind::Split, "32 / 64 位分离 DLL");
            });
            if ctrl_kind != prev_ctrl_kind {
                self.state.loaded.config.cabinet.controller = match ctrl_kind {
                    ControllerKind::Keyboard => ControllerMode::Keyboard,
                    ControllerKind::Native => ControllerMode::Native,
                    ControllerKind::Dll => {
                        let path = if self
                            .state
                            .controller_dll_input
                            .to_ascii_lowercase()
                            .ends_with(".dll")
                        {
                            self.state.controller_dll_input.clone()
                        } else {
                            self.state
                                .local_dlls
                                .first()
                                .cloned()
                                .unwrap_or_else(|| "chuniio.dll".to_owned())
                        };
                        self.state.controller_dll_input = path.clone();
                        ControllerMode::Dll(path)
                    }
                    ControllerKind::Split => ControllerMode::Split,
                };
                changed = true;
            }

            match ctrl_kind {
                ControllerKind::Dll => {
                    let resp = ui.horizontal(|ui| {
                        let edit = ui.add(
                            text_input(&mut self.state.controller_dll_input, 260.0)
                                .hint_text("拖入 .dll 文件"),
                        );
                        if edit.changed() {
                            if let Ok(mode) =
                                ControllerMode::parse_str(&self.state.controller_dll_input)
                            {
                                self.state.loaded.config.cabinet.controller = mode;
                                changed = true;
                            }
                        }
                        if let Some(picked) =
                            local_dll_combo(ui, &self.state.local_dlls, "ctrl_dll_combo")
                        {
                            self.state.controller_dll_input = picked.clone();
                            self.state.loaded.config.cabinet.controller =
                                ControllerMode::Dll(picked);
                            changed = true;
                        }
                        if ui.button("浏览").clicked() {
                            if let Some(file) = platform::pick_file(
                                "选择 ChuniIO DLL",
                                Some(&self.state.dir),
                                "DLL",
                                &["dll"],
                            ) {
                                if let Err(err) = self
                                    .state
                                    .apply_dropped_file(DropTarget::ControllerDll, &file)
                                {
                                    self.state.set_status(err, true);
                                }
                            }
                        }
                    });
                    drop_rects.push((DropTarget::ControllerDll, resp.response.rect));
                }
                ControllerKind::Split => {
                    let resp32 = ui.horizontal(|ui| {
                        ui.label("32 位 DLL");
                        if ui
                            .add(
                                text_input(&mut self.state.chuniio32_input, 220.0)
                                    .hint_text("拖入 32 位 .dll"),
                            )
                            .changed()
                        {
                            let trimmed = self.state.chuniio32_input.trim();
                            self.state.loaded.config.cabinet.chuniio32 =
                                (!trimmed.is_empty()).then(|| trimmed.to_owned());
                            changed = true;
                        }
                        if let Some(picked) =
                            local_dll_combo(ui, &self.state.local_dlls, "ctrl_32_combo")
                        {
                            self.state.chuniio32_input = picked.clone();
                            self.state.loaded.config.cabinet.chuniio32 = Some(picked);
                            changed = true;
                        }
                        if ui.button("浏览").clicked() {
                            if let Some(file) = platform::pick_file(
                                "选择 32 位 ChuniIO DLL",
                                Some(&self.state.dir),
                                "DLL",
                                &["dll"],
                            ) {
                                if let Err(err) =
                                    self.state.apply_dropped_file(DropTarget::ChuniIo32, &file)
                                {
                                    self.state.set_status(err, true);
                                }
                            }
                        }
                    });
                    drop_rects.push((DropTarget::ChuniIo32, resp32.response.rect));

                    let resp64 = ui.horizontal(|ui| {
                        ui.label("64 位 DLL");
                        if ui
                            .add(
                                text_input(&mut self.state.chuniio64_input, 220.0)
                                    .hint_text("拖入 64 位 .dll"),
                            )
                            .changed()
                        {
                            let trimmed = self.state.chuniio64_input.trim();
                            self.state.loaded.config.cabinet.chuniio64 =
                                (!trimmed.is_empty()).then(|| trimmed.to_owned());
                            changed = true;
                        }
                        if let Some(picked) =
                            local_dll_combo(ui, &self.state.local_dlls, "ctrl_64_combo")
                        {
                            self.state.chuniio64_input = picked.clone();
                            self.state.loaded.config.cabinet.chuniio64 = Some(picked);
                            changed = true;
                        }
                        if ui.button("浏览").clicked() {
                            if let Some(file) = platform::pick_file(
                                "选择 64 位 ChuniIO DLL",
                                Some(&self.state.dir),
                                "DLL",
                                &["dll"],
                            ) {
                                if let Err(err) =
                                    self.state.apply_dropped_file(DropTarget::ChuniIo64, &file)
                                {
                                    self.state.set_status(err, true);
                                }
                            }
                        }
                    });
                    drop_rects.push((DropTarget::ChuniIo64, resp64.response.rect));
                }
                ControllerKind::Keyboard | ControllerKind::Native => {
                    let resp = ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("可拖入 .dll 文件到此区域快速切换")
                                .small()
                                .color(theme::TEXT_MUTED),
                        );
                    });
                    drop_rects.push((DropTarget::ControllerDll, resp.response.rect));
                }
            }
        });

        self.drop_rects.extend(drop_rects);

        section_card(ui, Some("按键绑定"), |ui| {
            egui::Grid::new("cabinet_keys_grid")
                .num_columns(3)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    self.key_row(ui, "测试键", KeySlot::Test, false);
                    self.key_row(ui, "服务键", KeySlot::Service, false);
                    self.key_row(ui, "投币键", KeySlot::Coin, false);
                });
        });

        if changed {
            self.state.mark_changed();
        }
    }

    fn key_row(&mut self, ui: &mut egui::Ui, label: &str, slot: KeySlot, clearable: bool) {
        let idx = slot as usize;
        ui.label(label);
        ui.horizontal(|ui| {
            let edit = ui.add(
                text_input(&mut self.state.key_inputs[idx], 110.0).hint_text(if clearable {
                    "留空关闭"
                } else {
                    "如 F1"
                }),
            );
            if edit.lost_focus() && !self.state.apply_key_text(slot) {
                self.state.set_status("无法识别的键名或键码", true);
            }
            let recording = self.state.recording_key == Some(slot);
            let btn_label = if recording {
                "按下按键..."
            } else {
                "录制"
            };
            let clicked = if recording {
                primary_button(ui, btn_label)
            } else {
                ui.button(btn_label).clicked()
            };
            if clicked {
                self.state.recording_key = if recording { None } else { Some(slot) };
            }
            if clearable && ui.button("清除").clicked() {
                self.state.set_key(slot, None);
                self.state.recording_key = None;
            }
        });
        ui.end_row();
    }

    fn draw_display(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let d = &mut self.state.loaded.config.display;
        section_card(ui, None, |ui| {
            changed |= ui.checkbox(&mut d.windowed, "窗口模式").changed();
            ui.add_enabled_ui(d.windowed, |ui| {
                changed |= ui.checkbox(&mut d.framed, "显示边框").changed();
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("显示器");
                let current_label = self
                    .state
                    .monitors
                    .iter()
                    .find(|m| m.index == d.monitor)
                    .map(|m| m.label.clone())
                    .unwrap_or_else(|| d.monitor.to_string());
                combo_box("monitor_select", current_label)
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        for monitor in &self.state.monitors {
                            if ui
                                .selectable_value(&mut d.monitor, monitor.index, &monitor.label)
                                .changed()
                            {
                                changed = true;
                            }
                        }
                    });
            });
            ui.add_space(6.0);
            changed |= ui.checkbox(&mut d.show_fps, "显示帧率").changed();
            changed |= ui.checkbox(&mut d.dpi_aware, "高 DPI 适配").changed();
        });
        if changed {
            self.state.mark_changed();
        }
    }

    fn draw_audio(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let d = &mut self.state.loaded.config.display;
        section_card(ui, None, |ui| {
            changed |= ui
                .checkbox(&mut d.force_shared_audio, "强制共享音频")
                .changed();
            changed |= ui
                .checkbox(&mut d.force_2ch_audio, "强制双声道音频")
                .changed();
        });
        if changed {
            self.state.mark_changed();
        }
    }

    fn draw_gameplay(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        section_card(ui, None, |ui| {
            let g = &mut self.state.loaded.config.gameplay;
            changed |= ui.checkbox(&mut g.free_play, "免费游玩").changed();
            changed |= ui.checkbox(&mut g.credit_freeze, "锁定投币数").changed();
            changed |= ui.checkbox(&mut g.skip_startup, "跳过启动画面").changed();
            changed |= ui.checkbox(&mut g.skip_warning, "跳过警告界面").changed();
            changed |= ui
                .checkbox(&mut g.skip_map_animation, "跳过地图动画")
                .changed();
            changed |= ui
                .checkbox(&mut g.disable_song_timer, "关闭选歌倒计时")
                .changed();
            changed |= ui
                .checkbox(&mut g.unlock_all_difficulty, "解锁全难度")
                .changed();
        });

        section_card(ui, None, |ui| {
            egui::Grid::new("gameplay_grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .show(ui, |ui| {
                    ui.label("免费游玩文本");
                    if ui
                        .add(
                            text_input(&mut self.state.free_play_text_input, 220.0)
                                .hint_text("留空关闭"),
                        )
                        .changed()
                    {
                        let trimmed = self.state.free_play_text_input.trim();
                        self.state.loaded.config.gameplay.free_play_text =
                            (!trimmed.is_empty()).then(|| trimmed.to_owned());
                        changed = true;
                    }
                    ui.end_row();

                    ui.label("单局最大曲数");
                    let mut enabled = self.state.loaded.config.gameplay.max_tracks.is_some();
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut enabled, "启用").changed() {
                            self.state.loaded.config.gameplay.max_tracks = enabled.then_some(4);
                            changed = true;
                        }
                        if let Some(val) = self.state.loaded.config.gameplay.max_tracks.as_mut() {
                            changed |= ui.add(egui::DragValue::new(val).range(1..=99)).changed();
                        }
                    });
                    ui.end_row();

                    ui.label("自定义版本号");
                    if ui
                        .add(
                            text_input(&mut self.state.custom_version_input, 220.0)
                                .hint_text("留空关闭"),
                        )
                        .changed()
                    {
                        let trimmed = self.state.custom_version_input.trim();
                        self.state.loaded.config.gameplay.custom_version =
                            (!trimmed.is_empty()).then(|| trimmed.to_owned());
                        changed = true;
                    }
                    ui.end_row();
                });
        });

        section_card(ui, Some("热键"), |ui| {
            egui::Grid::new("gameplay_keys_grid")
                .num_columns(3)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    self.key_row(ui, "自动游玩热键", KeySlot::Autoplay, true);
                    self.key_row(ui, "重开歌曲热键", KeySlot::RestartSong, true);
                });
        });

        if changed {
            self.state.mark_changed();
        }
    }

    fn draw_unlocker(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let u = &mut self.state.loaded.config.unlocker;
        section_card(ui, None, |ui| {
            changed |= ui.checkbox(&mut u.enable, "启用内存解锁").changed();
            ui.add_space(6.0);
            ui.add_enabled_ui(u.enable, |ui| {
                egui::Grid::new("unlocker_grid")
                    .num_columns(2)
                    .spacing([36.0, 8.0])
                    .show(ui, |ui| {
                        changed |= ui.checkbox(&mut u.chara, "角色").changed();
                        changed |= ui.checkbox(&mut u.music, "乐曲").changed();
                        ui.end_row();
                        changed |= ui.checkbox(&mut u.nameplate, "铭牌").changed();
                        changed |= ui.checkbox(&mut u.system_voice, "系统语音").changed();
                        ui.end_row();
                        changed |= ui.checkbox(&mut u.event, "活动").changed();
                        changed |= ui.checkbox(&mut u.map_icon, "地图图标").changed();
                        ui.end_row();
                        changed |= ui.checkbox(&mut u.trophy, "称号").changed();
                        ui.end_row();
                    });
            });
        });
        if changed {
            self.state.mark_changed();
        }
    }

    fn draw_debug(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let a = &mut self.state.loaded.config.advanced;
        section_card(ui, None, |ui| {
            changed |= ui.checkbox(&mut a.enable_console, "控制台窗口").changed();
            changed |= ui
                .checkbox(&mut a.hide_amdaemon_window, "隐藏 AM Daemon 窗口")
                .changed();
            changed |= ui
                .checkbox(&mut a.enable_crash_handler, "崩溃转储")
                .changed();
            changed |= ui.checkbox(&mut a.net_log, "网络日志").changed();
        });
        if changed {
            self.state.mark_changed();
        }
    }

    fn draw_advanced(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let eff_io4 = self.state.loaded.config.effective_io4();
        let eff_slider = self.state.loaded.config.effective_slider();
        let eff_led15093 = self.state.loaded.config.effective_led15093();
        let eff_vfd = self.state.loaded.config.effective_vfd();
        let eff_led_output = self.state.loaded.config.effective_led_output();
        let a = &mut self.state.loaded.config.advanced;

        section_card(ui, Some("硬件仿真覆盖"), |ui| {
            egui::Grid::new("hw_override_grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .show(ui, |ui| {
                    changed |= tristate_row(ui, "IO4", "ov_io4", &mut a.io4, eff_io4);
                    changed |= tristate_row(ui, "触摸条", "ov_slider", &mut a.slider, eff_slider);
                    changed |=
                        tristate_row(ui, "LED15093", "ov_led15093", &mut a.led15093, eff_led15093);
                    changed |= tristate_row(ui, "VFD", "ov_vfd", &mut a.vfd, eff_vfd);
                    changed |= tristate_row(
                        ui,
                        "LED 输出",
                        "ov_led_output",
                        &mut a.led_output,
                        eff_led_output,
                    );
                });
        });

        section_card(ui, Some("目录"), |ui| {
            egui::Grid::new("adv_paths_grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .show(ui, |ui| {
                    ui.label("AMFS 路径");
                    changed |= ui.add(text_input(&mut a.amfs, 240.0)).changed();
                    ui.end_row();
                    ui.label("AppData 路径");
                    changed |= ui.add(text_input(&mut a.appdata, 240.0)).changed();
                    ui.end_row();
                    ui.label("Option 路径");
                    changed |= ui.add(text_input(&mut a.option, 240.0)).changed();
                    ui.end_row();
                    ui.label("PCBID 序列号");
                    changed |= ui.add(text_input(&mut a.pcbid_serial, 240.0)).changed();
                    ui.end_row();
                });
        });

        section_card(ui, Some("选单计时器覆盖"), |ui| {
            egui::Grid::new("adv_timers_grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .show(ui, |ui| {
                    changed |= timer_row(ui, "选图计时器", &mut a.map_select_timer);
                    changed |= timer_row(ui, "选券计时器", &mut a.ticket_select_timer);
                    changed |= timer_row(ui, "段位计时器", &mut a.course_select_timer);
                });
        });

        if changed {
            self.state.mark_changed();
        }
    }

    fn draw_do_not_disable(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let a = &mut self.state.loaded.config.advanced;
        section_card(ui, None, |ui| {
            changed |= ui
                .checkbox(&mut a.disable_encryption, "关闭网络加密")
                .changed();
            changed |= ui.checkbox(&mut a.disable_tls, "关闭 TLS").changed();
            changed |= ui.checkbox(&mut a.bypass_1080p, "绕过 1080P").changed();
            changed |= ui.checkbox(&mut a.bypass_120hz, "绕过 120Hz").changed();
            changed |= ui.checkbox(&mut a.bypass_appuser, "绕过 AppUser").changed();
        });
        section_card(ui, None, |ui| {
            changed |= ui.checkbox(&mut a.vfs, "VFS").changed();
            changed |= ui.checkbox(&mut a.pcbid, "PCBID").changed();
            changed |= ui.checkbox(&mut a.amvideo, "AmVideo").changed();
            changed |= ui.checkbox(&mut a.dvd, "DVD").changed();
            changed |= ui.checkbox(&mut a.epay, "EPay").changed();
            changed |= ui.checkbox(&mut a.clock, "时钟").changed();
            changed |= ui.checkbox(&mut a.misc, "Misc").changed();
            changed |= ui.checkbox(&mut a.net_env, "NetEnv").changed();
        });
        if changed {
            self.state.mark_changed();
        }
    }
}

impl eframe::App for ConfigApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let was_recording = self.state.recording_key.is_some();
        self.drop_rects.clear();
        self.capture_recording_key(&ctx);
        if !was_recording
            && self.state.recording_key.is_none()
            && ctx.input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::S,
                ))
            })
        {
            if let Err(err) = self.state.save() {
                self.state.set_status(err, true);
            }
        }

        self.draw_top_banners(ui);
        self.draw_bottom_bar(ui);
        self.draw_sidebar(ui);
        self.draw_content(ui);

        self.draw_drag_overlays(&ctx);
        self.handle_dropped_files(&ctx);

        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_close
            && self.has_unsaved_changes()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_error = None;
            self.pending_action = Some(PendingAction::Close);
        }
        self.draw_confirm_dialog(&ctx);
    }
}

/// 自绘侧边栏导航项：固定文字绘制起点，避免悬停/激活时文字位移抖动。
fn sidebar_item(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter();

    let bg = if selected {
        Some(theme::NAV_ACTIVE)
    } else if response.hovered() {
        Some(theme::NAV_HOVER)
    } else {
        None
    };
    if let Some(fill) = bg {
        painter.rect_filled(rect, CornerRadius::same(8), fill);
    }
    if selected {
        let bar = Rect::from_min_size(
            egui::pos2(rect.left() + 4.0, rect.center().y - 8.0),
            Vec2::new(3.0, 16.0),
        );
        painter.rect_filled(bar, CornerRadius::same(2), theme::ACCENT);
    }

    let font_id = egui::FontId::proportional(13.5);
    let text_color = if selected {
        theme::TEXT_PRIMARY
    } else {
        Color32::from_rgb(0x4A, 0x46, 0x3E)
    };
    painter.text(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font_id,
        text_color,
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), selected, label)
    });
    response
}

fn section_card(ui: &mut egui::Ui, title: Option<&str>, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(theme::CARD_BG)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(title) = title {
                ui.label(
                    RichText::new(title)
                        .size(13.5)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.add_space(4.0);
            }
            add_contents(ui);
        });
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

fn text_input(text: &mut String, width: f32) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text)
        .desired_width(width)
        .margin(egui::Margin::symmetric(8, 4))
        .vertical_align(egui::Align::Center)
        .min_size(Vec2::new(width, theme::CONTROL_HEIGHT))
}

fn combo_box(id: &str, selected_text: impl Into<egui::WidgetText>) -> egui::ComboBox {
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected_text)
        .popup_style(theme::combo_popup_style())
}

fn local_dll_combo(ui: &mut egui::Ui, dlls: &[String], id: &str) -> Option<String> {
    let mut chosen = None;
    combo_box(id, "选择").width(68.0).show_ui(ui, |ui| {
        if dlls.is_empty() {
            ui.label("目录内无 DLL");
        }
        for dll in dlls {
            if ui.selectable_label(false, dll).clicked() {
                chosen = Some(dll.clone());
            }
        }
    });
    chosen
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

fn tristate_row(
    ui: &mut egui::Ui,
    label: &str,
    id: &str,
    value: &mut Option<bool>,
    auto_effective: bool,
) -> bool {
    let mut changed = false;
    let auto_text = if auto_effective {
        "自动（开）"
    } else {
        "自动（关）"
    };
    let selected = match *value {
        None => auto_text,
        Some(true) => "开启",
        Some(false) => "关闭",
    };
    ui.label(label);
    combo_box(id, selected).width(120.0).show_ui(ui, |ui| {
        changed |= ui.selectable_value(value, None, auto_text).changed();
        changed |= ui.selectable_value(value, Some(true), "开启").changed();
        changed |= ui.selectable_value(value, Some(false), "关闭").changed();
    });
    ui.end_row();
    changed
}

fn timer_row(ui: &mut egui::Ui, label: &str, value: &mut Option<i8>) -> bool {
    let mut changed = false;
    ui.label(label);
    let mut enabled = value.is_some();
    ui.horizontal(|ui| {
        if ui.checkbox(&mut enabled, "启用").changed() {
            *value = enabled.then_some(60);
            changed = true;
        }
        if let Some(secs) = value.as_mut() {
            changed |= ui
                .add(egui::DragValue::new(secs).range(-128..=127))
                .changed();
            ui.label("秒");
        }
    });
    ui.end_row();
    changed
}
