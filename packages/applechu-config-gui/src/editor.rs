//! 可嵌入的纯 `egui` AppleChu v2 配置编辑器组件。

use applechu_config::{
    inspect_configured_io_dlls, resolve_option_dir, AimeMode, CabinetMode, Config,
    ConfigDiagnostic, ConfigError, ControllerMode, DiagnosticLevel, IoDllIssue, IoDllSlot,
    LoadedConfig, OptionDirResolution, VirtualKey, DEFAULT_AMFS_DIR, DEFAULT_APPDATA_DIR,
    DEFAULT_OPTION_DIR,
};
use egui::{Align2, Color32, CornerRadius, Id, Rect, RichText, Stroke, Vec2};

use crate::keys::{resolve_recorded_key, resolve_recorded_text};
use crate::model::{
    has_non_ascii_path, is_valid_aime_card, random_aime_card, DropTarget, EnvironmentOptions,
    KeySlot, Page,
};
use crate::theme;

const BANNER_WARN_BG: Color32 = Color32::from_rgb(0xFF, 0xF1, 0xC9);
const BANNER_WARN_TEXT: Color32 = Color32::from_rgb(0x7A, 0x52, 0x00);
const BANNER_ERR_BG: Color32 = Color32::from_rgb(0xFD, 0xE4, 0xE4);
const BANNER_ERR_TEXT: Color32 = Color32::from_rgb(0x9E, 0x1C, 0x1C);
const BANNER_INFO_BG: Color32 = Color32::from_rgb(0xE3, 0xF0, 0xFD);
const BANNER_INFO_TEXT: Color32 = Color32::from_rgb(0x16, 0x4E, 0x87);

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

/// 编辑器请求的外部文件选择类型（仅在 `show_file_browse` 开启时发出）。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FilePickKind {
    AimeFileOrDll,
    AimeDll,
    ControllerDll,
    ChuniIo32,
    ChuniIo64,
}

/// 编辑器向外发射的一次性交互动作。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditorAction {
    PickFile(FilePickKind),
    RefreshComPorts,
    SetDisableFullscreenOptimizations(bool),
}

/// 控制 `ConfigEditor::show_with_options` 的显示选项。
#[derive(Clone, Debug)]
pub struct EditorShowOptions {
    /// 是否在组件作用域内局部应用内置暖黄主题（不会污染宿主全局样式）。
    pub use_builtin_theme: bool,
    /// 是否在编辑器顶部渲染 v1 迁移提示与配置错误提示条。
    pub show_banners: bool,
    /// 是否在读卡器文件模式下显示本地 `aime.txt` 卡号输入框。
    pub show_aime_card: bool,
    /// 是否显示外部文件“浏览”按钮（点击后通过 `EditorAction::PickFile` 通知宿主）。
    pub show_file_browse: bool,
    /// 是否显示串口列表“刷新”按钮（点击后通过 `EditorAction::RefreshComPorts` 通知宿主）。
    pub show_com_refresh: bool,
    /// 是否显示“可拖入文件到此区域快速切换”的提示文案。
    pub show_drop_hints: bool,
    /// 是否在显示页显示“禁用全屏优化”注册表开关（仅 Windows 且存在游戏主程序时由宿主启用）。
    pub show_fullscreen_optimizations: bool,
}

impl Default for EditorShowOptions {
    fn default() -> Self {
        Self {
            use_builtin_theme: true,
            show_banners: true,
            show_aime_card: false,
            show_file_browse: false,
            show_com_refresh: false,
            show_drop_hints: false,
            show_fullscreen_optimizations: false,
        }
    }
}

/// `ConfigEditor::show` 单帧渲染返回值。
#[derive(Clone, Debug, Default)]
pub struct EditorOutput {
    /// 本帧是否修改了配置内容或虚拟卡号。
    pub changed: bool,
    /// 本帧开始处理按键录制前是否处于录制状态（供宿主防止录制 `Ctrl+S` 时误保存）。
    pub recording_key_before: bool,
    /// 用户点击“浏览”或“刷新”按钮时触发的一次性动作。
    pub action: Option<EditorAction>,
    /// 各文件拖放热区的屏幕矩形（供支持拖放的宿主绘制高亮框与判定落点）。
    pub drop_rects: Vec<(DropTarget, Rect)>,
    /// 本帧发生的非致命输入提示文本（例如无效键名）。
    pub status_hint: Option<String>,
    /// 用户本帧点击了左侧栏中的配置页（供宿主退出自定义页）。
    pub page_selected: bool,
}

/// 可嵌入任意 `egui::Ui`（如内置小窗口、标签页或独立窗口）的配置编辑器。
pub struct ConfigEditor {
    loaded: LoadedConfig,
    env: EnvironmentOptions,
    aime_card: String,
    aime_card_dirty: bool,
    page: Page,
    dirty: bool,
    recording_key: Option<KeySlot>,
    com_redirect_input: String,
    aime_custom_path: String,
    controller_dll_input: String,
    chuniio32_input: String,
    chuniio64_input: String,
    aimedb_input: String,
    free_play_text_input: String,
    custom_version_input: String,
    amfs_input: String,
    appdata_input: String,
    option_input: String,
    check_option_dir: bool,
    has_non_ascii_base_dir: bool,
    option_dir_resolution: Option<OptionDirResolution>,
    io_dll_issues: Vec<IoDllIssue>,
    disable_fullscreen_optimizations: bool,
    key_inputs: [String; 7],
}

impl ConfigEditor {
    /// 从 TOML 字符串解析并构造可嵌入编辑器（无本地环境依赖）。
    pub fn from_toml(source: &str) -> Result<Self, ConfigError> {
        let loaded = LoadedConfig::parse(".", source)?;
        Ok(Self::from_loaded_inner(
            loaded,
            EnvironmentOptions::default(),
            false,
        ))
    }

    /// 构造包含首次默认预设（如常用服务器地址）的编辑器。
    pub fn new_initial() -> Self {
        Self::from_loaded_inner(
            LoadedConfig::initial("."),
            EnvironmentOptions::default(),
            false,
        )
    }

    /// 从已加载的 `LoadedConfig` 与环境选项构造编辑器。
    pub fn from_loaded(loaded: LoadedConfig, env: EnvironmentOptions) -> Self {
        Self::from_loaded_inner(loaded, env, true)
    }

    fn from_loaded_inner(
        loaded: LoadedConfig,
        env: EnvironmentOptions,
        check_option_dir: bool,
    ) -> Self {
        let com_redirect_input = match loaded.cabinet.aime {
            AimeMode::ComRedirect(port) => port.to_string(),
            _ => env
                .com_ports
                .first()
                .map(|p| p.port)
                .unwrap_or(4)
                .to_string(),
        };
        let aime_custom_path = match &loaded.cabinet.aime {
            AimeMode::File(Some(path)) | AimeMode::Dll(path) => path.clone(),
            _ => String::new(),
        };
        let controller_dll_input = match &loaded.cabinet.controller {
            ControllerMode::Dll(path) => path.clone(),
            _ => String::new(),
        };
        let chuniio32_input = loaded.cabinet.chuniio32.clone().unwrap_or_default();
        let chuniio64_input = loaded.cabinet.chuniio64.clone().unwrap_or_default();
        let aimedb_input = loaded.server.aimedb.clone().unwrap_or_default();
        let free_play_text_input = loaded.gameplay.free_play_text.clone().unwrap_or_default();
        let custom_version_input = loaded.gameplay.custom_version.clone().unwrap_or_default();
        let amfs_input = loaded.advanced.amfs.clone().unwrap_or_default();
        let appdata_input = loaded.advanced.appdata.clone().unwrap_or_default();
        let option_input = loaded.advanced.option.clone().unwrap_or_default();
        let has_non_ascii_base_dir = check_option_dir && has_non_ascii_path(&loaded.base_dir);
        let option_dir_resolution = check_option_dir.then(|| {
            resolve_option_dir(&loaded.base_dir, loaded.config.advanced.option.as_deref())
        });
        let io_dll_issues = if check_option_dir {
            inspect_configured_io_dlls(&loaded.base_dir, &loaded.config)
        } else {
            Vec::new()
        };
        let key_inputs = [
            loaded.cabinet.test_key.display_name(),
            loaded.cabinet.service_key.display_name(),
            loaded.cabinet.coin_key.display_name(),
            loaded
                .gameplay
                .autoplay_key
                .map(|k| k.display_name())
                .unwrap_or_default(),
            loaded
                .gameplay
                .restart_song_key
                .map(|k| k.display_name())
                .unwrap_or_default(),
            loaded
                .gameplay
                .skip_song_key
                .map(|k| k.display_name())
                .unwrap_or_default(),
            loaded
                .gameplay
                .end_play_key
                .map(|k| k.display_name())
                .unwrap_or_default(),
        ];

        Self {
            loaded,
            env,
            aime_card: String::new(),
            aime_card_dirty: false,
            page: Page::Server,
            dirty: false,
            recording_key: None,
            com_redirect_input,
            aime_custom_path,
            controller_dll_input,
            chuniio32_input,
            chuniio64_input,
            aimedb_input,
            free_play_text_input,
            custom_version_input,
            amfs_input,
            appdata_input,
            option_input,
            check_option_dir,
            has_non_ascii_base_dir,
            option_dir_resolution,
            io_dll_issues,
            disable_fullscreen_optimizations: false,
            key_inputs,
        }
    }

    pub fn to_toml(&self) -> String {
        self.loaded.to_toml()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty || self.aime_card_dirty || self.loaded.migrated_from_v1
    }

    pub fn is_valid(&self) -> bool {
        self.loaded.is_valid()
    }

    pub fn can_save(&self) -> bool {
        self.loaded.is_valid() && self.aime_card_error().is_none()
    }

    pub fn migrated_from_v1(&self) -> bool {
        self.loaded.migrated_from_v1
    }

    pub fn diagnostics(&self) -> &[ConfigDiagnostic] {
        self.loaded.diagnostics()
    }

    pub fn errors(&self) -> Vec<&ConfigDiagnostic> {
        self.loaded
            .diagnostics()
            .iter()
            .filter(|d| d.level == DiagnosticLevel::Error)
            .collect()
    }

    pub fn is_recording_key(&self) -> bool {
        self.recording_key.is_some()
    }

    pub fn config(&self) -> &Config {
        &self.loaded.config
    }

