//! 独立桌面配置器外壳：复用 `applechu_config_gui::ConfigEditor`，负责安装模式、版本更新与文件读写。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use applechu_config::{
    current_channel, verify_dll_consistency_with_embedded, AimeMode, DllConsistencyReport,
    DllVersionRelation, LoadedConfig, ReleaseChannel, VERSION,
};
use applechu_config_gui::{
    is_config_file, section_card, theme, ConfigEditor, DropTarget, EditorAction, EditorShowOptions,
    EnvironmentOptions, FilePickKind,
};
use egui::{self, Align2, Color32, CornerRadius, Rect, RichText, Stroke, StrokeKind, Vec2};

use crate::installer::{self, EmbeddedDlls, InstallOutcome, TargetDirInspection};
use crate::platform;
use crate::updater::{self, FeedEntry, UpdateManager, UpdateSnapshot};

const DROP_OK_FILL: Color32 = Color32::from_rgba_premultiplied(7, 24, 10, 38);
const DROP_OK_STROKE: Color32 = Color32::from_rgb(0x2E, 0xA0, 0x43);
const DROP_BAD_FILL: Color32 = Color32::from_rgba_premultiplied(32, 7, 5, 38);
const DROP_BAD_STROKE: Color32 = Color32::from_rgb(0xD9, 0x30, 0x25);
const DROP_TOML_FILL: Color32 = Color32::from_rgba_premultiplied(3, 12, 24, 26);
const DROP_TOML_STROKE: Color32 = Color32::from_rgb(0x1A, 0x73, 0xE8);

#[derive(Clone, Debug)]
pub struct LaunchTarget {
    pub cli_dir: Option<PathBuf>,
    pub exe_path: Option<PathBuf>,
    pub exe_dir: PathBuf,
    pub post_update_dlls: bool,
    pub post_update_done: bool,
    pub initial_install_dir: Option<PathBuf>,
}

#[derive(Clone, Debug)]
enum PendingAction {
    Close,
    SwitchDir(PathBuf),
    Reload,
    UpdateAndRestart(FeedEntry),
}

#[derive(Clone, Debug)]
enum UpdateUiAction {
    CheckManual,
    StartDownload(FeedEntry),
    SwitchChannel(ReleaseChannel),
    CancelDownload,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReplaceConfirmKind {
    Downgrade,
    Unknown,
    Different,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum LaunchNotice {
    InstallComplete(InstallOutcome),
    SegatoolsMigrated { backup_dir_name: String },
}

struct InstallerState {
    exe_path: Option<PathBuf>,
    exe_dir: PathBuf,
    selected_dir: Option<PathBuf>,
    inspection: Option<TargetDirInspection>,
    can_open_local_config: bool,
    error: Option<String>,
    just_updated_version: Option<String>,
}

impl InstallerState {
    fn new(
        exe_path: Option<PathBuf>,
        exe_dir: PathBuf,
        can_open_local_config: bool,
        initial_install_dir: Option<PathBuf>,
        just_updated_version: Option<String>,
    ) -> Self {
        let selected_dir =
            initial_install_dir.or_else(|| installer::detect_default_install_dir(&exe_dir));
        let inspection = selected_dir.as_deref().map(installer::inspect_target_dir);
        Self {
            exe_path,
            exe_dir,
            selected_dir,
            inspection,
            can_open_local_config,
            error: None,
            just_updated_version,
        }
    }

    fn select_dir(&mut self, dir: PathBuf) {
        self.inspection = Some(installer::inspect_target_dir(&dir));
        self.selected_dir = Some(dir);
        self.error = None;
    }
}

struct EditorState {
    dir: PathBuf,
    editor: ConfigEditor,
    dll_report: DllConsistencyReport,
    aime_card_path: PathBuf,
    status: Option<(String, bool)>,
    drop_rects: Vec<(DropTarget, Rect)>,
    pending_action: Option<PendingAction>,
    confirm_error: Option<String>,
    pending_replace: Option<ReplaceConfirmKind>,
    launch_notice: Option<LaunchNotice>,
    migrated_from_segatools: bool,
    allow_close: bool,
    show_version_page: bool,
    was_focused: bool,
}

impl EditorState {
    fn new(dir: PathBuf, embedded: EmbeddedDlls) -> Self {
        let mut status = None;
        let (loaded, migrated_from_segatools) = match installer::load_segatools_if_no_config(&dir) {
            Some(Ok(loaded)) => (loaded, true),
            Some(Err(err)) => {
                status = Some((err, true));
                (LoadedConfig::load_from_dir(&dir), false)
            }
            None => (LoadedConfig::load_from_dir(&dir), false),
        };
        let dll_report =
            verify_dll_consistency_with_embedded(&dir, embedded.winhttp, embedded.winmm);
        let env = EnvironmentOptions {
            com_ports: platform::enumerate_com_ports(),
            monitors: platform::enumerate_monitors(),
            local_dlls: platform::scan_local_dlls(&dir),
        };
        let aime_card_path = dir.join(loaded.effective_aime_path().replace('\\', "/"));
        let aime_card = platform::read_aime_card(&aime_card_path);
        let mut editor = ConfigEditor::from_loaded(loaded, env);
        editor.set_aime_card(aime_card);

        Self {
            dir,
            editor,
            dll_report,
            aime_card_path,
            status,
            drop_rects: Vec::new(),
            pending_action: None,
            confirm_error: None,
            pending_replace: None,
            launch_notice: None,
            migrated_from_segatools,
            allow_close: false,
            show_version_page: false,
            was_focused: true,
        }
    }

    fn apply_post_update_dlls(&mut self, embedded: EmbeddedDlls) {
        // 仅在目录原本已有代理 DLL 时自动覆盖，避免在无 DLL 目录误释放组件
        if self.dll_report.both_missing() {
            self.set_status(format!("已更新至 {VERSION}"), false);
            return;
        }
        if !embedded.is_complete() {
            self.set_status(format!("已更新至 {VERSION}"), false);
            return;
        }
        match installer::write_embedded_dlls(&self.dir, embedded, None) {
            Ok(()) => {
                self.dll_report = verify_dll_consistency_with_embedded(
                    &self.dir,
                    embedded.winhttp,
                    embedded.winmm,
                );
                self.set_status(format!("已更新至 {VERSION}"), false);
            }
            Err(err) => {
                self.dll_report = verify_dll_consistency_with_embedded(
                    &self.dir,
                    embedded.winhttp,
                    embedded.winmm,
                );
                self.set_status(format!("已更新至 {VERSION}，但组件更新失败：{err}"), true);
            }
        }
    }

    fn is_dirty(&self) -> bool {
        self.editor.is_dirty() || self.migrated_from_segatools
    }

    fn reload_dir(&mut self, dir: PathBuf, embedded: EmbeddedDlls, status: &str) {
        let page = self.editor.page();
        *self = Self::new(dir, embedded);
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

    fn replace_dlls(&mut self, embedded: EmbeddedDlls, success_msg: &str) {
        match installer::write_embedded_dlls(&self.dir, embedded, Some(&self.dll_report)) {
            Ok(()) => {
                self.dll_report = verify_dll_consistency_with_embedded(
                    &self.dir,
                    embedded.winhttp,
                    embedded.winmm,
                );
                self.set_status(success_msg, false);
            }
            Err(err) => {
                self.set_status(err, true);
            }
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

        let seed_ini = if self.migrated_from_segatools {
            installer::read_segatools_text(&self.dir).and_then(Result::ok)
        } else {
            None
        };

        let (wrote, backup) = self
            .editor
            .loaded()
            .save_if_needed()
            .map_err(|err| format!("保存 AppleChu.toml 失败：{err}"))?;

        self.editor.mark_saved();

        if self.migrated_from_segatools {
            match installer::backup_segatools_files(&self.dir) {
                Ok(backup_name) => {
                    self.migrated_from_segatools = false;
                    applechu_config::sync_compat_segatools_ini(
                        &self.dir,
                        self.editor.loaded(),
                        seed_ini.as_deref(),
                    )
                    .map_err(|err| format!("生成兼容 segatools.ini 失败：{err}"))?;
                    self.set_status(format!("已保存并备份旧文件至 {backup_name} 目录"), false);
                    self.launch_notice = Some(LaunchNotice::SegatoolsMigrated {
                        backup_dir_name: backup_name,
                    });
                }
                Err(err) => {
                    return Err(format!("已保存 AppleChu.toml，但备份旧文件失败：{err}"));
                }
            }
        } else {
            applechu_config::sync_compat_segatools_ini(&self.dir, self.editor.loaded(), None)
                .map_err(|err| format!("同步兼容 segatools.ini 失败：{err}"))?;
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

    fn request_action(
        &mut self,
        action: PendingAction,
        embedded: EmbeddedDlls,
        updater: &UpdateManager,
        repaint: &Arc<dyn Fn() + Send + Sync>,
    ) {
        if self.is_dirty() {
            self.confirm_error = None;
            self.pending_action = Some(action);
        } else {
            self.run_action(action, embedded, None, updater, repaint);
        }
    }

    fn run_action(
        &mut self,
        action: PendingAction,
        embedded: EmbeddedDlls,
        ctx: Option<&egui::Context>,
        updater: &UpdateManager,
        repaint: &Arc<dyn Fn() + Send + Sync>,
    ) {
        match action {
            PendingAction::Close => {
                self.allow_close = true;
                if let Some(ctx) = ctx {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            PendingAction::SwitchDir(dir) => {
                self.reload_dir(dir, embedded, "已切换目录");
            }
            PendingAction::Reload => {
                let dir = self.dir.clone();
                self.reload_dir(dir, embedded, "已重新加载配置");
            }
            PendingAction::UpdateAndRestart(entry) => {
                updater.start_download(entry, Some(self.dir.clone()), repaint.clone());
            }
        }
    }

    fn draw_confirm_dialog(
        &mut self,
        ctx: &egui::Context,
        embedded: EmbeddedDlls,
        updater: &UpdateManager,
        repaint: &Arc<dyn Fn() + Send + Sync>,
    ) {
        let Some(action) = self.pending_action.clone() else {
            return;
        };
        if !self.is_dirty() {
            self.pending_action = None;
            self.confirm_error = None;
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.pending_action = None;
            self.confirm_error = None;
            return;
        }

        draw_modal_backdrop(ctx, "close_confirm_backdrop");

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
            PendingAction::UpdateAndRestart(_) => (
                "当前配置尚未保存，更新并重启会丢失更改。",
                "保存并更新",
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
                    ui.label(
                        RichText::new(err)
                            .color(theme::banner_err_text())
                            .size(12.5),
                    );
                } else if !self.editor.is_valid() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("当前配置存在校验错误，无法直接保存")
                            .color(theme::banner_err_text())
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
                    self.run_action(action, embedded, Some(ctx), updater, repaint);
                }
                Err(err) => {
                    self.confirm_error = Some(err);
                }
            }
        } else if discard_and_run {
            self.pending_action = None;
            self.confirm_error = None;
            self.run_action(action, embedded, Some(ctx), updater, repaint);
        } else if cancel {
            self.pending_action = None;
            self.confirm_error = None;
        }
    }

    fn draw_replace_confirm_dialog(&mut self, ctx: &egui::Context, embedded: EmbeddedDlls) {
        let Some(kind) = self.pending_replace else {
            return;
        };
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.pending_replace = None;
            return;
        }

        draw_modal_backdrop(ctx, "replace_confirm_backdrop");

        let affected = self.dll_report.affected_names().join("、");
        let (title, body, confirm_label, done_msg) = match kind {
            ReplaceConfirmKind::Downgrade => (
                "确认降级组件",
                format!("当前目录中的 {affected} 比此配置器更新，降级可能导致兼容性问题。确认仍要覆盖吗？"),
                "仍要降级",
                "已降级组件",
            ),
            ReplaceConfirmKind::Unknown => (
                "确认替换组件",
                format!("当前目录中的 {affected} 未识别为 AppleChu 文件，确认要覆盖替换吗？"),
                "确认替换",
                "已替换组件",
            ),
            ReplaceConfirmKind::Different => (
                "确认替换组件",
                format!(
                    "当前目录中的 {affected} 与此配置器版本号相同但内容不一致，确认要覆盖替换吗？"
                ),
                "确认替换",
                "已替换组件",
            ),
        };

        let mut confirmed = false;
        let mut cancel = false;

        egui::Window::new(title)
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(380.0)
            .show(ctx, |ui| {
                ui.set_min_width(320.0);
                ui.set_max_width(380.0);
                ui.add_space(4.0);
                ui.label(body);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(confirm_label).clicked() {
                            confirmed = true;
                        }
                        if ui.button("取消").clicked() {
                            cancel = true;
                        }
                    });
                });
            });

        if confirmed {
            self.pending_replace = None;
            self.replace_dlls(embedded, done_msg);
        } else if cancel {
            self.pending_replace = None;
        }
    }

