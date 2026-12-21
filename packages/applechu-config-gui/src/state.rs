//! GUI 编辑器状态与配置读写/显式标记同步逻辑。

use std::path::{Path, PathBuf};

use applechu_config::{
    verify_dll_consistency, AimeMode, Config, ConfigDiagnostic, ControllerMode, DiagnosticLevel,
    DllConsistencyReport, LoadedConfig, VirtualKey, CONFIG_FILENAME,
};

use crate::platform::{self, ComPortInfo, MonitorInfo};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Page {
    Server,
    Cabinet,
    Input,
    Display,
    Audio,
    Gameplay,
    Unlocker,
    Debug,
    Advanced,
    DoNotDisable,
}

impl Page {
    pub const ALL: [Page; 10] = [
        Page::Server,
        Page::Cabinet,
        Page::Input,
        Page::Display,
        Page::Audio,
        Page::Gameplay,
        Page::Unlocker,
        Page::Debug,
        Page::Advanced,
        Page::DoNotDisable,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Server => "服务器",
            Page::Cabinet => "机台设置",
            Page::Input => "输入设备",
            Page::Display => "显示",
            Page::Audio => "音频",
            Page::Gameplay => "游玩设置",
            Page::Unlocker => "内容解锁",
            Page::Debug => "调试工具",
            Page::Advanced => "高级设置",
            Page::DoNotDisable => "不建议关闭",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeySlot {
    Test,
    Service,
    Coin,
    Autoplay,
    RestartSong,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DropTarget {
    Aime,
    ControllerDll,
    ChuniIo32,
    ChuniIo64,
}

impl DropTarget {
    pub fn accepts_path(self, path: &Path) -> bool {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        match self {
            DropTarget::Aime => matches!(ext.as_deref(), Some("dll" | "txt")),
            DropTarget::ControllerDll | DropTarget::ChuniIo32 | DropTarget::ChuniIo64 => {
                matches!(ext.as_deref(), Some("dll"))
            }
        }
    }

    pub fn rejected_hint(self) -> &'static str {
        match self {
            DropTarget::Aime => "此处仅支持 .dll 或 .txt 文件",
            DropTarget::ControllerDll | DropTarget::ChuniIo32 | DropTarget::ChuniIo64 => {
                "此处仅支持 .dll 文件"
            }
        }
    }
}

pub fn is_config_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(CONFIG_FILENAME))
}

pub struct AppState {
    pub dir: PathBuf,
    pub loaded: LoadedConfig,
    pub dll_report: DllConsistencyReport,
    pub com_ports: Vec<ComPortInfo>,
    pub monitors: Vec<MonitorInfo>,
    pub local_dlls: Vec<String>,
    pub aime_card: String,
    pub aime_card_dirty: bool,
    pub aime_card_path: PathBuf,
    pub page: Page,
    pub dirty: bool,
    pub recording_key: Option<KeySlot>,
    pub status: Option<(String, bool)>,
    pub com_redirect_input: String,
    pub aime_custom_path: String,
    pub controller_dll_input: String,
    pub chuniio32_input: String,
    pub chuniio64_input: String,
    pub aimedb_input: String,
    pub free_play_text_input: String,
    pub custom_version_input: String,
    pub key_inputs: [String; 5],
}

impl AppState {
    pub fn load(dir: PathBuf) -> Self {
        let loaded = LoadedConfig::load_from_dir(&dir);
        let dll_report = verify_dll_consistency(&dir);
        let com_ports = platform::enumerate_com_ports();
        let monitors = platform::enumerate_monitors();
        let local_dlls = platform::scan_local_dlls(&dir);
        let aime_card_path = dir.join(loaded.effective_aime_path().replace('\\', "/"));
        let aime_card = platform::read_aime_card(&aime_card_path);

        let com_redirect_input = match loaded.cabinet.aime {
            AimeMode::ComRedirect(port) => port.to_string(),
            _ => com_ports.first().map(|p| p.port).unwrap_or(4).to_string(),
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
        ];

        Self {
            dir,
            loaded,
            dll_report,
            com_ports,
            monitors,
            local_dlls,
            aime_card,
            aime_card_dirty: false,
            aime_card_path,
            page: Page::Server,
            dirty: false,
            recording_key: None,
            status: None,
            com_redirect_input,
            aime_custom_path,
            controller_dll_input,
            chuniio32_input,
            chuniio64_input,
            aimedb_input,
            free_play_text_input,
            custom_version_input,
            key_inputs,
        }
    }

    pub fn reload(&mut self) {
        let page = self.page;
        *self = Self::load(self.dir.clone());
        self.page = page;
        self.set_status("已重新加载配置", false);
    }