    pub fn loaded(&self) -> &LoadedConfig {
        &self.loaded
    }

    pub fn loaded_mut(&mut self) -> &mut LoadedConfig {
        &mut self.loaded
    }

    pub fn environment(&self) -> &EnvironmentOptions {
        &self.env
    }

    pub fn set_environment(&mut self, env: EnvironmentOptions) {
        self.env = env;
    }

    pub fn environment_mut(&mut self) -> &mut EnvironmentOptions {
        &mut self.env
    }

    pub fn page(&self) -> Page {
        self.page
    }

    pub fn set_page(&mut self, page: Page) {
        self.page = page;
        self.recording_key = None;
    }

    pub fn aime_card(&self) -> &str {
        &self.aime_card
    }

    pub fn set_aime_card(&mut self, card: String) {
        self.aime_card = card;
        self.aime_card_dirty = false;
    }

    pub fn disable_fullscreen_optimizations(&self) -> bool {
        self.disable_fullscreen_optimizations
    }

    pub fn set_disable_fullscreen_optimizations(&mut self, disabled: bool) {
        self.disable_fullscreen_optimizations = disabled;
    }

    /// 写入用户编辑后的虚拟卡号并标记为未保存。
    pub fn edit_aime_card(&mut self, card: String) {
        self.aime_card = card;
        self.aime_card_dirty = true;
        self.dirty = true;
    }

    pub fn aime_card_dirty(&self) -> bool {
        self.aime_card_dirty
    }

    pub fn clear_aime_card_dirty(&mut self) {
        self.aime_card_dirty = false;
    }