    fn draw_launch_notice_dialog(&mut self, ctx: &egui::Context) {
        let Some(notice) = self.launch_notice.clone() else {
            return;
        };
        draw_modal_backdrop(ctx, "launch_notice_backdrop");

        let (title, detail, button_label) = match &notice {
            LaunchNotice::InstallComplete(outcome) => {
                let detail = outcome.migrated_segatools.then(|| {
                    let backup_name = outcome.backup_dir_name.as_deref().unwrap_or("backup");
                    format!("已从 segatools.ini 迁移配置，旧文件已备份至 {backup_name} 目录。")
                });
                ("安装完成", detail, "开始配置")
            }
            LaunchNotice::SegatoolsMigrated { backup_dir_name } => (
                "迁移完成",
                Some(format!(
                    "已保存 AppleChu.toml，旧文件已备份至 {backup_dir_name} 目录。"
                )),
                "知道了",
            ),
        };

        let mut close = false;
        egui::Window::new(title)
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(380.0)
            .show(ctx, |ui| {
                ui.set_min_width(320.0);
                ui.set_max_width(380.0);
                ui.add_space(4.0);
                ui.label("以后直接双击 chusanApp.exe 即可启动游戏。");
                if let Some(detail) = detail {
                    ui.add_space(6.0);
                    ui.label(RichText::new(detail).color(theme::text_muted()).size(12.5));
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_button(ui, button_label) {
                            close = true;
                        }
                    });
                });
            });

        if close {
            self.launch_notice = None;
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

    fn handle_dropped_files(
        &mut self,
        ctx: &egui::Context,
        embedded: EmbeddedDlls,
        updater: &UpdateManager,
        repaint: &Arc<dyn Fn() + Send + Sync>,
    ) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        let pointer = ctx.input(|i| i.pointer.latest_pos().or(i.pointer.hover_pos()));
        for file in dropped {
            let path = file.path().to_path_buf();
            if is_config_file(&path) {
                if let Some(parent) = path.parent() {
                    self.request_action(
                        PendingAction::SwitchDir(parent.to_path_buf()),
                        embedded,
                        updater,
                        repaint,
                    );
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

    fn draw_top_banners(&mut self, ui: &mut egui::Ui, embedded: EmbeddedDlls, embedded_host: bool) {
        let has_dll_banner = !embedded_host && !self.dll_report.is_ok();
        let has_migration = self.editor.migrated_from_v1();
        let has_segatools_migration = self.migrated_from_segatools;
        let option_conflict = self.editor.option_dir_conflict_message();
        let errors: Vec<String> = self
            .editor
            .errors()
            .into_iter()
            .map(|d| d.message.clone())
            .collect();
        if !has_dll_banner
            && !has_migration
            && !has_segatools_migration
            && option_conflict.is_none()
            && errors.is_empty()
        {
            return;
        }

        let can_replace = embedded.is_complete();
        let mut action_to_run = None;

        egui::Panel::top("banners")
            .frame(
                egui::Frame::new()
                    .fill(theme::page_bg())
                    .stroke(Stroke::new(1.0, theme::border()))
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if has_dll_banner {
                    if self.dll_report.has_read_error() {
                        let details: Vec<String> = self
                            .dll_report
                            .read_errors()
                            .into_iter()
                            .map(|(name, err)| format!("{name}: {err}"))
                            .collect();
                        banner_box(
                            ui,
                            theme::banner_err_bg(),
                            theme::banner_err_text(),
                            &format!("无法读取 DLL 版本信息（{}）", details.join("；")),
                        );
                    } else if self.dll_report.has_mismatch() {
                        let names = self.dll_report.affected_names().join("、");
                        match self
                            .dll_report
                            .overall_mismatch_relation()
                            .unwrap_or(DllVersionRelation::Different)
                        {
                            DllVersionRelation::Older => {
                                if banner_action_box(
                                    ui,
                                    theme::banner_info_bg(),
                                    theme::banner_info_text(),
                                    &format!("检测到新版组件（{names}）"),
                                    can_replace.then_some(("更新", true)),
                                ) {
                                    action_to_run = Some(BannerAction::UpdateNow("已更新组件"));
                                }
                            }
                            DllVersionRelation::Newer => {
                                if banner_action_box(
                                    ui,
                                    theme::banner_warn_bg(),
                                    theme::banner_warn_text(),
                                    "当前目录的组件比此配置器更新，建议使用新版配置器",
                                    can_replace.then_some(("仍要降级", false)),
                                ) {
                                    action_to_run =
                                        Some(BannerAction::Confirm(ReplaceConfirmKind::Downgrade));
                                }
                            }
                            DllVersionRelation::Unknown => {
                                if banner_action_box(
                                    ui,
                                    theme::banner_err_bg(),
                                    theme::banner_err_text(),
                                    &format!(
                                        "当前目录的 {names} 与此配置器版本不一致（非 AppleChu 文件）"
                                    ),
                                    can_replace.then_some(("替换", false)),
                                ) {
                                    action_to_run =
                                        Some(BannerAction::Confirm(ReplaceConfirmKind::Unknown));
                                }
                            }
                            DllVersionRelation::Different => {
                                if banner_action_box(
                                    ui,
                                    theme::banner_warn_bg(),
                                    theme::banner_warn_text(),
                                    &format!("当前目录的 {names} 与此配置器版本不一致"),
                                    can_replace.then_some(("替换", false)),
                                ) {
                                    action_to_run =
                                        Some(BannerAction::Confirm(ReplaceConfirmKind::Different));
                                }
                            }
                        }
                    } else if self.dll_report.has_missing() {
                        let names = self.dll_report.missing_names().join("、");
                        if banner_action_box(
                            ui,
                            theme::banner_warn_bg(),
                            theme::banner_warn_text(),
                            &format!("缺少组件（{names}）"),
                            can_replace.then_some(("补全", true)),
                        ) {
                            action_to_run = Some(BannerAction::UpdateNow("已补全组件"));
                        }
                    }
                }

                if has_migration {
                    banner_box(
                        ui,
                        theme::banner_info_bg(),
                        theme::banner_info_text(),
                        "已转换旧版配置，点击保存将备份原文件为 AppleChu.toml.v1.bak",
                    );
                }

                if has_segatools_migration {
                    banner_box(
                        ui,
                        theme::banner_info_bg(),
                        theme::banner_info_text(),
                        "已从 segatools.ini 载入配置，点击保存将生成 AppleChu.toml 并将旧文件移至 backup 目录",
                    );
                }

                if let Some(conflict) = option_conflict.as_deref() {
                    banner_box(ui, theme::banner_err_bg(), theme::banner_err_text(), conflict);
                }

                if !errors.is_empty() {
                    let text = if errors.len() == 1 {
                        errors[0].clone()
                    } else {
                        errors.join("\n")
                    };
                    banner_box(ui, theme::banner_err_bg(), theme::banner_err_text(), &text);
                }
            });

        match action_to_run {
            Some(BannerAction::UpdateNow(msg)) => self.replace_dlls(embedded, msg),
            Some(BannerAction::Confirm(kind)) => self.pending_replace = Some(kind),
            None => {}
        }
    }

    fn draw_bottom_bar(
        &mut self,
        ui: &mut egui::Ui,
        embedded: EmbeddedDlls,
        updater: &UpdateManager,
        repaint: &Arc<dyn Fn() + Send + Sync>,
        embedded_host: bool,
    ) {
        egui::Panel::bottom("bottom_bar")
            .frame(
                egui::Frame::new()
                    .fill(theme::bottom_bg())
                    .stroke(Stroke::new(1.0, theme::border()))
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
                                RichText::new(&dir_text)
                                    .size(12.5)
                                    .color(theme::text_muted()),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&dir_text);
                        if !embedded_host && ui.button("切换目录").clicked() {
                            if let Some(dir) =
                                platform::pick_folder("选择游戏 bin 目录", Some(&self.dir))
                            {
                                self.request_action(
                                    PendingAction::SwitchDir(dir),
                                    embedded,
                                    updater,
                                    repaint,
                                );
                            }
                        }

                        if let Some((msg, is_err)) = &self.status {
                            let color = if *is_err {
                                theme::banner_err_text()
                            } else {
                                theme::success_text()
                            };
                            ui.label(RichText::new(msg).small().color(color));
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let can_save = self.editor.can_save();
                            let needs_save = self.is_dirty();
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
                                self.request_action(
                                    PendingAction::Reload,
                                    embedded,
                                    updater,
                                    repaint,
                                );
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

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        embedded: EmbeddedDlls,
        updater: &UpdateManager,
        snapshot: &UpdateSnapshot,
        repaint: &Arc<dyn Fn() + Send + Sync>,
        embedded_host: bool,
    ) {
        let ctx = ui.ctx().clone();
        // 用户从外部整理重复目录后切回配置器窗口时重新检测
        let focused = ctx.input(|i| i.focused);
        if focused && !self.was_focused {
            self.editor.refresh_option_dir();
        }
        self.was_focused = focused;
        self.drop_rects.clear();

        self.draw_top_banners(ui, embedded, embedded_host);
        self.draw_bottom_bar(ui, embedded, updater, repaint, embedded_host);

        let options = EditorShowOptions {
            use_builtin_theme: false,
            show_banners: false,
            show_aime_card: true,
            show_file_browse: true,
            show_com_refresh: true,
            show_drop_hints: true,
        };

        let mut open_version_page = false;
        let mut ui_action: Option<UpdateUiAction> = None;
        let version_page_active = !embedded_host && self.show_version_page;

        let mut draw_version_page = |ui: &mut egui::Ui| {
            if let Some(action) = draw_version_overview_page(ui, snapshot) {
                ui_action = Some(action);
            }
        };

        let output = if embedded_host {
            self.editor.show_with_options(ui, &options)
        } else {
            self.editor.show_with_host(
                ui,
                &options,
                version_page_active,
                Some(|ui: &mut egui::Ui| {
                    if draw_sidebar_version_button(ui, snapshot, version_page_active) {
                        open_version_page = true;
                    }
                }),
                Some(&mut draw_version_page),
            )
        };

        if open_version_page {
            self.show_version_page = true;
        } else if output.page_selected {
            self.show_version_page = false;
        }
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

        if let Some(action) = ui_action {
            self.handle_update_ui_action(action, embedded, updater, repaint);
        }

        if !output.recording_key_before
            && !self.editor.is_recording_key()
            && self.pending_action.is_none()
            && self.pending_replace.is_none()
            && self.launch_notice.is_none()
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
        self.handle_dropped_files(&ctx, embedded, updater, repaint);

        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && self.is_dirty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_error = None;
            self.pending_action = Some(PendingAction::Close);
        }
        self.draw_confirm_dialog(&ctx, embedded, updater, repaint);
        self.draw_replace_confirm_dialog(&ctx, embedded);
        self.draw_launch_notice_dialog(&ctx);
    }

    fn handle_update_ui_action(
        &mut self,
        action: UpdateUiAction,
        embedded: EmbeddedDlls,
        updater: &UpdateManager,
        repaint: &Arc<dyn Fn() + Send + Sync>,
    ) {
        match action {
            UpdateUiAction::CheckManual => updater.start_check(true, repaint.clone()),
            UpdateUiAction::CancelDownload => updater.cancel_download(),
            UpdateUiAction::StartDownload(entry) => {
                self.request_action(
                    PendingAction::UpdateAndRestart(entry),
                    embedded,
                    updater,
                    repaint,
                );
            }
            UpdateUiAction::SwitchChannel(target) => {
                if let Some(entry) = updater.request_channel_switch(target, repaint.clone()) {
                    self.request_action(
                        PendingAction::UpdateAndRestart(entry),
                        embedded,
                        updater,
                        repaint,
                    );
                }
            }
        }
    }
}

enum BannerAction {
    UpdateNow(&'static str),
    Confirm(ReplaceConfirmKind),
}

enum AppMode {
    Installer(InstallerState),
    Editor(Box<EditorState>),
}

pub struct ConfigApp {
    embedded: EmbeddedDlls,
    mode: AppMode,
    updater: UpdateManager,
    auto_check_started: bool,
    embedded_host: bool,
    theme_dirty: Option<Arc<AtomicBool>>,
}

// 后台监听主题文件变更 避免空闲轮询重绘
pub fn spawn_theme_file_watcher(ctx: egui::Context) -> Option<Arc<AtomicBool>> {
    let raw = std::env::var("APPLECHU_THEME_FILE").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    let dirty = Arc::new(AtomicBool::new(false));
    let dirty_bg = dirty.clone();
    let _ = std::thread::Builder::new()
        .name("applechu-theme-watch".to_owned())
        .spawn(move || {
            let mut last_modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            loop {
                std::thread::sleep(Duration::from_millis(300));
                let Ok(modified) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
                    continue;
                };
                if last_modified == Some(modified) {
                    continue;
                }
                if let Ok(text) = std::fs::read_to_string(&path) {
                    if let Some(next) = theme::Palette::from_spec(&text) {
                        last_modified = Some(modified);
                        if next != theme::palette() {
                            theme::set_palette(next);
                            dirty_bg.store(true, Ordering::Release);
                            ctx.request_repaint();
                        }
                    }
                }
            }
        });
    Some(dirty)
}

impl ConfigApp {
    pub fn new(
        launch: LaunchTarget,
        theme_dirty: Option<Arc<AtomicBool>>,
        embedded_host: bool,
    ) -> Self {
        let embedded = installer::embedded_dlls();
        Self::new_with_embedded_and_theme(launch, embedded, theme_dirty, embedded_host)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new_with_embedded(launch: LaunchTarget, embedded: EmbeddedDlls) -> Self {
        Self::new_with_embedded_and_theme(launch, embedded, None, false)
    }

    fn new_with_embedded_and_theme(
        launch: LaunchTarget,
        embedded: EmbeddedDlls,
        theme_dirty: Option<Arc<AtomicBool>>,
        embedded_host: bool,
    ) -> Self {
        let updater = UpdateManager::new();
        if launch.post_update_dlls {
            let dir = launch.cli_dir.unwrap_or(launch.exe_dir);
            let mut editor = EditorState::new(dir, embedded);
            editor.apply_post_update_dlls(embedded);
            return Self {
                embedded,
                mode: AppMode::Editor(Box::new(editor)),
                updater,
                auto_check_started: embedded_host,
                embedded_host,
                theme_dirty,
            };
        }

        if let Some(cli_dir) = launch.cli_dir {
            let mut editor = EditorState::new(cli_dir, embedded);
            if launch.post_update_done {
                editor.set_status(format!("已更新至 {VERSION}"), false);
            }
            return Self {
                embedded,
                mode: AppMode::Editor(Box::new(editor)),
                updater,
                auto_check_started: embedded_host,
                embedded_host,
                theme_dirty,
            };
        }

        let has_game = installer::has_chusan_app(&launch.exe_dir);
        let report =
            verify_dll_consistency_with_embedded(&launch.exe_dir, embedded.winhttp, embedded.winmm);
        if !has_game || report.both_missing() {
            let can_open_local_config = !has_game && installer::has_applechu_toml(&launch.exe_dir);
            let just_updated = launch
                .post_update_done
                .then(|| format!("已更新至 {VERSION}"));
            Self {
                embedded,
                mode: AppMode::Installer(InstallerState::new(
                    launch.exe_path,
                    launch.exe_dir,
                    can_open_local_config,
                    launch.initial_install_dir,
                    just_updated,
                )),
                updater,
                auto_check_started: embedded_host,
                embedded_host,
                theme_dirty,
            }
        } else {
            let mut editor = EditorState::new(launch.exe_dir, embedded);
            if launch.post_update_done {
                editor.set_status(format!("已更新至 {VERSION}"), false);
            }
            Self {
                embedded,
                mode: AppMode::Editor(Box::new(editor)),
                updater,
                auto_check_started: embedded_host,
                embedded_host,
                theme_dirty,
            }
        }
    }

    #[cfg(test)]
    fn new_editor(dir: PathBuf) -> Self {
        let embedded = EmbeddedDlls {
            winhttp: None,
            winmm: None,
        };
        Self {
            embedded,
            mode: AppMode::Editor(Box::new(EditorState::new(dir, embedded))),
            updater: UpdateManager::new(),
            auto_check_started: true,
            embedded_host: false,
            theme_dirty: None,
        }
    }

    fn build_relaunch_args(&self, cleanup_exe: Option<&Path>) -> Vec<OsString> {
        match &self.mode {
            AppMode::Editor(editor) => {
                let mut args = Vec::new();
                if !editor.dll_report.both_missing() {
                    args.push(OsString::from("--post-update-dlls"));
                } else {
                    args.push(OsString::from("--post-update-done"));
                }
                if let Some(extra_exe) = cleanup_exe {
                    args.push(OsString::from("--cleanup-exe"));
                    args.push(extra_exe.as_os_str().to_owned());
                }
                args.push(editor.dir.as_os_str().to_owned());
                args
            }
            AppMode::Installer(state) => {
                let mut args = vec![OsString::from("--post-update-done")];
                if let Some(dir) = &state.selected_dir {
                    args.push(OsString::from("--select-dir"));
                    args.push(dir.as_os_str().to_owned());
                }
                args
            }
        }
    }

    fn draw_installer(
        &mut self,
        ui: &mut egui::Ui,
        snapshot: &UpdateSnapshot,
        repaint: &Arc<dyn Fn() + Send + Sync>,
    ) {
        let embedded = self.embedded;
        let AppMode::Installer(state) = &mut self.mode else {
            return;
        };

        let mut ui_action: Option<UpdateUiAction> = None;
        if !self.embedded_host {
            draw_installer_footer(
                ui,
                snapshot,
                state.just_updated_version.as_deref(),
                &mut ui_action,
            );
        }

        let mut finished: Option<InstallOutcome> = None;
        let mut open_local_dir: Option<PathBuf> = None;

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::page_bg())
                    .inner_margin(egui::Margin::symmetric(36, 32)),
            )
            .show(ui, |ui| {
                ui.add_space(16.0);
                ui.label(
                    RichText::new("安装 AppleChu")
                        .size(22.0)
                        .strong()
                        .color(theme::text_primary()),
                );
                ui.add_space(20.0);

                ui.label(
                    RichText::new("游戏目录")
                        .size(13.5)
                        .strong()
                        .color(theme::text_primary()),
                );
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    let mut display_path = state
                        .selected_dir
                        .as_deref()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let input_width = (ui.available_width() - 96.0).max(200.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut display_path)
                            .interactive(false)
                            .hint_text("尚未选择游戏目录")
                            .desired_width(input_width)
                            .min_size(Vec2::new(input_width, theme::CONTROL_HEIGHT)),
                    );
                    if ui.button("选择目录").clicked() {
                        let start = state.selected_dir.as_deref().unwrap_or(&state.exe_dir);
                        if let Some(dir) = platform::pick_folder("选择游戏目录", Some(start))
                        {
                            state.select_dir(dir);
                        }
                    }
                });

                let mut switch_to_bin = None;
                if let Some(insp) = &state.inspection {
                    ui.add_space(12.0);
                    if insp.has_existing_applechu {
                        let msg = if insp.has_existing_config {
                            "所选目录已有 AppleChu 文件，安装将覆盖组件（保留现有配置）"
                        } else {
                            "所选目录已有 AppleChu 文件，安装将覆盖现有组件"
                        };
                        banner_box(ui, theme::banner_warn_bg(), theme::banner_warn_text(), msg);
                        ui.add_space(6.0);
                    }
                    if insp.will_migrate_segatools {
                        banner_box(
                            ui,
                            theme::banner_info_bg(),
                            theme::banner_info_text(),
                            "检测到 segatools.ini，安装时将自动迁移配置并备份旧文件",
                        );
                        ui.add_space(6.0);
                    }
                    if !insp.has_chusan_app {
                        if let Some(bin_dir) = &insp.suggested_bin_dir {
                            if banner_action_box(
                                ui,
                                theme::banner_warn_bg(),
                                theme::banner_warn_text(),
                                "未在此目录找到 chusanApp.exe，检测到子目录 bin 中有游戏主程序",
                                Some(("切换到 bin 目录", false)),
                            ) {
                                switch_to_bin = Some(bin_dir.clone());
                            }
                        } else {
                            banner_box(
                                ui,
                                theme::banner_warn_bg(),
                                theme::banner_warn_text(),
                                "未在此目录找到 chusanApp.exe",
                            );
                        }
                    }
                }
                if let Some(bin_dir) = switch_to_bin {
                    state.select_dir(bin_dir);
                }

                if let Some(err) = &state.error {
                    ui.add_space(10.0);
                    banner_box(ui, theme::banner_err_bg(), theme::banner_err_text(), err);
                }

                if let Some(target_dir) = state.selected_dir.clone() {
                    ui.add_space(20.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let can_install = embedded.is_complete();
                            let clicked = if can_install {
                                primary_button(ui, "安装")
                            } else {
                                ui.add_enabled(false, egui::Button::new("安装")).clicked()
                            };
                            if clicked {
                                match installer::perform_install(
                                    state.exe_path.as_deref(),
                                    &target_dir,
                                    embedded,
                                ) {
                                    Ok(outcome) => finished = Some(outcome),
                                    Err(err) => state.error = Some(err),
                                }
                            }
                        });
                    });
                }

                if state.can_open_local_config {
                    ui.add_space(20.0);
                    ui.separator();
                    ui.add_space(10.0);
                    if banner_action_box(
                        ui,
                        theme::banner_info_bg(),
                        theme::banner_info_text(),
                        "检测到当前目录存在 AppleChu.toml",
                        Some(("编辑当前目录配置", false)),
                    ) {
                        open_local_dir = Some(state.exe_dir.clone());
                    }
                }
            });

        if let Some(action) = ui_action {
            match action {
                UpdateUiAction::CheckManual => {
                    state.just_updated_version = None;
                    self.updater.start_check(true, repaint.clone());
                }
                UpdateUiAction::StartDownload(entry) => {
                    self.updater.start_download(entry, None, repaint.clone());
                }
                UpdateUiAction::CancelDownload => self.updater.cancel_download(),
                UpdateUiAction::SwitchChannel(_) => {}
            }
        }

        if let Some(outcome) = finished {
            let mut editor_state = EditorState::new(outcome.target_dir.clone(), embedded);
            editor_state.launch_notice = Some(LaunchNotice::InstallComplete(outcome));
            self.mode = AppMode::Editor(Box::new(editor_state));
        } else if let Some(dir) = open_local_dir {
            self.mode = AppMode::Editor(Box::new(EditorState::new(dir, embedded)));
        }
    }
}