    pub fn switch_dir(&mut self, dir: PathBuf) {
        let page = self.page;
        *self = Self::load(dir);
        self.page = page;
        self.set_status("已切换目录", false);
    }

    pub fn set_status(&mut self, text: impl Into<String>, is_error: bool) {
        self.status = Some((text.into(), is_error));
    }

    pub fn refresh_aime_card_path(&mut self) {
        let rel = self.loaded.effective_aime_path().replace('\\', "/");
        let new_path = self.dir.join(rel);
        if new_path != self.aime_card_path {
            self.aime_card_path = new_path;
            self.aime_card = platform::read_aime_card(&self.aime_card_path);
            self.aime_card_dirty = false;
        }
    }

    pub fn mark_changed(&mut self) {
        self.dirty = true;
        self.sync_explicit_flags();
        self.loaded.validate();
        self.refresh_aime_card_path();
    }

    pub fn set_key(&mut self, slot: KeySlot, key: Option<VirtualKey>) {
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
        }
        self.mark_changed();
    }

    pub fn apply_key_text(&mut self, slot: KeySlot) -> bool {
        let idx = slot as usize;
        let text = self.key_inputs[idx].trim().to_owned();
        if text.is_empty() {
            if matches!(slot, KeySlot::Autoplay | KeySlot::RestartSong) {
                self.set_key(slot, None);
                return true;
            }
            return false;
        }
        if let Some(vk) = VirtualKey::parse_str(&text) {
            self.set_key(slot, Some(vk));
            true
        } else {
            false
        }
    }

    pub fn apply_dropped_file(&mut self, target: DropTarget, path: &Path) -> Result<(), String> {
        if !target.accepts_path(path) {
            return Err(target.rejected_hint().to_owned());
        }
        let rel = platform::to_relative_if_inside(&self.dir, path);
        match target {
            DropTarget::Aime => {
                let mode = AimeMode::parse_str(&rel)?;
                self.aime_custom_path = rel;
                self.loaded.config.cabinet.aime = mode;
            }
            DropTarget::ControllerDll => {
                let mode = ControllerMode::parse_str(&rel)?;
                self.controller_dll_input = rel;
                self.loaded.config.cabinet.controller = mode;
            }
            DropTarget::ChuniIo32 => {
                self.chuniio32_input = rel.clone();
                self.loaded.config.cabinet.controller = ControllerMode::Split;
                self.loaded.config.cabinet.chuniio32 = Some(rel);
            }
            DropTarget::ChuniIo64 => {
                self.chuniio64_input = rel.clone();
                self.loaded.config.cabinet.controller = ControllerMode::Split;
                self.loaded.config.cabinet.chuniio64 = Some(rel);
            }
        }
        self.mark_changed();
        Ok(())
    }

    pub fn aime_card_error(&self) -> Option<&'static str> {
        if matches!(self.loaded.config.cabinet.aime, AimeMode::File(_)) && self.aime_card_dirty {
            let card = self.aime_card.trim();
            if !card.is_empty() && !platform::is_valid_aime_card(card) {
                return Some("虚拟卡号必须是 20 位纯数字");
            }
        }
        None
    }

    pub fn can_save(&self) -> bool {
        self.loaded.is_valid() && self.aime_card_error().is_none()
    }

    pub fn save(&mut self) -> Result<(), String> {
        self.sync_explicit_flags();
        self.loaded.validate();
        if !self.loaded.is_valid() {
            let msg = self
                .loaded
                .errors()
                .first()
                .map(|d| d.message.clone())
                .unwrap_or_else(|| "配置存在错误，无法保存".to_owned());
            return Err(msg);
        }

        if let Some(err) = self.aime_card_error() {
            return Err(err.to_owned());
        }

        // 先更新卡号文件再落盘配置，避免卡号写入失败却提前改动 AppleChu.toml
        if matches!(self.loaded.config.cabinet.aime, AimeMode::File(_)) && self.aime_card_dirty {
            let card = self.aime_card.trim();
            if card.is_empty() {
                if self.aime_card_path.exists() {
                    std::fs::remove_file(&self.aime_card_path)
                        .map_err(|err| format!("删除卡号文件失败：{err}"))?;
                }
            } else {
                platform::write_aime_card(&self.aime_card_path, card)
                    .map_err(|err| format!("保存卡号文件失败：{err}"))?;
            }
            self.aime_card_dirty = false;
        }

        let (wrote, backup) = self
            .loaded
            .save_if_needed()
            .map_err(|err| format!("保存 AppleChu.toml 失败：{err}"))?;

        let rendered = self.loaded.to_toml();
        self.loaded.original_text = Some(rendered);
        self.loaded.created_new = false;
        self.loaded.migrated_from_v1 = false;
        self.dirty = false;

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

    pub fn errors(&self) -> Vec<&ConfigDiagnostic> {
        self.loaded
            .diagnostics()
            .iter()
            .filter(|d| d.level == DiagnosticLevel::Error)
            .collect()
    }

    /// 同步 GUI 可编辑字段的显式标记：与默认值不同的写入文件，恢复默认则回退为注释行。
    fn sync_explicit_flags(&mut self) {
        let cfg = &self.loaded.config;
        let def = Config::default();
        let exp = &mut self.loaded.explicit;

        // 基础常显字段
        exp.mark("Server.Default");
        exp.mark("Cabinet.Aime");
        exp.mark("Cabinet.Controller");
        exp.mark("Server.Keychip");

        // [Server]
        exp.set("Server.Aimedb", cfg.server.aimedb.is_some());
        exp.set("Server.GameId", cfg.server.game_id != def.server.game_id);

        // [Cabinet]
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

        // [Display]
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
        exp.set(
            "Display.ForceSharedAudio",
            cfg.display.force_shared_audio != def.display.force_shared_audio,
        );
        exp.set(
            "Display.Force2chAudio",
            cfg.display.force_2ch_audio != def.display.force_2ch_audio,
        );

        // [Gameplay]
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
            "Gameplay.SkipStartup",
            cfg.gameplay.skip_startup != def.gameplay.skip_startup,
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
            "Gameplay.DisableSongTimer",
            cfg.gameplay.disable_song_timer != def.gameplay.disable_song_timer,
        );
        exp.set("Gameplay.MaxTracks", cfg.gameplay.max_tracks.is_some());
        exp.set(
            "Gameplay.UnlockAllDifficulty",
            cfg.gameplay.unlock_all_difficulty != def.gameplay.unlock_all_difficulty,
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

        // [Unlocker]
        exp.set(
            "Unlocker.Enable",
            cfg.unlocker.enable != def.unlocker.enable,
        );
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

        // [Advanced]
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
        exp.set("Advanced.Amfs", cfg.advanced.amfs != def.advanced.amfs);
        exp.set(
            "Advanced.Appdata",
            cfg.advanced.appdata != def.advanced.appdata,
        );
        exp.set(
            "Advanced.Option",
            cfg.advanced.option != def.advanced.option,
        );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_target_filters_extensions() {
        assert!(DropTarget::Aime.accepts_path(Path::new("aimeio.dll")));
        assert!(DropTarget::Aime.accepts_path(Path::new("aime.txt")));
        assert!(!DropTarget::Aime.accepts_path(Path::new("image.png")));

        assert!(DropTarget::ControllerDll.accepts_path(Path::new("chuniio.dll")));
        assert!(!DropTarget::ControllerDll.accepts_path(Path::new("aime.txt")));
        assert!(!DropTarget::ChuniIo32.accepts_path(Path::new("note.md")));
        assert!(DropTarget::ChuniIo64.accepts_path(Path::new("io_x64.DLL")));
        assert!(is_config_file(Path::new("/tmp/AppleChu.toml")));
        assert!(!is_config_file(Path::new("/tmp/other.toml")));
    }

    #[test]
    fn edit_and_save_syncs_explicit_flags_and_hides_defaults() {
        let dir = std::env::temp_dir().join(format!("applechu-gui-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut state = AppState::load(dir.clone());
        state.loaded.config.display.show_fps = true;
        state.loaded.config.advanced.hide_amdaemon_window = true;
        state.mark_changed();
        state.save().unwrap();

        let saved = std::fs::read_to_string(dir.join(CONFIG_FILENAME)).unwrap();
        assert!(saved.contains("ShowFps = true"));
        assert!(saved.contains("HideAmdaemonWindow = true"));

        state.loaded.config.display.show_fps = false;
        state.mark_changed();
        state.save().unwrap();
        let saved2 = std::fs::read_to_string(dir.join(CONFIG_FILENAME)).unwrap();
        assert!(saved2.contains("#ShowFps = false"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clearing_aime_card_removes_existing_card_file() {
        let dir = std::env::temp_dir().join(format!("applechu-gui-card-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("DEVICE")).unwrap();
        let card_path = dir.join("DEVICE").join("aime.txt");
        std::fs::write(&card_path, "01234567890123456789\r\n").unwrap();

        let mut state = AppState::load(dir.clone());
        state.loaded.config.cabinet.aime = AimeMode::File(None);
        state.aime_card = String::new();
        state.aime_card_dirty = true;
        state.save().unwrap();

        assert!(!card_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