    pub fn aime_card_error(&self) -> Option<&'static str> {
        if matches!(self.loaded.config.cabinet.aime, AimeMode::File(_)) && self.aime_card_dirty {
            let card = self.aime_card.trim();
            if !card.is_empty() && !is_valid_aime_card(card) {
                return Some("虚拟卡号必须是 20 位纯数字");
            }
        }
        None
    }

    /// 标记当前配置已成功保存，刷新基线文本并清除脏标记。
    pub fn mark_saved(&mut self) {
        let rendered = self.loaded.to_toml();
        self.loaded.original_text = Some(rendered);
        self.loaded.created_new = false;
        self.loaded.migrated_from_v1 = false;
        self.dirty = false;
    }

    /// 手动标记有改动并重新同步显式字段与校验。
    pub fn mark_changed(&mut self) {
        self.dirty = true;
        self.sync_explicit_and_validate();
    }

    /// 重新检测本地 Option 目录解析状态（仅在启用本地目录检测的模式下生效）。
    pub fn refresh_option_dir(&mut self) {
        if self.check_option_dir {
            self.option_dir_resolution = Some(resolve_option_dir(
                &self.loaded.base_dir,
                self.loaded.config.advanced.option.as_deref(),
            ));
        }
    }

    /// 重新检测当前激活的外部 IO DLL 架构与格式（仅在启用本地检测的模式下生效）。
    pub fn refresh_io_dll_issues(&mut self) {
        if self.check_option_dir {
            self.io_dll_issues =
                inspect_configured_io_dlls(&self.loaded.base_dir, &self.loaded.config);
        }
    }

    pub fn io_dll_issues(&self) -> &[IoDllIssue] {
        &self.io_dll_issues
    }

    pub fn io_dll_issue_for(&self, slot: IoDllSlot) -> Option<&IoDllIssue> {
        self.io_dll_issues.iter().find(|issue| issue.slot == slot)
    }

    pub fn option_dir_resolution(&self) -> Option<&OptionDirResolution> {
        self.option_dir_resolution.as_ref()
    }

    /// 当前游戏目录路径包含中文等非英文字符时返回错误提示（仅启用本地检测模式时生效）。
    pub fn non_ascii_path_warning(&self) -> Option<&'static str> {
        self.has_non_ascii_base_dir
            .then_some("当前游戏路径包含中文等非英文字符，游戏无法运行，请将游戏移动到纯英文路径下")
    }

    /// 返回当前启用 VFS 时的 Option 多目录冲突提示（未启用或无冲突时返回 `None`）。
    pub fn option_dir_conflict_message(&self) -> Option<String> {
        let p = &self.loaded.config.advanced.platform;
        if !(self.loaded.config.advanced.vfs && p.hook_platform && p.hook_platform_modules) {
            return None;
        }
        self.option_dir_resolution
            .as_ref()
            .and_then(OptionDirResolution::conflict_message)
    }

    fn option_placeholder(&self) -> &'static str {
        if !self.loaded.config.advanced.vfs {
            return DEFAULT_OPTION_DIR;
        }
        match self.option_dir_resolution.as_ref() {
            Some(OptionDirResolution::AutoDetected {
                display_relative, ..
            }) => display_relative,
            Some(OptionDirResolution::AutoFallback {
                display_relative, ..
            }) => display_relative,
            Some(OptionDirResolution::Conflict { .. }) => "存在多个目录，请指定路径",
            Some(OptionDirResolution::Configured { .. }) | None => DEFAULT_OPTION_DIR,
        }
    }

    /// 同步 GUI 可编辑字段的显式标记并重跑校验。
    pub fn sync_explicit_and_validate(&mut self) {
        self.sync_explicit_flags();
        self.loaded.validate();
        self.refresh_option_dir();
        self.refresh_io_dll_issues();
    }

    /// 将选定或拖入的文件路径文本写入对应目标字段。
    pub fn apply_file_path(&mut self, target: DropTarget, path_text: String) -> Result<(), String> {
        match target {
            DropTarget::Aime => {
                let mode = AimeMode::parse_str(&path_text)?;
                self.aime_custom_path = path_text;
                self.loaded.config.cabinet.aime = mode;
            }
            DropTarget::ControllerDll => {
                let mode = ControllerMode::parse_str(&path_text)?;
                self.controller_dll_input = path_text;
                self.loaded.config.cabinet.controller = mode;
            }
            DropTarget::ChuniIo32 => {
                self.chuniio32_input = path_text.clone();
                self.loaded.config.cabinet.controller = ControllerMode::Split;
                self.loaded.config.cabinet.chuniio32 = Some(path_text);
            }
            DropTarget::ChuniIo64 => {
                self.chuniio64_input = path_text.clone();
                self.loaded.config.cabinet.controller = ControllerMode::Split;
                self.loaded.config.cabinet.chuniio64 = Some(path_text);
            }
        }
        self.mark_changed();
        Ok(())
    }

    /// 在任意 `egui::Ui` 中使用默认嵌入式选项渲染编辑器。
    pub fn show(&mut self, ui: &mut egui::Ui) -> EditorOutput {
        self.show_with_options(ui, &EditorShowOptions::default())
    }

    /// 在任意 `egui::Ui` 中按指定选项渲染编辑器（支持多实例独立 ID）。
    pub fn show_with_options(
        &mut self,
        ui: &mut egui::Ui,
        options: &EditorShowOptions,
    ) -> EditorOutput {
        self.show_with_host(
            ui,
            options,
            false,
            None::<fn(&mut egui::Ui)>,
            None::<&mut fn(&mut egui::Ui)>,
        )
    }

    /// 供独立外壳等宿主在左侧栏底部追加入口并挂载自定义页面，同时保持默认库 API 兼容。
    pub fn show_with_host(
        &mut self,
        ui: &mut egui::Ui,
        options: &EditorShowOptions,
        custom_page_active: bool,
        draw_sidebar_footer: Option<impl FnOnce(&mut egui::Ui)>,
        draw_custom_page: Option<&mut impl FnMut(&mut egui::Ui)>,
    ) -> EditorOutput {
        let mut output = EditorOutput {
            recording_key_before: self.recording_key.is_some(),
            ..Default::default()
        };

        let ctx = ui.ctx().clone();
        if self.capture_recording_key(&ctx) {
            output.changed = true;
        }

        let scope_id = ui.id();
        ui.scope(|ui| {
            if options.use_builtin_theme {
                theme::apply_to_style(ui.style_mut());
            }

            if options.show_banners {
                self.draw_internal_banners(ui, scope_id);
            }

            self.draw_sidebar(
                ui,
                scope_id,
                custom_page_active,
                &mut output,
                draw_sidebar_footer,
            );
            if custom_page_active {
                if let Some(draw_page) = draw_custom_page {
                    egui::CentralPanel::default()
                        .frame(
                            egui::Frame::new()
                                .fill(theme::PAGE_BG)
                                .inner_margin(egui::Margin::symmetric(20, 16)),
                        )
                        .show(ui, |ui| {
                            draw_page(ui);
                        });
                } else {
                    self.draw_content(ui, scope_id, options, &mut output);
                }
            } else {
                self.draw_content(ui, scope_id, options, &mut output);
            }
        });

        output
    }

    fn capture_recording_key(&mut self, ctx: &egui::Context) -> bool {
        let Some(slot) = self.recording_key else {
            return false;
        };
        let events = ctx.input(|i| i.events.clone());
        for event in events {
            match event {
                egui::Event::Key {
                    key, pressed: true, ..
                } => {
                    if key == egui::Key::Escape {
                        self.recording_key = None;
                        return false;
                    }
                    if let Some(vk) = resolve_recorded_key(key) {
                        self.set_key(slot, Some(vk));
                        self.recording_key = None;
                        return true;
                    }
                }
                egui::Event::Text(text) => {
                    if let Some(vk) = resolve_recorded_text(&text) {
                        self.set_key(slot, Some(vk));
                        self.recording_key = None;
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn set_key(&mut self, slot: KeySlot, key: Option<VirtualKey>) {
        let idx = slot as usize;
        self.key_inputs[idx] = key.map(|k| k.display_name()).unwrap_or_default();
        match slot {
            KeySlot::Test => {
                if let Some(vk) = key {
                    self.loaded.config.cabinet.test_key = vk;
                }
            }
            KeySlot::Service => {
                if let Some(vk) = key {
                    self.loaded.config.cabinet.service_key = vk;
                }
            }
            KeySlot::Coin => {
                if let Some(vk) = key {
                    self.loaded.config.cabinet.coin_key = vk;
                }
            }
            KeySlot::Autoplay => {
                self.loaded.config.gameplay.autoplay_key = key;
            }
            KeySlot::RestartSong => {
                self.loaded.config.gameplay.restart_song_key = key;
            }
            KeySlot::SkipSong => {
                self.loaded.config.gameplay.skip_song_key = key;
            }
            KeySlot::EndPlay => {
                self.loaded.config.gameplay.end_play_key = key;
            }
        }
        self.mark_changed();
    }

    fn apply_key_text(&mut self, slot: KeySlot) -> Result<bool, ()> {
        let idx = slot as usize;
        let text = self.key_inputs[idx].trim().to_owned();
        if text.is_empty() {
            if matches!(
                slot,
                KeySlot::Autoplay | KeySlot::RestartSong | KeySlot::SkipSong | KeySlot::EndPlay
            ) {
                self.set_key(slot, None);
                return Ok(true);
            }
            return Err(());
        }
        if let Some(vk) = VirtualKey::parse_str(&text) {
            self.set_key(slot, Some(vk));
            Ok(true)
        } else {
            Err(())
        }
    }

    fn draw_internal_banners(&self, ui: &mut egui::Ui, scope_id: Id) {
        let non_ascii_warning = self.non_ascii_path_warning();
        let has_migration = self.loaded.migrated_from_v1;
        let option_conflict = self.option_dir_conflict_message();
        let io_dll_warnings: Vec<String> =
            self.io_dll_issues.iter().map(IoDllIssue::message).collect();
        let errors: Vec<String> = self
            .errors()
            .into_iter()
            .map(|d| d.message.clone())
            .collect();
        if non_ascii_warning.is_none()
            && !has_migration
            && option_conflict.is_none()
            && io_dll_warnings.is_empty()
            && errors.is_empty()
        {
            return;
        }

        egui::Panel::top(scope_id.with("banners"))
            .frame(
                egui::Frame::new()
                    .fill(theme::PAGE_BG)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if let Some(warning) = non_ascii_warning {
                    banner_box(ui, BANNER_ERR_BG, BANNER_ERR_TEXT, warning);
                }
                if has_migration {
                    banner_box(
                        ui,
                        BANNER_INFO_BG,
                        BANNER_INFO_TEXT,
                        "已转换旧版配置，保存后生效为 ConfigVersion = 2",
                    );
                }
                if !io_dll_warnings.is_empty() {
                    banner_box(
                        ui,
                        BANNER_WARN_BG,
                        BANNER_WARN_TEXT,
                        &io_dll_warnings.join("\n"),
                    );
                }
                if let Some(conflict) = option_conflict.as_deref() {
                    banner_box(ui, BANNER_ERR_BG, BANNER_ERR_TEXT, conflict);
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

    fn draw_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        scope_id: Id,
        custom_page_active: bool,
        output: &mut EditorOutput,
        draw_sidebar_footer: Option<impl FnOnce(&mut egui::Ui)>,
    ) {
        egui::Panel::left(scope_id.with("sidebar"))
            .exact_size(152.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::SIDEBAR_BG)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(8, 10)),
            )
            .show(ui, |ui| {
                // 用嵌套 bottom 面板贴底渲染 footer，避免 bottom_up 内嵌 vertical 撑高 min_rect 留下底部空白
                if let Some(draw_footer) = draw_sidebar_footer {
                    egui::Panel::bottom(scope_id.with("sidebar_footer"))
                        .frame(egui::Frame::NONE)
                        .show_separator_line(false)
                        .show(ui, |ui| {
                            draw_footer(ui);
                        });
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| {
                            self.draw_sidebar_pages(ui, custom_page_active, output);
                        });
                } else {
                    self.draw_sidebar_pages(ui, custom_page_active, output);
                }
            });
    }

    fn draw_sidebar_pages(
        &mut self,
        ui: &mut egui::Ui,
        custom_page_active: bool,
        output: &mut EditorOutput,
    ) {
        ui.spacing_mut().item_spacing.y = 3.0;
        for page in Page::ALL {
            let selected = !custom_page_active && self.page == page;
            if sidebar_item(ui, page.label(), selected).clicked() {
                self.page = page;
                self.recording_key = None;
                output.page_selected = true;
            }
        }
    }

    fn draw_content(
        &mut self,
        ui: &mut egui::Ui,
        scope_id: Id,
        options: &EditorShowOptions,
        output: &mut EditorOutput,
    ) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::PAGE_BG)
                    .inner_margin(egui::Margin::symmetric(20, 16)),
            )
            .show(ui, |ui| {
                ui.label(
                    RichText::new(self.page.label())
                        .size(19.0)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.add_space(10.0);
                let changed = egui::ScrollArea::vertical()
                    .id_salt(scope_id.with("scroll"))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 10.0;
                        match self.page {
                            Page::Server => self.draw_server(ui, scope_id),
                            Page::Cabinet => self.draw_cabinet(ui, scope_id),
                            Page::Input => self.draw_input(ui, scope_id, options, output),
                            Page::Display => self.draw_display(ui, scope_id, options, output),
                            Page::Audio => self.draw_audio(ui),
                            Page::Gameplay => self.draw_gameplay(ui, scope_id, output),
                            Page::Unlocker => self.draw_unlocker(ui, scope_id),
                            Page::Debug => self.draw_debug(ui),
                            Page::Advanced => self.draw_advanced(ui, scope_id),
                            Page::DoNotDisable => self.draw_do_not_disable(ui),
                        }
                    })
                    .inner;
                if changed {
                    self.mark_changed();
                    output.changed = true;
                }
            });
    }

    fn draw_server(&mut self, ui: &mut egui::Ui, scope_id: Id) -> bool {
        let mut changed = false;
        section_card(ui, None, |ui| {
            egui::Grid::new(scope_id.with("server_grid"))
                .num_columns(2)
                .spacing([16.0, 10.0])
                .show(ui, |ui| {
                    ui.label("服务器地址");
                    changed |= ui
                        .add(text_input(&mut self.loaded.config.server.default, 320.0))
                        .changed();
                    ui.end_row();

                    label_with_info(
                        ui,
                        "AimeDB 地址",
                        "刷卡认证服务器地址；留空则使用上方的服务器地址",
                    );
                    if ui
                        .add(
                            text_input(&mut self.aimedb_input, 320.0)
                                .hint_text("留空则跟随服务器地址"),
                        )
                        .changed()
                    {
                        let trimmed = self.aimedb_input.trim();
                        self.loaded.config.server.aimedb =
                            (!trimmed.is_empty()).then(|| trimmed.to_owned());
                        changed = true;
                    }
                    ui.end_row();

                    ui.label("KeyChip ID");
                    changed |= ui
                        .add(text_input(&mut self.loaded.config.server.keychip, 320.0))
                        .changed();
                    ui.end_row();

                    ui.label("游戏代号");
                    changed |= ui
                        .add(text_input(&mut self.loaded.config.server.game_id, 140.0))
                        .changed();
                    ui.end_row();
                });
        });
        changed
    }

    fn draw_cabinet(&mut self, ui: &mut egui::Ui, scope_id: Id) -> bool {
        let mut changed = false;
        section_card(ui, None, |ui| {
            egui::Grid::new(scope_id.with("cabinet_grid"))
                .num_columns(2)
                .spacing([16.0, 10.0])
                .show(ui, |ui| {
                    ui.label("机台模式");
                    let current_label = match self.loaded.config.cabinet.mode {
                        CabinetMode::Sp => "SP (120Hz)",
                        CabinetMode::Cvt => "CVT (60Hz)",
                    };
                    combo_box(scope_id.with("cabinet_mode"), current_label).show_ui(ui, |ui| {
                        changed |= ui
                            .selectable_value(
                                &mut self.loaded.config.cabinet.mode,
                                CabinetMode::Sp,
                                "SP (120Hz)",
                            )
                            .changed();
                        changed |= ui
                            .selectable_value(
                                &mut self.loaded.config.cabinet.mode,
                                CabinetMode::Cvt,
                                "CVT (60Hz)",
                            )
                            .changed();
                    });
                    ui.end_row();
                });

            ui.add_space(6.0);
            changed |= checkbox_with_info(
                ui,
                &mut self.loaded.config.cabinet.lan_slave,
                "联机从机",
                "店内多台联机时作为从机运行，单机游玩保持关闭",
            );
            changed |= checkbox_with_info(
                ui,
                &mut self.loaded.config.cabinet.auto_start_amdaemon,
                "自动启动 AM Daemon",
                "启动游戏时自动在后台拉起 AM Daemon，无需手动运行启动脚本",
            );
        });
        changed
    }

    fn draw_input(
        &mut self,
        ui: &mut egui::Ui,
        scope_id: Id,
        options: &EditorShowOptions,
        output: &mut EditorOutput,
    ) -> bool {
        let mut changed = false;
        let mut drop_rects = Vec::new();

        section_card(ui, Some("读卡器"), |ui| {
            let mut aime_kind = match &self.loaded.config.cabinet.aime {
                AimeMode::Com => AimeKind::Com,
                AimeMode::ComRedirect(_) => AimeKind::ComRedirect,
                AimeMode::File(None) => AimeKind::DefaultFile,
                AimeMode::File(Some(_)) => AimeKind::CustomFile,
                AimeMode::Dll(_) => AimeKind::Dll,
            };
            let prev_aime_kind = aime_kind;
            combo_box(
                scope_id.with("aime_mode"),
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
                self.loaded.config.cabinet.aime = match aime_kind {
                    AimeKind::Com => AimeMode::Com,
                    AimeKind::ComRedirect => {
                        let port = self
                            .com_redirect_input
                            .trim()
                            .parse::<u32>()
                            .ok()
                            .filter(|p| (1..=255).contains(p))
                            .unwrap_or(4);
                        self.com_redirect_input = port.to_string();
                        AimeMode::ComRedirect(port)
                    }
                    AimeKind::DefaultFile => AimeMode::File(None),
                    AimeKind::CustomFile => {
                        let path = if self.aime_custom_path.to_ascii_lowercase().ends_with(".txt") {
                            self.aime_custom_path.clone()
                        } else {
                            "DEVICE\\aime.txt".to_owned()
                        };
                        self.aime_custom_path = path.clone();
                        AimeMode::File(Some(path))
                    }
                    AimeKind::Dll => {
                        let path = if self.aime_custom_path.to_ascii_lowercase().ends_with(".dll") {
                            self.aime_custom_path.clone()
                        } else {
                            self.env
                                .local_dlls
                                .first()
                                .cloned()
                                .unwrap_or_else(|| "aimeio.dll".to_owned())
                        };
                        self.aime_custom_path = path.clone();
                        AimeMode::Dll(path)
                    }
                };
                changed = true;
            }

            match aime_kind {
                AimeKind::ComRedirect => {
                    ui.horizontal(|ui| {
                        ui.label("COM 端口");
                        if !self.env.com_ports.is_empty() || options.show_com_refresh {
                            let current_port = self.com_redirect_input.trim().parse::<u32>().ok();
                            let selected_label = current_port
                                .and_then(|port| {
                                    self.env
                                        .com_ports
                                        .iter()
                                        .find(|info| info.port == port)
                                        .map(|info| info.display_label())
                                })
                                .unwrap_or_else(|| format!("COM{}", self.com_redirect_input));
                            combo_box(scope_id.with("com_port_pick"), selected_label)
                                .width(220.0)
                                .show_ui(ui, |ui| {
                                    if self.env.com_ports.is_empty() {
                                        ui.label("未检测到串口");
                                    }
                                    for info in self.env.com_ports.clone() {
                                        if ui
                                            .selectable_label(
                                                current_port == Some(info.port),
                                                info.display_label(),
                                            )
                                            .clicked()
                                        {
                                            self.com_redirect_input = info.port.to_string();
                                            self.loaded.config.cabinet.aime =
                                                AimeMode::ComRedirect(info.port);
                                            changed = true;
                                        }
                                    }
                                });
                        } else {
                            ui.label("COM");
                        }
                        if ui
                            .add(text_input(&mut self.com_redirect_input, 60.0))
                            .changed()
                        {
                            if let Ok(port) = self.com_redirect_input.trim().parse::<u32>() {
                                if (1..=255).contains(&port) {
                                    self.loaded.config.cabinet.aime = AimeMode::ComRedirect(port);
                                    changed = true;
                                }
                            }
                        }
                        if options.show_com_refresh && ui.button("刷新").clicked() {
                            output.action = Some(EditorAction::RefreshComPorts);
                        }
                    });
                }
                AimeKind::DefaultFile | AimeKind::CustomFile => {
                    if aime_kind == AimeKind::CustomFile {
                        let resp = ui.horizontal(|ui| {
                            let hint = if options.show_drop_hints {
                                "拖入 .txt 或 .dll 文件"
                            } else {
                                "DEVICE\\aime.txt"
                            };
                            let edit = ui
                                .add(text_input(&mut self.aime_custom_path, 280.0).hint_text(hint));
                            if edit.changed() {
                                if let Ok(mode) = AimeMode::parse_str(&self.aime_custom_path) {
                                    self.loaded.config.cabinet.aime = mode;
                                    changed = true;
                                }
                            }
                            if options.show_file_browse && ui.button("浏览").clicked() {
                                output.action =
                                    Some(EditorAction::PickFile(FilePickKind::AimeFileOrDll));
                            }
                        });
                        drop_rects.push((DropTarget::Aime, resp.response.rect));
                    }
                    if options.show_aime_card {
                        let card_resp = ui.horizontal(|ui| {
                            ui.label("虚拟卡号");
                            let edit = ui
                                .add(text_input(&mut self.aime_card, 220.0).hint_text("20 位数字"));
                            if edit.changed() {
                                self.aime_card.retain(|ch| ch.is_ascii_digit());
                                self.aime_card.truncate(20);
                                self.aime_card_dirty = true;
                                self.dirty = true;
                                output.changed = true;
                            }
                            if ui.button("随机生成").clicked() {
                                self.aime_card = random_aime_card();
                                self.aime_card_dirty = true;
                                self.dirty = true;
                                output.changed = true;
                            }
                        });
                        if aime_kind == AimeKind::DefaultFile {
                            drop_rects.push((DropTarget::Aime, card_resp.response.rect));
                        }
                    }
                }
                AimeKind::Dll => {
                    let resp = ui.horizontal(|ui| {
                        let hint = if options.show_drop_hints {
                            "拖入 .dll 或 .txt 文件"
                        } else {
                            "aimeio.dll"
                        };
                        let edit =
                            ui.add(text_input(&mut self.aime_custom_path, 260.0).hint_text(hint));
                        if edit.changed() {
                            if let Ok(mode) = AimeMode::parse_str(&self.aime_custom_path) {
                                self.loaded.config.cabinet.aime = mode;
                                changed = true;
                            }
                        }
                        if !self.env.local_dlls.is_empty() {
                            if let Some(picked) = local_dll_combo(
                                ui,
                                &self.env.local_dlls,
                                scope_id.with("aime_dll_combo"),
                            ) {
                                self.aime_custom_path = picked.clone();
                                self.loaded.config.cabinet.aime = AimeMode::Dll(picked);
                                changed = true;
                            }
                        }
                        if options.show_file_browse && ui.button("浏览").clicked() {
                            output.action = Some(EditorAction::PickFile(FilePickKind::AimeDll));
                        }
                    });
                    drop_rects.push((DropTarget::Aime, resp.response.rect));
                    if let Some(issue) = self.io_dll_issue_for(IoDllSlot::Aime) {
                        banner_box(
                            ui,
                            BANNER_WARN_BG,
                            BANNER_WARN_TEXT,
                            &issue.inline_message(),
                        );
                    }
                }
                AimeKind::Com => {
                    if options.show_drop_hints {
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
            }
        });

        section_card(ui, Some("控制器"), |ui| {
            let mut ctrl_kind = match &self.loaded.config.cabinet.controller {
                ControllerMode::Keyboard => ControllerKind::Keyboard,
                ControllerMode::Native => ControllerKind::Native,
                ControllerMode::Dll(_) => ControllerKind::Dll,
                ControllerMode::Split => ControllerKind::Split,
            };
            let prev_ctrl_kind = ctrl_kind;
            combo_box(
                scope_id.with("controller_mode"),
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
                self.loaded.config.cabinet.controller = match ctrl_kind {
                    ControllerKind::Keyboard => ControllerMode::Keyboard,
                    ControllerKind::Native => ControllerMode::Native,
                    ControllerKind::Dll => {
                        let path = if self
                            .controller_dll_input
                            .to_ascii_lowercase()
                            .ends_with(".dll")
                        {
                            self.controller_dll_input.clone()
                        } else {
                            self.env
                                .local_dlls
                                .first()
                                .cloned()
                                .unwrap_or_else(|| "chuniio.dll".to_owned())
                        };
                        self.controller_dll_input = path.clone();
                        ControllerMode::Dll(path)
                    }
                    ControllerKind::Split => ControllerMode::Split,
                };
                changed = true;
            }

            match ctrl_kind {
                ControllerKind::Dll => {
                    let resp = ui.horizontal(|ui| {
                        let hint = if options.show_drop_hints {
                            "拖入 .dll 文件"
                        } else {
                            "chuniio.dll"
                        };
                        let edit = ui
                            .add(text_input(&mut self.controller_dll_input, 260.0).hint_text(hint));
                        if edit.changed() {
                            if let Ok(mode) = ControllerMode::parse_str(&self.controller_dll_input)
                            {
                                self.loaded.config.cabinet.controller = mode;
                                changed = true;
                            }
                        }
                        if !self.env.local_dlls.is_empty() {
                            if let Some(picked) = local_dll_combo(
                                ui,
                                &self.env.local_dlls,
                                scope_id.with("ctrl_dll_combo"),
                            ) {
                                self.controller_dll_input = picked.clone();
                                self.loaded.config.cabinet.controller = ControllerMode::Dll(picked);
                                changed = true;
                            }
                        }
                        if options.show_file_browse && ui.button("浏览").clicked() {
                            output.action =
                                Some(EditorAction::PickFile(FilePickKind::ControllerDll));
                        }
                    });
                    drop_rects.push((DropTarget::ControllerDll, resp.response.rect));
                    if let Some(issue) = self.io_dll_issue_for(IoDllSlot::ControllerSingle) {
                        banner_box(
                            ui,
                            BANNER_WARN_BG,
                            BANNER_WARN_TEXT,
                            &issue.inline_message(),
                        );
                    }
                }
                ControllerKind::Split => {
                    let resp32 = ui.horizontal(|ui| {
                        ui.label("32 位 DLL");
                        let hint = if options.show_drop_hints {
                            "拖入 32 位 .dll"
                        } else {
                            "chuniio_x86.dll"
                        };
                        if ui
                            .add(text_input(&mut self.chuniio32_input, 220.0).hint_text(hint))
                            .changed()
                        {
                            let trimmed = self.chuniio32_input.trim();
                            self.loaded.config.cabinet.chuniio32 =
                                (!trimmed.is_empty()).then(|| trimmed.to_owned());
                            changed = true;
                        }
                        if !self.env.local_dlls.is_empty() {
                            if let Some(picked) = local_dll_combo(
                                ui,
                                &self.env.local_dlls,
                                scope_id.with("ctrl_32_combo"),
                            ) {
                                self.chuniio32_input = picked.clone();
                                self.loaded.config.cabinet.chuniio32 = Some(picked);
                                changed = true;
                            }
                        }
                        if options.show_file_browse && ui.button("浏览").clicked() {
                            output.action = Some(EditorAction::PickFile(FilePickKind::ChuniIo32));
                        }
                    });
                    drop_rects.push((DropTarget::ChuniIo32, resp32.response.rect));
                    if let Some(issue) = self.io_dll_issue_for(IoDllSlot::ChuniIo32) {
                        banner_box(
                            ui,
                            BANNER_WARN_BG,
                            BANNER_WARN_TEXT,
                            &issue.inline_message(),
                        );
                    }

                    let resp64 = ui.horizontal(|ui| {
                        ui.label("64 位 DLL");
                        let hint = if options.show_drop_hints {
                            "拖入 64 位 .dll"
                        } else {
                            "chuniio_x64.dll"
                        };
                        if ui
                            .add(text_input(&mut self.chuniio64_input, 220.0).hint_text(hint))
                            .changed()
                        {
                            let trimmed = self.chuniio64_input.trim();
                            self.loaded.config.cabinet.chuniio64 =
                                (!trimmed.is_empty()).then(|| trimmed.to_owned());
                            changed = true;
                        }
                        if !self.env.local_dlls.is_empty() {
                            if let Some(picked) = local_dll_combo(
                                ui,
                                &self.env.local_dlls,
                                scope_id.with("ctrl_64_combo"),
                            ) {
                                self.chuniio64_input = picked.clone();
                                self.loaded.config.cabinet.chuniio64 = Some(picked);
                                changed = true;
                            }
                        }
                        if options.show_file_browse && ui.button("浏览").clicked() {
                            output.action = Some(EditorAction::PickFile(FilePickKind::ChuniIo64));
                        }
                    });
                    drop_rects.push((DropTarget::ChuniIo64, resp64.response.rect));
                    if let Some(issue) = self.io_dll_issue_for(IoDllSlot::ChuniIo64) {
                        banner_box(
                            ui,
                            BANNER_WARN_BG,
                            BANNER_WARN_TEXT,
                            &issue.inline_message(),
                        );
                    }
                }
                ControllerKind::Keyboard | ControllerKind::Native => {
                    if options.show_drop_hints {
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
            }
        });

        output.drop_rects.extend(drop_rects);

        section_card(ui, Some("按键绑定"), |ui| {
            let notice = self.cabinet_keys_disabled_notice();
            if let Some(notice) = notice {
                if matches!(
                    self.recording_key,
                    Some(KeySlot::Test | KeySlot::Service | KeySlot::Coin)
                ) {
                    self.recording_key = None;
                }
                banner_box(ui, BANNER_WARN_BG, BANNER_WARN_TEXT, notice);
                ui.add_space(6.0);
            }
            ui.add_enabled_ui(notice.is_none(), |ui| {
                egui::Grid::new(scope_id.with("cabinet_keys_grid"))
                    .num_columns(3)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        self.key_row(ui, "测试键", KeySlot::Test, false, None, output);
                        self.key_row(ui, "服务键", KeySlot::Service, false, None, output);
                        self.key_row(ui, "投币键", KeySlot::Coin, false, None, output);
                    });
            });
        });

        changed
    }

    fn cabinet_keys_disabled_notice(&self) -> Option<&'static str> {
        if self.loaded.config.effective_io4() {
            return None;
        }
        if self.loaded.config.cabinet.controller == ControllerMode::Native {
            Some("原装串口模式使用实体 IO4，以下按键绑定不生效")
        } else {
            Some("高级设置中已关闭 IO4 仿真，以下按键绑定不生效")
        }
    }

    fn key_row(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        slot: KeySlot,
        clearable: bool,
        tip: Option<&str>,
        output: &mut EditorOutput,
    ) {
        let idx = slot as usize;
        if let Some(tip) = tip {
            label_with_info(ui, label, tip);
        } else {
            ui.label(label);
        }
        ui.horizontal(|ui| {
            let edit = ui.add(
                text_input(&mut self.key_inputs[idx], 110.0).hint_text(if clearable {
                    "留空关闭"
                } else {
                    "如 F1"
                }),
            );
            if edit.lost_focus() {
                match self.apply_key_text(slot) {
                    Ok(true) => output.changed = true,
                    Ok(false) => {}
                    Err(()) => output.status_hint = Some("无法识别的键名或键码".to_owned()),
                }
            }
            let recording = self.recording_key == Some(slot);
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
                self.recording_key = if recording { None } else { Some(slot) };
            }
            if clearable && ui.button("清除").clicked() {
                self.set_key(slot, None);
                self.recording_key = None;
                output.changed = true;
            }
        });
        ui.end_row();
    }

    fn draw_display(
        &mut self,
        ui: &mut egui::Ui,
        scope_id: Id,
        options: &EditorShowOptions,
        output: &mut EditorOutput,
    ) -> bool {
        let mut changed = false;
        let d = &mut self.loaded.config.display;
        section_card(ui, None, |ui| {
            changed |= ui.checkbox(&mut d.windowed, "窗口模式").changed();
            ui.add_enabled_ui(d.windowed, |ui| {
                changed |= ui.checkbox(&mut d.framed, "显示边框").changed();
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("显示器");
                if self.env.monitors.is_empty() {
                    changed |= ui
                        .add(egui::DragValue::new(&mut d.monitor).range(0..=15))
                        .changed();
                    ui.label(
                        RichText::new("（0 为主显示器）")
                            .small()
                            .color(theme::TEXT_MUTED),
                    );
                } else {
                    let current_label = self
                        .env
                        .monitors
                        .iter()
                        .find(|m| m.index == d.monitor)
                        .map(|m| m.label.clone())
                        .unwrap_or_else(|| d.monitor.to_string());
                    combo_box(scope_id.with("monitor_select"), current_label)
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for monitor in &self.env.monitors {
                                changed |= ui
                                    .selectable_value(&mut d.monitor, monitor.index, &monitor.label)
                                    .changed();
                            }
                        });
                }
            });
            ui.add_space(6.0);
            changed |= ui.checkbox(&mut d.show_fps, "显示帧率").changed();
            changed |= checkbox_with_info(
                ui,
                &mut d.dpi_aware,
                "高 DPI 适配",
                "启用 Per-Monitor V2 DPI 感知，防止系统缩放导致画面模糊或窗口比例异常",
            );
            changed |= checkbox_with_info(
                ui,
                &mut d.d3d9ex,
                "启用 D3D9Ex（实验性）",
                "使用 D3D9Ex 渲染，可防止切屏或锁屏时游戏闪退",
            );
            changed |= checkbox_with_info(
                ui,
                &mut d.native_high_res,
                "原生 2K / 4K 渲染",
                "按目标显示器支持的最高 16:9 分辨率原生渲染；1080p 屏幕保持原分辨率。窗口模式下建议同时开启高 DPI 适配",
            );
            if options.show_fullscreen_optimizations {
                let mut disabled = self.disable_fullscreen_optimizations;
                if checkbox_with_info(ui, &mut disabled, "禁用全屏优化", "可能能降低延迟")
                {
                    self.disable_fullscreen_optimizations = disabled;
                    output.action = Some(EditorAction::SetDisableFullscreenOptimizations(disabled));
                }
            }
        });
        changed
    }

    fn draw_audio(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        let d = &mut self.loaded.config.display;
        section_card(ui, None, |ui| {
            changed |= checkbox_with_info(
                ui,
                &mut d.force_shared_audio,
                "强制共享音频",
                "改为共享音频模式，方便同时听其他软件声音或录屏。系统采样率必须设为 48000Hz，可能略微增加延迟",
            );
            changed |= ui
                .checkbox(&mut d.force_2ch_audio, "强制双声道音频")
                .changed();
        });
        changed
    }

    fn draw_gameplay(
        &mut self,
        ui: &mut egui::Ui,
        scope_id: Id,
        output: &mut EditorOutput,
    ) -> bool {
        let mut changed = false;
        section_card(ui, None, |ui| {
            let g = &mut self.loaded.config.gameplay;
            egui::Grid::new(scope_id.with("gameplay_toggles_grid"))
                .num_columns(2)
                .spacing([36.0, 8.0])
                .show(ui, |ui| {
                    changed |= ui.checkbox(&mut g.free_play, "免费游玩").changed();
                    changed |= checkbox_with_info(
                        ui,
                        &mut g.credit_freeze,
                        "锁定投币数",
                        "投币后不消耗剩余币数（Credit）",
                    );
                    ui.end_row();
                    changed |= ui.checkbox(&mut g.skip_warning, "跳过警告界面").changed();
                    changed |= ui
                        .checkbox(&mut g.skip_map_animation, "跳过地图动画")
                        .changed();
                    ui.end_row();
                    changed |= ui
                        .checkbox(&mut g.skip_outro, "音符结束后显示跳过按钮")
                        .changed();
                    changed |= ui
                        .checkbox(&mut g.disable_song_timer, "关闭选歌倒计时")
                        .changed();
                    ui.end_row();
                    changed |= ui
                        .checkbox(&mut g.unlock_all_difficulty, "解锁全难度")
                        .changed();
                    changed |= checkbox_with_info(
                        ui,
                        &mut g.immediate_save,
                        "打一首存一首（实验性）",
                        "每打完一首歌立即向服务器上传成绩，不必等到整局结算",
                    );
                    ui.end_row();
                    changed |= checkbox_with_info(
                        ui,
                        &mut g.result_retry,
                        "结算页显示重开按钮",
                        "在单曲结算页底部显示黄色 Retry 按钮，不增加 Track 计数直接重打本曲",
                    );
                    ui.end_row();
                });
        });

        section_card(ui, None, |ui| {
            egui::Grid::new(scope_id.with("gameplay_grid"))
                .num_columns(2)
                .spacing([16.0, 8.0])
                .show(ui, |ui| {
                    label_with_info(
                        ui,
                        "免费游玩文本",
                        "自定义右下角显示的 FREE PLAY 文字（需开启免费游玩）",
                    );
                    ui.add_enabled_ui(self.loaded.config.gameplay.free_play, |ui| {
                        if ui
                            .add(
                                text_input(&mut self.free_play_text_input, 220.0)
                                    .hint_text("留空关闭"),
                            )
                            .changed()
                        {
                            let trimmed = self.free_play_text_input.trim();
                            self.loaded.config.gameplay.free_play_text =
                                (!trimmed.is_empty()).then(|| trimmed.to_owned());
                            changed = true;
                        }
                    });
                    ui.end_row();

                    ui.label("单局最大曲数");
                    let mut enabled = self.loaded.config.gameplay.max_tracks.is_some();
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut enabled, "启用").changed() {
                            self.loaded.config.gameplay.max_tracks = enabled.then_some(4);
                            changed = true;
                        }
                        if let Some(val) = self.loaded.config.gameplay.max_tracks.as_mut() {
                            changed |= ui.add(egui::DragValue::new(val).range(1..=99)).changed();
                        }
                    });
                    ui.end_row();

                    label_with_info(
                        ui,
                        "自定义版本号",
                        "自定义标题画面显示的版本名称（如 X-VERSE）",
                    );
                    if ui
                        .add(
                            text_input(&mut self.custom_version_input, 220.0).hint_text("留空关闭"),
                        )
                        .changed()
                    {
                        let trimmed = self.custom_version_input.trim();
                        self.loaded.config.gameplay.custom_version =
                            (!trimmed.is_empty()).then(|| trimmed.to_owned());
                        changed = true;
                    }
                    ui.end_row();
                });
        });

        section_card(ui, Some("热键"), |ui| {
            egui::Grid::new(scope_id.with("gameplay_keys_grid"))
                .num_columns(3)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    self.key_row(
                        ui,
                        "自动游玩",
                        KeySlot::Autoplay,
                        true,
                        Some("开关自动游玩；打歌途中开启过会在结算时屏蔽本次成绩上传"),
                        output,
                    );
                    self.key_row(
                        ui,
                        "重开乐曲（实验性）",
                        KeySlot::RestartSong,
                        true,
                        None,
                        output,
                    );
                    self.key_row(ui, "跳过乐曲", KeySlot::SkipSong, true, None, output);
                    self.key_row(
                        ui,
                        "提前结束本局（实验性）",
                        KeySlot::EndPlay,
                        true,
                        Some("在选歌或打歌途中提前结束本局并跳转到结算页面"),
                        output,
                    );
                });
        });

        changed
    }

    fn draw_unlocker(&mut self, ui: &mut egui::Ui, scope_id: Id) -> bool {
        let mut changed = false;
        let u = &mut self.loaded.config.unlocker;
        section_card(ui, None, |ui| {
            egui::Grid::new(scope_id.with("unlocker_grid"))
                .num_columns(2)
                .spacing([36.0, 8.0])
                .show(ui, |ui| {
                    changed |= ui.checkbox(&mut u.chara, "角色").changed();
                    changed |= ui.checkbox(&mut u.music, "乐曲").changed();
                    ui.end_row();
                    changed |= ui.checkbox(&mut u.nameplate, "姓名框").changed();
                    changed |= ui.checkbox(&mut u.system_voice, "系统语音").changed();
                    ui.end_row();
                    changed |= ui.checkbox(&mut u.event, "Event").changed();
                    changed |= ui.checkbox(&mut u.map_icon, "跑图图标").changed();
                    ui.end_row();
                    changed |= ui.checkbox(&mut u.trophy, "称号").changed();
                    ui.end_row();
                });
        });
        changed
    }

    fn draw_debug(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        let a = &mut self.loaded.config.advanced;
        section_card(ui, None, |ui| {
            changed |= checkbox_with_info(
                ui,
                &mut a.enable_console,
                "控制台窗口",
                "启动游戏时显示调试日志控制台",
            );
            changed |= checkbox_with_info(
                ui,
                &mut a.hide_amdaemon_window,
                "隐藏 AM Daemon 窗口",
                "自动拉起 AM Daemon 时隐藏其控制台窗口",
            );
            changed |= checkbox_with_info(
                ui,
                &mut a.enable_crash_handler,
                "崩溃转储",
                "游戏崩溃时生成转储文件（dump），便于排查闪退原因",
            );
            changed |= checkbox_with_info(
                ui,
                &mut a.net_log,
                "网络日志",
                "记录游戏与服务器的通信日志，用于排查登录或联机问题",
            );
        });
        changed
    }

    fn draw_advanced(&mut self, ui: &mut egui::Ui, scope_id: Id) -> bool {
        let mut changed = false;
        let eff_io4 = self.loaded.config.effective_io4();
        let eff_slider = self.loaded.config.effective_slider();
        let eff_led15093 = self.loaded.config.effective_led15093();
        let eff_vfd = self.loaded.config.effective_vfd();
        let eff_led_output = self.loaded.config.effective_led_output();

        section_card_with_info(
            ui,
            "硬件仿真覆盖",
            "默认按控制器与机台模式自动推导，仅在半官拆或混搭外设时手动覆盖",
            |ui| {
                let a = &mut self.loaded.config.advanced;
                egui::Grid::new(scope_id.with("hw_override_grid"))
                    .num_columns(2)
                    .spacing([16.0, 8.0])
                    .show(ui, |ui| {
                        changed |=
                            tristate_row(ui, "IO4", scope_id.with("ov_io4"), &mut a.io4, eff_io4);
                        changed |= tristate_row(
                            ui,
                            "触摸条",
                            scope_id.with("ov_slider"),
                            &mut a.slider,
                            eff_slider,
                        );
                        changed |= tristate_row(
                            ui,
                            "LED15093",
                            scope_id.with("ov_led15093"),
                            &mut a.led15093,
                            eff_led15093,
                        );
                        changed |=
                            tristate_row(ui, "VFD", scope_id.with("ov_vfd"), &mut a.vfd, eff_vfd);
                        changed |= tristate_row(
                            ui,
                            "LED 输出",
                            scope_id.with("ov_led_output"),
                            &mut a.led_output,
                            eff_led_output,
                        );
                        ui.label("PCBID 序列号");
                        changed |= ui.add(text_input(&mut a.pcbid_serial, 240.0)).changed();
                        ui.end_row();
                    });
            },
        );

        let option_hint = self.option_placeholder();
        section_card(ui, Some("目录"), |ui| {
            let a = &mut self.loaded.config.advanced;
            egui::Grid::new(scope_id.with("adv_paths_grid"))
                .num_columns(2)
                .spacing([16.0, 8.0])
                .show(ui, |ui| {
                    ui.label("AMFS 路径");
                    if ui
                        .add(text_input(&mut self.amfs_input, 240.0).hint_text(DEFAULT_AMFS_DIR))
                        .changed()
                    {
                        let trimmed = self.amfs_input.trim();
                        a.amfs = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                        changed = true;
                    }
                    ui.end_row();
                    ui.label("AppData 路径");
                    if ui
                        .add(
                            text_input(&mut self.appdata_input, 240.0)
                                .hint_text(DEFAULT_APPDATA_DIR),
                        )
                        .changed()
                    {
                        let trimmed = self.appdata_input.trim();
                        a.appdata = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                        changed = true;
                    }
                    ui.end_row();
                    label_with_info(
                        ui,
                        "Option 路径",
                        "追加曲包与数据目录；留空会自动搜索，发现多个非空目录时将禁止启动",
                    );
                    if ui
                        .add(text_input(&mut self.option_input, 240.0).hint_text(option_hint))
                        .changed()
                    {
                        let trimmed = self.option_input.trim();
                        a.option = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                        changed = true;
                    }
                    ui.end_row();
                });
        });

        section_card_with_info(
            ui,
            "选单计时器覆盖",
            "覆盖选图、选券、段位界面的倒计时秒数（范围 -128 ~ 127）",
            |ui| {
                let a = &mut self.loaded.config.advanced;
                egui::Grid::new(scope_id.with("adv_timers_grid"))
                    .num_columns(2)
                    .spacing([16.0, 8.0])
                    .show(ui, |ui| {
                        changed |= timer_row(ui, "选图计时器", &mut a.map_select_timer);
                        changed |= timer_row(ui, "选券计时器", &mut a.ticket_select_timer);
                        changed |= timer_row(ui, "段位计时器", &mut a.course_select_timer);
                    });
            },
        );

        changed
    }

    fn draw_do_not_disable(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        let a = &mut self.loaded.config.advanced;
        section_card(ui, None, |ui| {
            changed |= checkbox_with_info(
                ui,
                &mut a.disable_encryption,
                "关闭网络加密",
                "关闭与服务器通信的加密，连接私服时必须开启",
            );
            changed |= checkbox_with_info(
                ui,
                &mut a.disable_tls,
                "关闭 TLS",
                "将游戏 HTTP 请求降级为明文传输，连接私服时通常需开启",
            );
            changed |= checkbox_with_info(
                ui,
                &mut a.bypass_1080p,
                "绕过 1080P",
                "绕过启动时的 1920×1080 分辨率检测",
            );
            changed |= checkbox_with_info(
                ui,
                &mut a.bypass_120hz,
                "绕过 120Hz",
                "绕过 SP 模式启动时的 120Hz 刷新率检测",
            );
            changed |= checkbox_with_info(
                ui,
                &mut a.bypass_appuser,
                "绕过 AppUser",
                "绕过游戏自带的运行环境完整性检测",
            );
            changed |= checkbox_with_info(
                ui,
                &mut a.skip_dns_lan_dwell,
                "跳过 DNS(LAN) 20 秒等待",
                "跳过 AM Daemon 启动时对局域网 DNS 的 20 秒等待，加快启动",
            );
            changed |= checkbox_with_info(
                ui,
                &mut a.skip_version_check,
                "允许账号版本降级",
                "如果账号版本比当前游戏设定的版本高的话，就会不能登录，开启这个功能就可以登录了",
            );
            changed |= checkbox_with_info(
                ui,
                &mut a.font_fallback,
                "中文字形补全",
                "在原版字库缺少对应中文字符时动态补字",
            );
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
        changed
    }

    /// 同步 GUI 可编辑字段的显式标记：与默认值不同的写入文件，恢复默认则回退为注释行。
    fn sync_explicit_flags(&mut self) {
        let cfg = &self.loaded.config;
        let def = Config::default();
        let exp = &mut self.loaded.explicit;

        exp.mark("Server.Default");
        exp.mark("Cabinet.Aime");
        exp.mark("Cabinet.Controller");
        exp.mark("Server.Keychip");

        exp.set("Server.Aimedb", cfg.server.aimedb.is_some());
        exp.set("Server.GameId", cfg.server.game_id != def.server.game_id);

        exp.set("Cabinet.Mode", cfg.cabinet.mode != def.cabinet.mode);
        exp.set(
            "Cabinet.LanSlave",
            cfg.cabinet.lan_slave != def.cabinet.lan_slave,
        );
        exp.set(
            "Cabinet.AutoStartAmdaemon",
            cfg.cabinet.auto_start_amdaemon != def.cabinet.auto_start_amdaemon,
        );
        exp.set("Cabinet.ChuniIo32", cfg.cabinet.chuniio32.is_some());
        exp.set("Cabinet.ChuniIo64", cfg.cabinet.chuniio64.is_some());
        exp.set(
            "Cabinet.TestKey",
            cfg.cabinet.test_key != def.cabinet.test_key,
        );
        exp.set(
            "Cabinet.ServiceKey",
            cfg.cabinet.service_key != def.cabinet.service_key,
        );
        exp.set(
            "Cabinet.CoinKey",
            cfg.cabinet.coin_key != def.cabinet.coin_key,
        );

        exp.set(
            "Display.Windowed",
            cfg.display.windowed != def.display.windowed,
        );
        exp.set("Display.Framed", cfg.display.framed != def.display.framed);
        exp.set(
            "Display.Monitor",
            cfg.display.monitor != def.display.monitor,
        );
        exp.set(
            "Display.ShowFps",
            cfg.display.show_fps != def.display.show_fps,
        );
        exp.set(
            "Display.DpiAware",
            cfg.display.dpi_aware != def.display.dpi_aware,
        );
        exp.set("Display.D3D9Ex", cfg.display.d3d9ex != def.display.d3d9ex);
        exp.set(
            "Display.NativeHighRes",
            cfg.display.native_high_res != def.display.native_high_res,
        );
        exp.set(
            "Display.ForceSharedAudio",
            cfg.display.force_shared_audio != def.display.force_shared_audio,
        );
        exp.set(
            "Display.Force2chAudio",
            cfg.display.force_2ch_audio != def.display.force_2ch_audio,
        );

        exp.set(
            "Gameplay.FreePlay",
            cfg.gameplay.free_play != def.gameplay.free_play,
        );
        exp.set(
            "Gameplay.FreePlayText",
            cfg.gameplay.free_play_text.is_some(),
        );
        exp.set(
            "Gameplay.CreditFreeze",
            cfg.gameplay.credit_freeze != def.gameplay.credit_freeze,
        );
        exp.set(
            "Gameplay.SkipWarning",
            cfg.gameplay.skip_warning != def.gameplay.skip_warning,
        );
        exp.set(
            "Gameplay.SkipMapAnimation",
            cfg.gameplay.skip_map_animation != def.gameplay.skip_map_animation,
        );
        exp.set(
            "Gameplay.SkipOutro",
            cfg.gameplay.skip_outro != def.gameplay.skip_outro,
        );
        exp.set(
            "Gameplay.DisableSongTimer",
            cfg.gameplay.disable_song_timer != def.gameplay.disable_song_timer,
        );
        exp.set("Gameplay.MaxTracks", cfg.gameplay.max_tracks.is_some());
        exp.set(
            "Gameplay.UnlockAllDifficulty",
            cfg.gameplay.unlock_all_difficulty != def.gameplay.unlock_all_difficulty,
        );
        exp.set(
            "Gameplay.ImmediateSave",
            cfg.gameplay.immediate_save != def.gameplay.immediate_save,
        );
        exp.set(
            "Gameplay.ResultRetry",
            cfg.gameplay.result_retry != def.gameplay.result_retry,
        );
        exp.set(
            "Gameplay.CustomVersion",
            cfg.gameplay.custom_version.is_some(),
        );
        exp.set("Gameplay.AutoplayKey", cfg.gameplay.autoplay_key.is_some());
        exp.set(
            "Gameplay.RestartSongKey",
            cfg.gameplay.restart_song_key.is_some(),
        );
        exp.set("Gameplay.SkipSongKey", cfg.gameplay.skip_song_key.is_some());
        exp.set("Gameplay.EndPlayKey", cfg.gameplay.end_play_key.is_some());

        exp.set("Unlocker.Chara", cfg.unlocker.chara != def.unlocker.chara);
        exp.set("Unlocker.Music", cfg.unlocker.music != def.unlocker.music);
        exp.set(
            "Unlocker.NamePlate",
            cfg.unlocker.nameplate != def.unlocker.nameplate,
        );
        exp.set(
            "Unlocker.SystemVoice",
            cfg.unlocker.system_voice != def.unlocker.system_voice,
        );
        exp.set("Unlocker.Event", cfg.unlocker.event != def.unlocker.event);
        exp.set(
            "Unlocker.MapIcon",
            cfg.unlocker.map_icon != def.unlocker.map_icon,
        );
        exp.set(
            "Unlocker.Trophy",
            cfg.unlocker.trophy != def.unlocker.trophy,
        );

        exp.set(
            "Advanced.EnableConsole",
            cfg.advanced.enable_console != def.advanced.enable_console,
        );
        exp.set(
            "Advanced.HideAmdaemonWindow",
            cfg.advanced.hide_amdaemon_window != def.advanced.hide_amdaemon_window,
        );
        exp.set(
            "Advanced.EnableCrashHandler",
            cfg.advanced.enable_crash_handler != def.advanced.enable_crash_handler,
        );
        exp.set(
            "Advanced.NetLog",
            cfg.advanced.net_log != def.advanced.net_log,
        );
        exp.set(
            "Advanced.DisableEncryption",
            cfg.advanced.disable_encryption != def.advanced.disable_encryption,
        );
        exp.set(
            "Advanced.DisableTls",
            cfg.advanced.disable_tls != def.advanced.disable_tls,
        );
        exp.set(
            "Advanced.Bypass1080p",
            cfg.advanced.bypass_1080p != def.advanced.bypass_1080p,
        );
        exp.set(
            "Advanced.Bypass120hz",
            cfg.advanced.bypass_120hz != def.advanced.bypass_120hz,
        );
        exp.set(
            "Advanced.BypassAppUser",
            cfg.advanced.bypass_appuser != def.advanced.bypass_appuser,
        );
        exp.set(
            "Advanced.SkipDnsLanDwell",
            cfg.advanced.skip_dns_lan_dwell != def.advanced.skip_dns_lan_dwell,
        );
        exp.set(
            "Advanced.SkipVersionCheck",
            cfg.advanced.skip_version_check != def.advanced.skip_version_check,
        );
        exp.set(
            "Advanced.FontFallback",
            cfg.advanced.font_fallback != def.advanced.font_fallback,
        );
        exp.set("Advanced.Vfs", cfg.advanced.vfs != def.advanced.vfs);
        exp.set("Advanced.Pcbid", cfg.advanced.pcbid != def.advanced.pcbid);
        exp.set(
            "Advanced.AmVideo",
            cfg.advanced.amvideo != def.advanced.amvideo,
        );
        exp.set("Advanced.Dvd", cfg.advanced.dvd != def.advanced.dvd);
        exp.set("Advanced.Epay", cfg.advanced.epay != def.advanced.epay);
        exp.set("Advanced.Clock", cfg.advanced.clock != def.advanced.clock);
        exp.set("Advanced.Misc", cfg.advanced.misc != def.advanced.misc);
        exp.set(
            "Advanced.NetEnv",
            cfg.advanced.net_env != def.advanced.net_env,
        );
        exp.set("Advanced.Amfs", cfg.advanced.amfs.is_some());
        exp.set("Advanced.Appdata", cfg.advanced.appdata.is_some());
        exp.set("Advanced.Option", cfg.advanced.option.is_some());
        exp.set(
            "Advanced.PcbidSerial",
            cfg.advanced.pcbid_serial != def.advanced.pcbid_serial,
        );
        exp.set(
            "Advanced.MapSelectTimer",
            cfg.advanced.map_select_timer.is_some(),
        );
        exp.set(
            "Advanced.TicketSelectTimer",
            cfg.advanced.ticket_select_timer.is_some(),
        );
        exp.set(
            "Advanced.CourseSelectTimer",
            cfg.advanced.course_select_timer.is_some(),
        );
        exp.set("Advanced.Io4", cfg.advanced.io4.is_some());
        exp.set("Advanced.Slider", cfg.advanced.slider.is_some());
        exp.set("Advanced.Led15093", cfg.advanced.led15093.is_some());
        exp.set("Advanced.Vfd", cfg.advanced.vfd.is_some());
        exp.set("Advanced.LedOutput", cfg.advanced.led_output.is_some());
    }
}

/// 自绘侧边栏导航项：固定文字绘制起点，避免悬停/激活时文字位移抖动，并补齐无障碍按钮语义。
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

pub fn section_card(
    ui: &mut egui::Ui,
    title: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    section_card_inner(ui, title, None, add_contents);
}

fn section_card_with_info(
    ui: &mut egui::Ui,
    title: &str,
    tip: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    section_card_inner(ui, Some(title), Some(tip), add_contents);
}

fn section_card_inner(
    ui: &mut egui::Ui,
    title: Option<&str>,
    tip: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(theme::CARD_BG)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(title) = title {
                let heading = RichText::new(title)
                    .size(13.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY);
                if let Some(tip) = tip {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(heading);
                        info_icon(ui, tip);
                    });
                } else {
                    ui.label(heading);
                }
                ui.add_space(4.0);
            }
            add_contents(ui);
        });
}