impl ConfigApp {
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if let Some(dirty) = &self.theme_dirty {
            if dirty.swap(false, Ordering::AcqRel) {
                theme::apply(&ctx);
            }
        }
        let repaint: Arc<dyn Fn() + Send + Sync> = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };

        if !self.auto_check_started {
            self.auto_check_started = true;
            self.updater.start_check(false, repaint.clone());
        }

        if let Some(entry) = self.updater.take_pending_switch_entry() {
            match &mut self.mode {
                AppMode::Editor(editor) => {
                    editor.request_action(
                        PendingAction::UpdateAndRestart(entry),
                        self.embedded,
                        &self.updater,
                        &repaint,
                    );
                }
                AppMode::Installer(_) => {
                    self.updater.start_download(entry, None, repaint.clone());
                }
            }
        }

        if let Some(payload) = self.updater.take_ready_to_restart() {
            let args = self.build_relaunch_args(payload.cleanup_exe.as_deref());
            match updater::relaunch(&payload.exe_path, &args) {
                Ok(()) => {
                    if let AppMode::Editor(editor) = &mut self.mode {
                        editor.allow_close = true;
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                Err(err) => match &mut self.mode {
                    AppMode::Editor(editor) => editor.set_status(err, true),
                    AppMode::Installer(state) => state.error = Some(err),
                },
            }
        }

        let snapshot = self.updater.snapshot();
        let embedded = self.embedded;
        let embedded_host = self.embedded_host;
        match &mut self.mode {
            AppMode::Installer(_) => self.draw_installer(ui, &snapshot, &repaint),
            AppMode::Editor(editor) => {
                editor.show(
                    ui,
                    embedded,
                    &self.updater,
                    &snapshot,
                    &repaint,
                    embedded_host,
                );
            }
        }
    }
}

fn short_version_display() -> String {
    match current_channel() {
        ReleaseChannel::Release => VERSION.to_owned(),
        ReleaseChannel::Ci => format!("{VERSION} · CI"),
        ReleaseChannel::Dev => format!("{VERSION} · 测试版"),
    }
}

fn format_percent(snapshot: &UpdateSnapshot) -> u32 {
    (snapshot.progress_fraction() * 100.0).round() as u32
}

fn draw_installer_footer(
    ui: &mut egui::Ui,
    snapshot: &UpdateSnapshot,
    just_updated: Option<&str>,
    action: &mut Option<UpdateUiAction>,
) {
    egui::Panel::bottom("installer_footer")
        .frame(
            egui::Frame::new()
                .fill(theme::bottom_bg())
                .stroke(Stroke::new(1.0, theme::border()))
                .inner_margin(egui::Margin::symmetric(16, 8)),
        )
        .show(ui, |ui| {
            ui.set_min_height(theme::CONTROL_HEIGHT);
            if snapshot.downloading {
                ui.horizontal(|ui| {
                    let pct = format_percent(snapshot);
                    ui.label(
                        RichText::new(format!("正在下载… {pct}%"))
                            .size(12.5)
                            .color(theme::text_primary()),
                    );
                    ui.add(
                        egui::ProgressBar::new(snapshot.progress_fraction())
                            .desired_width((ui.available_width() - 72.0).max(120.0)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("取消").clicked() {
                            *action = Some(UpdateUiAction::CancelDownload);
                        }
                    });
                });
                return;
            }

            if let Some(err) = &snapshot.download_error {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(err)
                                .size(12.5)
                                .color(theme::banner_err_text()),
                        )
                        .truncate(),
                    )
                    .on_hover_text(err);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(entry) = &snapshot.available {
                            if ui.button("重试").clicked() {
                                *action = Some(UpdateUiAction::StartDownload(entry.clone()));
                            }
                        } else if ui.button("重新检查").clicked() {
                            *action = Some(UpdateUiAction::CheckManual);
                        }
                    });
                });
                return;
            }

            if let Some(entry) = &snapshot.available {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("发现新版本 {}", entry.version))
                            .size(12.5)
                            .strong()
                            .color(theme::banner_info_text()),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_button(ui, "立即更新") {
                            *action = Some(UpdateUiAction::StartDownload(entry.clone()));
                        }
                        ui.label(
                            RichText::new(short_version_display())
                                .size(12.0)
                                .color(theme::text_muted()),
                        );
                    });
                });
                return;
            }

            ui.horizontal(|ui| {
                if let Some(done_msg) = just_updated {
                    ui.label(
                        RichText::new(done_msg)
                            .size(12.0)
                            .color(theme::success_text()),
                    );
                } else if snapshot.last_check_manual && snapshot.checking {
                    ui.label(
                        RichText::new("正在检查更新…")
                            .size(12.0)
                            .color(theme::text_muted()),
                    );
                } else if snapshot.last_check_manual {
                    if let Some(err) = &snapshot.check_error {
                        ui.add(
                            egui::Label::new(
                                RichText::new(err)
                                    .size(12.0)
                                    .color(theme::banner_err_text()),
                            )
                            .truncate(),
                        )
                        .on_hover_text(err);
                    } else if snapshot.check_done {
                        ui.label(
                            RichText::new("已是最新版本")
                                .size(12.0)
                                .color(theme::text_muted()),
                        );
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let version_label = short_version_display();
                    let resp = ui.add(
                        egui::Label::new(
                            RichText::new(&version_label)
                                .size(12.0)
                                .color(theme::text_muted()),
                        )
                        .sense(egui::Sense::click()),
                    );
                    let resp = resp.on_hover_text(format!(
                        "{VERSION}（{}），点击检查更新",
                        current_channel().label()
                    ));
                    if resp.clicked() && !snapshot.checking {
                        *action = Some(UpdateUiAction::CheckManual);
                    }
                });
            });
        });
}