/// 自绘矢量圆圈 `i` 提示图标，避免不同平台字体缺失 `ⓘ` 字形或基线偏移。
fn info_icon(ui: &mut egui::Ui, tip: &str) {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(15.0), egui::Sense::hover());
    let color = if response.hovered() {
        theme::ACCENT
    } else {
        theme::TEXT_MUTED
    };
    let ppp = ui.ctx().pixels_per_point();
    let snap = |v: f32| ((v * ppp).floor() + 0.5) / ppp;
    // 对齐物理像素中心并下移 1pt，贴合中文字形在行盒内略偏下的视觉中心
    let center = egui::pos2(snap(rect.center().x), snap(rect.center().y + 1.0));
    let painter = ui.painter();
    painter.circle_stroke(center, 5.5, Stroke::new(1.2, color));
    painter.circle_filled(egui::pos2(center.x, center.y - 2.3), 0.85, color);
    painter.line_segment(
        [
            egui::pos2(center.x, center.y - 0.5),
            egui::pos2(center.x, center.y + 3.15),
        ],
        Stroke::new(1.2, color),
    );
    response.on_hover_ui(|ui| {
        ui.set_max_width(280.0);
        ui.label(tip);
    });
}

fn label_with_info(ui: &mut egui::Ui, label: &str, tip: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(label);
        info_icon(ui, tip);
    });
}

fn checkbox_with_info(ui: &mut egui::Ui, checked: &mut bool, label: &str, tip: &str) -> bool {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let changed = ui.checkbox(checked, label).changed();
        info_icon(ui, tip);
        changed
    })
    .inner
}

pub(crate) fn primary_button(ui: &mut egui::Ui, text: &str) -> bool {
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

fn combo_box(id: Id, selected_text: impl Into<egui::WidgetText>) -> egui::ComboBox {
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected_text)
        .popup_style(theme::combo_popup_style())
}

fn local_dll_combo(ui: &mut egui::Ui, dlls: &[String], id: Id) -> Option<String> {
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
    id: Id,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_toml_edits_and_marks_saved_roundtrip() {
        let mut editor = ConfigEditor::from_toml(
            "ConfigVersion = 2\n[Server]\nDefault = \"play.example.com\"\nKeychip = \"A69E-01A88888888\"\n",
        )
        .unwrap();
        assert!(!editor.is_dirty());
        assert!(editor.is_valid());

        editor.loaded_mut().config.display.show_fps = true;
        editor.loaded_mut().config.display.native_high_res = true;
        editor.loaded_mut().config.advanced.hide_amdaemon_window = true;
        editor.mark_changed();
        assert!(editor.is_dirty());

        let saved = editor.to_toml();
        assert!(saved.contains("ShowFps = true"));
        assert!(saved.contains("NativeHighRes = true"));
        assert!(saved.contains("HideAmdaemonWindow = true"));

        editor.mark_saved();
        assert!(!editor.is_dirty());

        editor.loaded_mut().config.display.show_fps = false;
        editor.loaded_mut().config.display.native_high_res = false;
        editor.mark_changed();
        let saved2 = editor.to_toml();
        assert!(saved2.contains("#ShowFps = false"));
        assert!(saved2.contains("#NativeHighRes = false"));
    }

    #[test]
    fn from_toml_detects_v1_migration_dirty_state() {
        let editor =
            ConfigEditor::from_toml("ConfigVersion = 1\n[Dns]\nDefault = \"my.server\"\n").unwrap();
        assert!(editor.migrated_from_v1());
        assert!(editor.is_dirty());
        assert!(editor.to_toml().contains("ConfigVersion = 2"));
    }

    #[test]
    fn option_input_unspecified_cleared_and_explicit_behavior() {
        let empty = ConfigEditor::from_toml(
            "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Advanced]\nAmfs = \"\"\nAppdata = \"  \"\nOption = \"\"\n",
        )
        .unwrap();
        assert!(empty.amfs_input.is_empty());
        assert!(empty.appdata_input.is_empty());
        assert!(empty.option_input.is_empty());
        assert_eq!(empty.config().advanced.amfs, None);
        assert_eq!(empty.config().advanced.appdata, None);
        assert_eq!(empty.config().advanced.option, None);
        let empty_toml = empty.to_toml();
        assert!(empty_toml.contains("#Amfs = \"amfs\""));
        assert!(empty_toml.contains("#Appdata = \"appdata\""));
        assert!(empty_toml.contains("#Option = \"../option\""));
        assert!(!empty_toml.contains("\nAmfs = \"\""));
        assert!(!empty_toml.contains("\nAppdata = \"\""));
        assert!(!empty_toml.contains("\nOption = \"\""));

        let mut explicit = ConfigEditor::from_toml(
            "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Advanced]\nAmfs = \"custom_amfs\"\nAppdata = \"custom_appdata\"\nOption = \"../option\"\n",
        )
        .unwrap();
        assert_eq!(explicit.amfs_input, "custom_amfs");
        assert_eq!(explicit.appdata_input, "custom_appdata");
        assert_eq!(explicit.option_input, "../option");
        let explicit_toml = explicit.to_toml();
        assert!(explicit_toml.contains("\nAmfs = \"custom_amfs\""));
        assert!(explicit_toml.contains("\nAppdata = \"custom_appdata\""));
        assert!(explicit_toml.contains("\nOption = \"../option\""));

        // 模拟用户删空输入框后保存：必须写成注释行而不是空字符串
        explicit.amfs_input.clear();
        explicit.appdata_input.clear();
        explicit.option_input.clear();
        explicit.loaded_mut().config.advanced.amfs = None;
        explicit.loaded_mut().config.advanced.appdata = None;
        explicit.loaded_mut().config.advanced.option = None;
        explicit.mark_changed();
        let cleared_toml = explicit.to_toml();
        assert!(cleared_toml.contains("#Amfs = \"amfs\""));
        assert!(cleared_toml.contains("#Appdata = \"appdata\""));
        assert!(cleared_toml.contains("#Option = \"../option\""));
        assert!(!cleared_toml.contains("\nAmfs = \"\""));
        assert!(!cleared_toml.contains("\nAppdata = \"\""));
        assert!(!cleared_toml.contains("\nOption = \"\""));
    }

    #[test]
    fn option_dir_conflict_detection_in_editor() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "applechu-editor-opt-{}-{nonce}",
            std::process::id()
        ));
        let bin = root.join("bin");
        std::fs::create_dir_all(bin.join("option")).unwrap();
        std::fs::write(bin.join("option").join("a.dat"), b"1").unwrap();

        let loaded = LoadedConfig::parse(
            &bin,
            "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
        )
        .unwrap();
        let mut editor = ConfigEditor::from_loaded(loaded, EnvironmentOptions::default());
        assert!(editor.option_dir_conflict_message().is_none());
        assert_eq!(editor.option_placeholder(), "option");

        // 两个非空目录时显示简短冲突 placeholder
        std::fs::create_dir_all(root.join("option")).unwrap();
        std::fs::write(root.join("option").join("b.dat"), b"2").unwrap();
        editor.refresh_option_dir();
        assert!(editor.option_dir_conflict_message().is_some());
        assert_eq!(editor.option_placeholder(), "存在多个目录，请指定路径");

        // 指定 Option 后冲突消失
        editor.loaded_mut().config.advanced.option = Some("../option".to_owned());
        editor.mark_changed();
        assert!(editor.option_dir_conflict_message().is_none());

        // 清空 Option 但关闭 Vfs 后也不再报冲突
        editor.loaded_mut().config.advanced.option = None;
        editor.loaded_mut().config.advanced.vfs = false;
        editor.mark_changed();
        assert!(editor.option_dir_conflict_message().is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn io_dll_arch_warnings_update_on_load_apply_and_mode_switch() {
        use std::time::{SystemTime, UNIX_EPOCH};

        fn fake_pe(machine: u16) -> Vec<u8> {
            let mut buf = vec![0u8; 0x100];
            buf[0..2].copy_from_slice(&0x5A4Du16.to_le_bytes());
            buf[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
            buf[0x80..0x84].copy_from_slice(&0x0000_4550u32.to_le_bytes());
            buf[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
            buf
        }

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "applechu-editor-dll-arch-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x86.dll"), fake_pe(0x014C)).unwrap();
        std::fs::write(dir.join("x64.dll"), fake_pe(0x8664)).unwrap();

        let loaded = LoadedConfig::parse(
            &dir,
            "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Cabinet]\nController = \"split\"\nChuniIo32 = \"x86.dll\"\nChuniIo64 = \"x86.dll\"\n",
        )
        .unwrap();
        let mut editor = ConfigEditor::from_loaded(loaded, EnvironmentOptions::default());
        assert_eq!(editor.io_dll_issues().len(), 1);
        assert!(editor.io_dll_issue_for(IoDllSlot::ChuniIo64).is_some());
        assert!(editor.io_dll_issue_for(IoDllSlot::ChuniIo32).is_none());
        // 警告不阻塞保存
        assert!(editor.can_save());

        // 换成 64 位 DLL 后警告消失
        editor
            .apply_file_path(DropTarget::ChuniIo64, "x64.dll".to_owned())
            .unwrap();
        assert!(editor.io_dll_issues().is_empty());

        // 拖入 32 位 AimeIO DLL 立即产生警告
        editor
            .apply_file_path(DropTarget::Aime, "x86.dll".to_owned())
            .unwrap();
        assert_eq!(editor.io_dll_issues().len(), 1);
        assert!(editor.io_dll_issue_for(IoDllSlot::Aime).is_some());

        // 切换回非 DLL 模式后警告消失
        editor.loaded_mut().config.cabinet.aime = AimeMode::File(None);
        editor.mark_changed();
        assert!(editor.io_dll_issues().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cabinet_keys_disabled_notice_follows_io4_and_controller_mode() {
        let mut editor = ConfigEditor::from_toml(
            "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
        )
        .unwrap();
        assert_eq!(editor.cabinet_keys_disabled_notice(), None);

        editor.loaded_mut().config.cabinet.controller = ControllerMode::Dll("chuniio.dll".into());
        assert_eq!(editor.cabinet_keys_disabled_notice(), None);

        editor.loaded_mut().config.cabinet.controller = ControllerMode::Split;
        assert_eq!(editor.cabinet_keys_disabled_notice(), None);

        editor.loaded_mut().config.cabinet.controller = ControllerMode::Native;
        assert_eq!(
            editor.cabinet_keys_disabled_notice(),
            Some("原装串口模式使用实体 IO4，以下按键绑定不生效")
        );

        editor.loaded_mut().config.advanced.io4 = Some(true);
        assert_eq!(editor.cabinet_keys_disabled_notice(), None);

        editor.loaded_mut().config.cabinet.controller = ControllerMode::Keyboard;
        editor.loaded_mut().config.advanced.io4 = Some(false);
        assert_eq!(
            editor.cabinet_keys_disabled_notice(),
            Some("高级设置中已关闭 IO4 仿真，以下按键绑定不生效")
        );
    }

    #[test]
    fn non_ascii_path_warning_only_triggers_for_local_non_ascii_dirs() {
        let mem_editor = ConfigEditor::from_toml(
            "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
        )
        .unwrap();
        assert_eq!(mem_editor.non_ascii_path_warning(), None);
        assert_eq!(ConfigEditor::new_initial().non_ascii_path_warning(), None);

        let temp_root = std::env::temp_dir();
        if temp_root.to_str().is_some_and(str::is_ascii) {
            let ascii_dir = temp_root.join(format!("applechu-editor-ascii-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&ascii_dir);
            std::fs::create_dir_all(&ascii_dir).unwrap();
            let loaded = LoadedConfig::parse(
                &ascii_dir,
                "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
            )
            .unwrap();
            let editor = ConfigEditor::from_loaded(loaded, EnvironmentOptions::default());
            assert_eq!(editor.non_ascii_path_warning(), None);
            let _ = std::fs::remove_dir_all(&ascii_dir);
        }

        let cn_dir = temp_root.join(format!("applechu-editor-中文-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cn_dir);
        std::fs::create_dir_all(&cn_dir).unwrap();
        let loaded = LoadedConfig::parse(
            &cn_dir,
            "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
        )
        .unwrap();
        let editor = ConfigEditor::from_loaded(loaded, EnvironmentOptions::default());
        assert!(editor.non_ascii_path_warning().is_some());
        let _ = std::fs::remove_dir_all(&cn_dir);
    }
}