/// 将完整版本串拆为侧边栏两行显示：第一行基础版本（含提交计数），第二行 git 哈希与分支/后缀。
fn split_sidebar_version(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    if let Some((base, rest)) = trimmed.split_once('-') {
        if let Some((count, tail)) = rest.split_once('-') {
            if !count.is_empty()
                && count.bytes().all(|b| b.is_ascii_digit())
                && tail.starts_with('g')
            {
                return (format!("{base}-{count}"), Some(tail.to_owned()));
            }
        }
        return (base.to_owned(), Some(rest.to_owned()));
    }
    (trimmed.to_owned(), None)
}

fn draw_sidebar_version_button(
    ui: &mut egui::Ui,
    snapshot: &UpdateSnapshot,
    selected: bool,
) -> bool {
    if snapshot.downloading {
        let pct = format_percent(snapshot);
        let (fill, fg) = if selected {
            (theme::nav_active(), theme::text_primary())
        } else {
            (theme::primary_btn_bg(), theme::primary_btn_fg())
        };
        let resp = egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0, theme::accent()))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(
                    RichText::new(format!("更新中 {pct}%"))
                        .size(12.5)
                        .strong()
                        .color(fg),
                );
            })
            .response
            .interact(egui::Sense::click());
        return resp.clicked();
    }

    if let Some(entry) = &snapshot.available {
        let fill = if selected {
            theme::primary_btn_hover()
        } else {
            theme::primary_btn_bg()
        };
        let fg = theme::primary_btn_fg();
        let resp = egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0, theme::accent()))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new("有新版本").size(12.5).strong().color(fg));
                ui.add(
                    egui::Label::new(RichText::new(&entry.version).size(11.0).color(fg)).truncate(),
                );
            })
            .response
            .interact(egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        return resp
            .on_hover_text(format!("{}（点击查看更新）", entry.version))
            .clicked();
    }

    let channel = current_channel();
    let (primary_line, secondary_line) = split_sidebar_version(VERSION);
    let fill = if selected {
        theme::nav_active()
    } else {
        Color32::TRANSPARENT
    };
    let resp = egui::Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(
                egui::Label::new(RichText::new(&primary_line).size(12.0).color(if selected {
                    theme::text_primary()
                } else {
                    theme::text_muted()
                }))
                .truncate(),
            );
            if let Some(ref second) = secondary_line {
                ui.add(
                    egui::Label::new(RichText::new(second).size(10.5).color(theme::text_muted()))
                        .truncate(),
                );
            }
        })
        .response
        .interact(egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() && !selected {
        ui.painter().rect_stroke(
            resp.rect,
            CornerRadius::same(8),
            Stroke::new(1.0, theme::border()),
            StrokeKind::Inside,
        );
    }
    resp.on_hover_text(format!("{VERSION}（{}）", channel.label()))
        .clicked()
}

fn draw_version_overview_page(
    ui: &mut egui::Ui,
    snapshot: &UpdateSnapshot,
) -> Option<UpdateUiAction> {
    let mut action = None;
    let channel = current_channel();

    ui.label(
        RichText::new("版本与更新")
            .size(19.0)
            .strong()
            .color(theme::text_primary()),
    );
    ui.add_space(10.0);

    egui::ScrollArea::vertical()
        .id_salt("version_page_scroll")
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;

            section_card(ui, Some("当前版本"), |ui| {
                egui::Grid::new("version_info_grid")
                    .num_columns(2)
                    .spacing([18.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("版本号").color(theme::text_muted()));
                        ui.label(RichText::new(VERSION).strong());
                        ui.end_row();

                        ui.label(RichText::new("发布渠道").color(theme::text_muted()));
                        ui.label(channel.label());
                        ui.end_row();
                    });

                ui.add_space(10.0);

                if snapshot.downloading {
                    let pct = format_percent(snapshot);
                    let target = snapshot.download_version.as_deref().unwrap_or("");
                    ui.label(
                        RichText::new(format!("正在下载… {pct}%"))
                            .size(13.0)
                            .color(theme::text_primary()),
                    );
                    if !target.is_empty() {
                        ui.label(RichText::new(target).size(12.0).color(theme::text_muted()));
                    }
                    ui.add_space(4.0);
                    ui.add(
                        egui::ProgressBar::new(snapshot.progress_fraction())
                            .desired_width(ui.available_width().min(360.0)),
                    );
                    ui.add_space(8.0);
                    if ui.button("取消").clicked() {
                        action = Some(UpdateUiAction::CancelDownload);
                    }
                } else {
                    if let Some(err) = &snapshot.download_error {
                        banner_box(ui, theme::banner_err_bg(), theme::banner_err_text(), err);
                        ui.add_space(6.0);
                    } else if snapshot.checking {
                        ui.label(
                            RichText::new("正在检查更新…")
                                .size(13.0)
                                .color(theme::text_muted()),
                        );
                        ui.add_space(6.0);
                    } else if let Some(entry) = &snapshot.available {
                        ui.label(
                            RichText::new(format!("发现新版本 {}", entry.version))
                                .size(13.0)
                                .strong()
                                .color(theme::banner_info_text()),
                        );
                        ui.add_space(6.0);
                    } else if let Some(err) = &snapshot.check_error {
                        banner_box(ui, theme::banner_err_bg(), theme::banner_err_text(), err);
                        ui.add_space(6.0);
                    } else if snapshot.check_done && channel != ReleaseChannel::Dev {
                        ui.label(
                            RichText::new("已是最新版本")
                                .size(13.0)
                                .color(theme::text_muted()),
                        );
                        ui.add_space(6.0);
                    }

                    ui.horizontal(|ui| {
                        if let Some(entry) = &snapshot.available {
                            if primary_button(ui, "立即更新") {
                                action = Some(UpdateUiAction::StartDownload(entry.clone()));
                            }
                            if ui.button("重新检查").clicked() {
                                action = Some(UpdateUiAction::CheckManual);
                            }
                        } else if ui
                            .add_enabled(!snapshot.checking, egui::Button::new("检查更新"))
                            .clicked()
                        {
                            action = Some(UpdateUiAction::CheckManual);
                        }
                    });
                }
            });

            section_card(ui, Some("切换渠道"), |ui| {
                let busy = snapshot.downloading || snapshot.checking;
                let targets: &[(&str, &str, ReleaseChannel)] = match channel {
                    ReleaseChannel::Release => {
                        &[("切换到 CI 版", "获取最新提交构建", ReleaseChannel::Ci)]
                    }
                    ReleaseChannel::Ci => {
                        &[("切换到正式版", "回到最新稳定版本", ReleaseChannel::Release)]
                    }
                    ReleaseChannel::Dev => &[
                        ("切换到正式版", "回到最新稳定版本", ReleaseChannel::Release),
                        ("切换到 CI 版", "获取最新提交构建", ReleaseChannel::Ci),
                    ],
                };
                for (index, (btn_label, desc, target)) in targets.iter().enumerate() {
                    if index > 0 {
                        ui.add_space(8.0);
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!busy, egui::Button::new(*btn_label))
                            .clicked()
                        {
                            action = Some(UpdateUiAction::SwitchChannel(*target));
                        }
                        ui.label(RichText::new(*desc).size(12.5).color(theme::text_muted()));
                    });
                }
            });
        });

    action
}

fn draw_modal_backdrop(ctx: &egui::Context, id: &'static str) {
    // 半透明遮罩拦截背景点击，避免用户在弹窗未处理时继续改动界面
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(70));
        });
}

fn primary_button(ui: &mut egui::Ui, text: &str) -> bool {
    ui.scope(|ui| {
        let visuals = &mut ui.style_mut().visuals;
        visuals.widgets.inactive.weak_bg_fill = theme::primary_btn_bg();
        visuals.widgets.inactive.bg_fill = theme::primary_btn_bg();
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, theme::accent());
        visuals.widgets.hovered.weak_bg_fill = theme::primary_btn_hover();
        visuals.widgets.hovered.bg_fill = theme::primary_btn_hover();
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, theme::accent_deep());
        ui.add(
            egui::Button::new(RichText::new(text).strong().color(theme::primary_btn_fg()))
                .corner_radius(CornerRadius::same(8)),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    })
    .inner
}

fn banner_box(ui: &mut egui::Ui, bg: Color32, fg: Color32, text: &str) {
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, theme::banner_border(fg, bg)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(fg).size(12.5));
        });
}

fn banner_action_box(
    ui: &mut egui::Ui,
    bg: Color32,
    fg: Color32,
    text: &str,
    button: Option<(&str, bool)>,
) -> bool {
    let mut clicked = false;
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, theme::banner_border(fg, bg)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(text).color(fg).size(12.5));
                if let Some((label, is_primary)) = button {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        clicked = if is_primary {
                            primary_button(ui, label)
                        } else {
                            ui.button(label).clicked()
                        };
                    });
                }
            });
        });
    clicked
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

        let mut app = ConfigApp::new_editor(dir.clone());
        let AppMode::Editor(state) = &mut app.mode else {
            panic!("期望进入编辑模式");
        };
        state.editor.loaded_mut().config.server.keychip = "A69E-01A88888888".to_owned();
        state.editor.loaded_mut().config.cabinet.aime = AimeMode::File(None);
        state.editor.edit_aime_card(String::new());
        state.save().unwrap();
        assert!(!card_path.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn launch_mode_requires_game_exe_and_dll_for_direct_editor() {
        let embedded = EmbeddedDlls {
            winhttp: None,
            winmm: None,
        };

        // 1. 解压 zip 目录：已有双 DLL 和 AppleChu.example.toml，但没有 chusanApp.exe -> 安装器且无本地编辑入口
        let zip_dir = std::env::temp_dir().join(format!("applechu-gui-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&zip_dir);
        std::fs::create_dir_all(&zip_dir).unwrap();
        std::fs::write(zip_dir.join("winhttp.dll"), b"").unwrap();
        std::fs::write(zip_dir.join("winmm.dll"), b"").unwrap();
        std::fs::write(zip_dir.join("AppleChu.example.toml"), b"").unwrap();
        let app_zip = ConfigApp::new_with_embedded(
            LaunchTarget {
                cli_dir: None,
                exe_path: None,
                exe_dir: zip_dir.clone(),
                post_update_dlls: false,
                post_update_done: false,
                initial_install_dir: None,
            },
            embedded,
        );
        let AppMode::Installer(st_zip) = &app_zip.mode else {
            panic!("解压目录缺少 chusanApp.exe 应进入安装器");
        };
        assert!(!st_zip.can_open_local_config);
        assert!(st_zip.selected_dir.is_none());

        // 2. 无 chusanApp.exe 但有 AppleChu.toml -> 安装器且显示编辑当前目录入口
        std::fs::write(zip_dir.join("AppleChu.toml"), b"ConfigVersion = 2\n").unwrap();
        let app_toml = ConfigApp::new_with_embedded(
            LaunchTarget {
                cli_dir: None,
                exe_path: None,
                exe_dir: zip_dir.clone(),
                post_update_dlls: false,
                post_update_done: false,
                initial_install_dir: None,
            },
            embedded,
        );
        let AppMode::Installer(st_toml) = &app_toml.mode else {
            panic!("无 chusanApp.exe 时应先进入安装器");
        };
        assert!(st_toml.can_open_local_config);
        let _ = std::fs::remove_dir_all(&zip_dir);

        // 3. 有 chusanApp.exe 但双 DLL 均缺失 -> 安装器并默认选中当前目录
        let game_dir =
            std::env::temp_dir().join(format!("applechu-gui-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&game_dir);
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::write(game_dir.join("chusanApp.exe"), b"").unwrap();
        let app_no_dll = ConfigApp::new_with_embedded(
            LaunchTarget {
                cli_dir: None,
                exe_path: None,
                exe_dir: game_dir.clone(),
                post_update_dlls: false,
                post_update_done: false,
                initial_install_dir: None,
            },
            embedded,
        );
        let AppMode::Installer(st_no_dll) = &app_no_dll.mode else {
            panic!("双 DLL 均缺失应进入安装器");
        };
        assert!(!st_no_dll.can_open_local_config);
        assert_eq!(st_no_dll.selected_dir.as_deref(), Some(game_dir.as_path()));

        // 4. 有 chusanApp.exe 且至少存在一个 DLL -> 直接进入编辑模式
        std::fs::write(game_dir.join("winhttp.dll"), b"").unwrap();
        let app_editor = ConfigApp::new_with_embedded(
            LaunchTarget {
                cli_dir: None,
                exe_path: None,
                exe_dir: game_dir.clone(),
                post_update_dlls: false,
                post_update_done: false,
                initial_install_dir: None,
            },
            embedded,
        );
        assert!(matches!(app_editor.mode, AppMode::Editor(_)));

        let _ = std::fs::remove_dir_all(&game_dir);
    }

    #[test]
    fn editor_auto_loads_segatools_and_backs_up_on_save() {
        let root = std::env::temp_dir().join(format!(
            "applechu-gui-segatools-editor-{}",
            std::process::id()
        ));
        let bin = root.join("bin");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&bin).unwrap();

        // 已存在 chusanApp.exe 与 DLL，确保进入编辑模式而非安装器
        std::fs::write(bin.join("chusanApp.exe"), b"").unwrap();
        std::fs::write(bin.join("winhttp.dll"), b"").unwrap();
        std::fs::write(bin.join("winmm.dll"), b"").unwrap();
        std::fs::write(
            bin.join("segatools.ini"),
            "[dns]\ndefault=play.example.com\n[keychip]\nid=A69E-01A88888888\n",
        )
        .unwrap();
        std::fs::write(bin.join("chusanamhook.dll"), b"").unwrap();
        std::fs::write(bin.join("chusanhook_x64.dll"), b"").unwrap();
        std::fs::write(root.join("启动.bat"), b"@echo outer").unwrap();

        let mut app = ConfigApp::new_with_embedded(
            LaunchTarget {
                cli_dir: None,
                exe_path: None,
                exe_dir: bin.clone(),
                post_update_dlls: false,
                post_update_done: false,
                initial_install_dir: None,
            },
            EmbeddedDlls {
                winhttp: None,
                winmm: None,
            },
        );
        let AppMode::Editor(state) = &mut app.mode else {
            panic!("期望进入编辑模式");
        };
        assert!(state.migrated_from_segatools);
        assert!(state.is_dirty());
        assert_eq!(state.editor.config().server.default, "play.example.com");
        // 保存前不应改动磁盘旧文件，也不弹出完成提示
        assert!(state.launch_notice.is_none());
        assert!(bin.join("segatools.ini").exists());
        assert!(!bin.join("AppleChu.toml").exists());
        assert!(!bin.join("backup").exists());

        state.save().unwrap();
        assert!(!state.migrated_from_segatools);
        assert!(!state.is_dirty());
        assert_eq!(
            state.launch_notice,
            Some(LaunchNotice::SegatoolsMigrated {
                backup_dir_name: "backup".to_owned(),
            })
        );
        let saved = std::fs::read_to_string(bin.join("AppleChu.toml")).unwrap();
        assert!(saved.contains("Default = \"play.example.com\""));
        assert!(!bin.join("segatools.ini").exists());
        assert!(!bin.join("chusanamhook.dll").exists());
        assert!(!bin.join("chusanhook_x64.dll").exists());
        assert!(!root.join("启动.bat").exists());
        assert!(bin.join("backup").join("segatools.ini").exists());
        assert!(bin.join("backup").join("chusanamhook.dll").exists());
        assert!(bin.join("backup").join("chusanhook_x64.dll").exists());
        assert!(bin.join("backup").join("启动.bat").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn editor_syncs_keys_to_compat_segatools_ini_on_save() {
        let root = std::env::temp_dir().join(format!(
            "applechu-gui-compat-segatools-sync-{}",
            std::process::id()
        ));
        let bin = root.join("bin");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&bin).unwrap();

        std::fs::write(bin.join("chusanApp.exe"), b"").unwrap();
        std::fs::write(bin.join("winhttp.dll"), b"").unwrap();
        std::fs::write(bin.join("winmm.dll"), b"").unwrap();
        std::fs::write(bin.join("custom_io.dll"), b"").unwrap();
        std::fs::write(
            bin.join("segatools.ini"),
            "\
[dns]
default=play.example.com
[keychip]
id=A69E-01A88888888
[chuniio]
path=custom_io.dll
[io3]
test=0x70
service=0x71
ir=0xAA
[nico]
port=COM5
",
        )
        .unwrap();

        let mut app = ConfigApp::new_with_embedded(
            LaunchTarget {
                cli_dir: None,
                exe_path: None,
                exe_dir: bin.clone(),
                post_update_dlls: false,
                post_update_done: false,
                initial_install_dir: None,
            },
            EmbeddedDlls {
                winhttp: None,
                winmm: None,
            },
        );
        let AppMode::Editor(state) = &mut app.mode else {
            panic!("期望进入编辑模式");
        };
        assert!(state.migrated_from_segatools);
        state.save().unwrap();

        let first = std::fs::read_to_string(bin.join("segatools.ini")).unwrap();
        assert!(!first.contains("[dns]"));
        assert!(!first.contains("[keychip]"));
        assert!(first.contains("test=0x70"));
        assert!(first.contains("service=0x71"));
        assert!(first.contains("[nico]\nport=COM5\n"));

        // 修改 TestKey / ServiceKey 后再次保存，segatools.ini 应同步更新并保留 [nico]
        state.editor.loaded_mut().config.cabinet.test_key = applechu_config::VirtualKey::new(0x74);
        state.editor.loaded_mut().config.cabinet.service_key =
            applechu_config::VirtualKey::new(0x75);
        state.editor.mark_changed();
        state.save().unwrap();

        let updated = std::fs::read_to_string(bin.join("segatools.ini")).unwrap();
        assert!(updated.contains("test=0x74"));
        assert!(updated.contains("service=0x75"));
        assert!(updated.contains("ir=0xAA"));
        assert!(updated.contains("[nico]\nport=COM5\n"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn post_update_dlls_updates_existing_and_skips_empty_dir() {
        const FAKE_HTTP: &[u8] = b"NEW-HTTP-APPLECHU_BUILD_ID=2.2.0+1700000001+bbbb\0";
        const FAKE_MM: &[u8] = b"NEW-MM-APPLECHU_BUILD_ID=2.2.0+1700000001+bbbb\0";
        let embedded = EmbeddedDlls {
            winhttp: Some(FAKE_HTTP),
            winmm: Some(FAKE_MM),
        };

        // 1. 已有旧 DLL -> 重启后自动覆盖为内置版本
        let game_dir =
            std::env::temp_dir().join(format!("applechu-gui-post-upd-dll-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&game_dir);
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::write(game_dir.join("chusanApp.exe"), b"").unwrap();
        std::fs::write(game_dir.join("winhttp.dll"), b"OLD-HTTP").unwrap();
        std::fs::write(game_dir.join("winmm.dll"), b"OLD-MM").unwrap();

        let app = ConfigApp::new_with_embedded(
            LaunchTarget {
                cli_dir: Some(game_dir.clone()),
                exe_path: None,
                exe_dir: game_dir.clone(),
                post_update_dlls: true,
                post_update_done: false,
                initial_install_dir: None,
            },
            embedded,
        );
        let AppMode::Editor(state) = &app.mode else {
            panic!("post_update_dlls 应进入编辑模式");
        };
        assert!(state.dll_report.is_ok());
        assert_eq!(
            std::fs::read(game_dir.join("winhttp.dll")).unwrap(),
            FAKE_HTTP
        );
        assert_eq!(std::fs::read(game_dir.join("winmm.dll")).unwrap(), FAKE_MM);
        assert_eq!(
            state.status.as_ref().map(|(m, e)| (m.as_str(), *e)),
            Some((format!("已更新至 {VERSION}").as_str(), false))
        );
        assert_eq!(
            app.build_relaunch_args(None),
            vec![
                OsString::from("--post-update-dlls"),
                game_dir.as_os_str().to_owned()
            ]
        );
        let cleanup_exe = Path::new("/downloads/AppleChuConfig.exe");
        assert_eq!(
            app.build_relaunch_args(Some(cleanup_exe)),
            vec![
                OsString::from("--post-update-dlls"),
                OsString::from("--cleanup-exe"),
                cleanup_exe.as_os_str().to_owned(),
                game_dir.as_os_str().to_owned(),
            ]
        );
        let _ = std::fs::remove_dir_all(&game_dir);

        // 2. 无 DLL 目录 -> 不误释放组件
        let empty_dir = std::env::temp_dir().join(format!(
            "applechu-gui-post-upd-empty-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&empty_dir);
        std::fs::create_dir_all(&empty_dir).unwrap();
        let app_empty = ConfigApp::new_with_embedded(
            LaunchTarget {
                cli_dir: Some(empty_dir.clone()),
                exe_path: None,
                exe_dir: empty_dir.clone(),
                post_update_dlls: true,
                post_update_done: false,
                initial_install_dir: None,
            },
            embedded,
        );
        let AppMode::Editor(empty_state) = &app_empty.mode else {
            panic!("期望进入编辑模式");
        };
        assert!(!empty_dir.join("winhttp.dll").exists());
        assert!(!empty_dir.join("winmm.dll").exists());
        assert_eq!(
            empty_state.status.as_ref().map(|(m, e)| (m.as_str(), *e)),
            Some((format!("已更新至 {VERSION}").as_str(), false))
        );
        assert_eq!(
            app_empty.build_relaunch_args(None),
            vec![
                OsString::from("--post-update-done"),
                empty_dir.as_os_str().to_owned()
            ]
        );
        let _ = std::fs::remove_dir_all(&empty_dir);
    }

    #[test]
    fn installer_restores_selected_dir_and_dirty_editor_confirms_update() {
        let dir =
            std::env::temp_dir().join(format!("applechu-gui-inst-restore-{}", std::process::id()));
        let target = dir.join("game");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("chusanApp.exe"), b"").unwrap();

        let app = ConfigApp::new_with_embedded(
            LaunchTarget {
                cli_dir: None,
                exe_path: None,
                exe_dir: dir.clone(),
                post_update_dlls: false,
                post_update_done: true,
                initial_install_dir: Some(target.clone()),
            },
            EmbeddedDlls {
                winhttp: None,
                winmm: None,
            },
        );
        let AppMode::Installer(inst) = &app.mode else {
            panic!("期望保持在安装模式");
        };
        assert_eq!(inst.selected_dir.as_deref(), Some(target.as_path()));
        assert_eq!(
            inst.just_updated_version.as_deref(),
            Some(format!("已更新至 {VERSION}").as_str())
        );
        assert_eq!(
            app.build_relaunch_args(None),
            vec![
                OsString::from("--post-update-done"),
                OsString::from("--select-dir"),
                target.as_os_str().to_owned(),
            ]
        );

        // 编辑模式有未保存修改时，请求更新应进入 PendingAction::UpdateAndRestart
        let mut ed_app = ConfigApp::new_editor(target.clone());
        let updater = UpdateManager::new();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let AppMode::Editor(editor) = &mut ed_app.mode else {
            panic!("期望编辑模式");
        };
        editor.editor.mark_changed();
        let entry = FeedEntry {
            version: "v9.9.9".to_owned(),
            sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
            size: 10,
            url: "https://example.com/app.exe".to_owned(),
            published_at: 1,
        };
        editor.handle_update_ui_action(
            UpdateUiAction::StartDownload(entry),
            ed_app.embedded,
            &updater,
            &repaint,
        );
        assert!(matches!(
            editor.pending_action,
            Some(PendingAction::UpdateAndRestart(_))
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_sidebar_version_separates_hash_and_branch() {
        assert_eq!(
            split_sidebar_version("v2.2.0-63-g56e2003-feat-auto-update-dirty"),
            (
                "v2.2.0-63".to_owned(),
                Some("g56e2003-feat-auto-update-dirty".to_owned())
            )
        );
        assert_eq!(
            split_sidebar_version("v2.2.0-63-g56e2003"),
            ("v2.2.0-63".to_owned(), Some("g56e2003".to_owned()))
        );
        assert_eq!(
            split_sidebar_version("v2.2.0-dirty"),
            ("v2.2.0".to_owned(), Some("dirty".to_owned()))
        );
        assert_eq!(split_sidebar_version("v2.2.0"), ("v2.2.0".to_owned(), None));
    }

    #[test]
    fn sidebar_version_button_stays_within_sidebar_width() {
        let cases = [
            UpdateSnapshot::default(),
            UpdateSnapshot {
                downloading: true,
                downloaded: 50,
                total: 100,
                ..UpdateSnapshot::default()
            },
            UpdateSnapshot {
                available: Some(FeedEntry {
                    version: "v2.2.0-62-gfe53eb4-long-branch".to_owned(),
                    sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                        .to_owned(),
                    size: 100,
                    url: "https://example.com/app.exe".to_owned(),
                    published_at: 1,
                }),
                ..UpdateSnapshot::default()
            },
        ];

        let ctx = egui::Context::default();
        for (idx, snapshot) in cases.iter().enumerate() {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(760.0, 560.0),
                )),
                ..Default::default()
            };
            let mut bounds = None;
            let mut output = ctx.run_ui(input, |ui| {
                egui::Panel::left(egui::Id::new("test_sidebar").with(idx))
                    .exact_size(152.0)
                    .resizable(false)
                    .frame(
                        egui::Frame::new()
                            .fill(theme::sidebar_bg())
                            .stroke(Stroke::new(1.0, theme::border()))
                            .inner_margin(egui::Margin::symmetric(8, 10)),
                    )
                    .show(ui, |ui| {
                        egui::Panel::bottom(egui::Id::new("test_sidebar_footer").with(idx))
                            .frame(egui::Frame::NONE)
                            .show_separator_line(false)
                            .show(ui, |ui| {
                                let max_right = ui.max_rect().right();
                                draw_sidebar_version_button(ui, snapshot, false);
                                bounds = Some((ui.min_rect().right(), max_right));
                            });
                    });
            });
            // 无头测试不消费纹理更新，丢弃前显式清空以避免 epaint Drop 断言
            output.textures_delta.clear();
            let (min_right, max_right) = bounds.expect("应已渲染侧边栏版本按钮");
            assert!(
                min_right <= max_right + 0.01,
                "case {idx}: 按钮右边界超出侧边栏可用宽度 ({min_right} > {max_right})"
            );
        }
    }
}
