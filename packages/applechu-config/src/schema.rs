//! v2 配置结构体、默认值、自动推导、解析与校验。

use std::collections::{BTreeMap, BTreeSet};

use crate::keys_equal;
use crate::types::{AimeMode, CabinetMode, ControllerMode, VirtualKey};

pub const DEFAULT_IR: [u8; 6] = *b"456789";

pub const DEFAULT_CELLS: [u8; 32] = *b"LLLLKKKKJJJJHHHHGGGGFFFFDDDDSSSS";

pub const DEFAULT_PLAY_HOST: &str = "play.mumur.net";
pub const DEFAULT_AIME_HOST: &str = "aime.mumur.net";
pub const DEFAULT_AIME_PATH: &str = r"DEVICE\aime.txt";
pub const EXAMPLE_KEYCHIP: &str = "A69E-01A88888888";

/// 校验 Keychip ID 格式：16 位 ASCII，第 5 位为 `-`，其余为大写字母或数字。
pub fn is_valid_keychip(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 16
        && bytes[4] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(idx, byte)| idx == 4 || byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiagnosticLevel {
    Warning,
    Error,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigDiagnostic {
    pub level: DiagnosticLevel,
    pub message: String,
}

impl ConfigDiagnostic {
    pub fn warning(message: String) -> Self {
        Self {
            level: DiagnosticLevel::Warning,
            message,
        }
    }

    pub fn error(message: String) -> Self {
        Self {
            level: DiagnosticLevel::Error,
            message,
        }
    }
}

/// AppleChu v2 完整配置（游戏侧与 AM Daemon 侧共享同一结构）。
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub server: ServerConfig,
    pub cabinet: CabinetConfig,
    pub display: DisplayConfig,
    pub gameplay: GameplayConfig,
    pub unlocker: UnlockerConfig,
    pub advanced: AdvancedConfig,
}

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub default: String,
    /// 未填写/注释/空字符串时运行时回退到 `default`。
    pub aimedb: Option<String>,
    pub keychip: String,
    pub game_id: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            default: DEFAULT_PLAY_HOST.to_owned(),
            aimedb: None,
            // 未填写时不静默填入示例狗号，交由校验强制要求用户配置。
            keychip: String::new(),
            game_id: "SDHD".to_owned(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct CabinetConfig {
    pub mode: CabinetMode,
    pub lan_slave: bool,
    pub auto_start_amdaemon: bool,
    pub aime: AimeMode,
    pub controller: ControllerMode,
    pub chuniio32: Option<String>,
    pub chuniio64: Option<String>,
    pub test_key: VirtualKey,
    pub service_key: VirtualKey,
    pub coin_key: VirtualKey,
}

impl Default for CabinetConfig {
    fn default() -> Self {
        Self {
            mode: CabinetMode::Sp,
            lan_slave: false,
            auto_start_amdaemon: true,
            aime: AimeMode::Com,
            controller: ControllerMode::Keyboard,
            chuniio32: None,
            chuniio64: None,
            test_key: VirtualKey::new(0x70),
            service_key: VirtualKey::new(0x71),
            coin_key: VirtualKey::new(0x72),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DisplayConfig {
    pub windowed: bool,
    pub framed: bool,
    pub monitor: i32,
    pub show_fps: bool,
    pub dpi_aware: bool,
    pub d3d9ex: bool,
    pub native_high_res: bool,
    pub force_shared_audio: bool,
    pub force_2ch_audio: bool,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            windowed: false,
            framed: true,
            monitor: 0,
            show_fps: false,
            dpi_aware: false,
            d3d9ex: false,
            native_high_res: false,
            force_shared_audio: false,
            force_2ch_audio: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct GameplayConfig {
    pub free_play: bool,
    pub free_play_text: Option<String>,
    pub credit_freeze: bool,
    pub skip_warning: bool,
    pub skip_map_animation: bool,
    pub skip_outro: bool,
    pub disable_song_timer: bool,
    pub max_tracks: Option<i32>,
    pub unlock_all_difficulty: bool,
    pub immediate_save: bool,
    pub result_retry: bool,
    pub custom_version: Option<String>,
    pub autoplay_key: Option<VirtualKey>,
    pub restart_song_key: Option<VirtualKey>,
    pub skip_song_key: Option<VirtualKey>,
    pub end_play_key: Option<VirtualKey>,
}

#[derive(Clone, Debug, Default)]
pub struct UnlockerConfig {
    pub chara: bool,
    pub music: bool,
    pub nameplate: bool,
    pub system_voice: bool,
    pub event: bool,
    pub map_icon: bool,
    pub trophy: bool,
}

impl UnlockerConfig {
    pub fn any_enabled(&self) -> bool {
        self.chara
            || self.music
            || self.nameplate
            || self.system_voice
            || self.event
            || self.map_icon
            || self.trophy
    }

    pub(crate) fn legacy_enabled_defaults() -> Self {
        Self {
            chara: true,
            music: true,
            nameplate: true,
            system_voice: true,
            event: false,
            map_icon: true,
            trophy: true,
        }
    }
}

pub const DEFAULT_AMFS_DIR: &str = "amfs";
pub const DEFAULT_APPDATA_DIR: &str = "appdata";

#[derive(Clone, Debug)]
pub struct AdvancedConfig {
    pub enable_console: bool,
    pub hide_amdaemon_window: bool,
    pub enable_crash_handler: bool,
    pub net_log: bool,
    pub disable_encryption: bool,
    pub disable_tls: bool,
    pub bypass_1080p: bool,
    pub bypass_120hz: bool,
    pub bypass_appuser: bool,
    pub skip_dns_lan_dwell: bool,
    pub skip_version_check: bool,
    pub font_fallback: bool,
    pub vfs: bool,
    pub pcbid: bool,
    pub amvideo: bool,
    pub dvd: bool,
    pub epay: bool,
    pub clock: bool,
    pub misc: bool,
    pub net_env: bool,
    pub amfs: Option<String>,
    pub appdata: Option<String>,
    pub option: Option<String>,
    pub pcbid_serial: String,
    pub map_select_timer: Option<i8>,
    pub ticket_select_timer: Option<i8>,
    pub course_select_timer: Option<i8>,
    pub io4: Option<bool>,
    pub slider: Option<bool>,
    pub led15093: Option<bool>,
    pub vfd: Option<bool>,
    pub led_output: Option<bool>,
    pub dns: AdvancedDnsConfig,
    pub keychip: AdvancedKeychipConfig,
    pub amdaemon: AdvancedAmdaemonConfig,
    pub platform: AdvancedPlatformConfig,
    pub hardware: AdvancedHardwareConfig,
    pub keys: AdvancedKeysConfig,
}

impl Default for AdvancedConfig {
    fn default() -> Self {
        Self {
            enable_console: true,
            hide_amdaemon_window: false,
            enable_crash_handler: true,
            net_log: false,
            disable_encryption: true,
            disable_tls: true,
            bypass_1080p: true,
            bypass_120hz: true,
            bypass_appuser: true,
            skip_dns_lan_dwell: true,
            skip_version_check: true,
            font_fallback: true,
            vfs: true,
            pcbid: true,
            amvideo: true,
            dvd: true,
            epay: true,
            clock: true,
            misc: true,
            net_env: true,
            amfs: None,
            appdata: None,
            option: None,
            pcbid_serial: "ACAE01A99999999".to_owned(),
            map_select_timer: None,
            ticket_select_timer: None,
            course_select_timer: None,
            io4: None,
            slider: None,
            led15093: None,
            vfd: None,
            led_output: None,
            dns: AdvancedDnsConfig::default(),
            keychip: AdvancedKeychipConfig::default(),
            amdaemon: AdvancedAmdaemonConfig::default(),
            platform: AdvancedPlatformConfig::default(),
            hardware: AdvancedHardwareConfig::default(),
            keys: AdvancedKeysConfig::default(),
        }
    }
}

impl AdvancedConfig {
    pub fn effective_amfs(&self) -> &str {
        self.amfs.as_deref().unwrap_or(DEFAULT_AMFS_DIR)
    }

    pub fn effective_appdata(&self) -> &str {
        self.appdata.as_deref().unwrap_or(DEFAULT_APPDATA_DIR)
    }
}

#[derive(Clone, Debug)]
pub struct AdvancedDnsConfig {
    pub enable: bool,
    pub router: String,
    pub startup: String,
    pub billing: String,
    pub title: String,
    pub replace_host: bool,
    pub startup_port: u16,
    pub billing_port: u16,
    pub aimedb_port: u16,
}

impl Default for AdvancedDnsConfig {
    fn default() -> Self {
        Self {
            enable: true,
            router: String::new(),
            startup: String::new(),
            billing: String::new(),
            title: String::new(),
            replace_host: true,
            startup_port: 0,
            billing_port: 0,
            aimedb_port: 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AdvancedKeychipConfig {
    pub enable: bool,
    pub platform_id: String,
    pub region: u32,
    pub billing_type: u32,
    pub system_flag: u32,
    pub subnet: String,
    pub billing_ca: String,
    pub billing_pub: String,
}

impl Default for AdvancedKeychipConfig {
    fn default() -> Self {
        Self {
            enable: true,
            platform_id: String::new(),
            region: 1,
            billing_type: 1,
            system_flag: 0x64,
            subnet: "192.168.139.0".to_owned(),
            billing_ca: r"DEVICE\ca.crt".to_owned(),
            billing_pub: r"DEVICE\billing.pub".to_owned(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct AdvancedAmdaemonConfig {
    pub enable: bool,
    pub executable: String,
    pub terminate_on_exit: bool,
    pub append_config_args: bool,
    pub config_files: Vec<String>,
}

impl Default for AdvancedAmdaemonConfig {
    fn default() -> Self {
        Self {
            enable: true,
            executable: "amdaemon.exe".to_owned(),
            terminate_on_exit: true,
            append_config_args: true,
            config_files: vec!["config_*.json".to_owned()],
        }
    }
}

#[derive(Clone, Debug)]
pub struct AdvancedPlatformConfig {
    pub allow_amfs_downloads: bool,
    pub clock_timezone: String,
    pub clock_timewarp: i64,
    pub clock_writeable: bool,
    pub misc_allow_reboot: bool,
    pub misc_allow_master_key_write: bool,
    pub misc_next_process: String,
    pub epay_hook: bool,
    pub openssl_force_legacy_sha: bool,
    pub net_env_addr_suffix: u32,
    pub net_env_router_suffix: u32,
    pub net_env_mac_addr: String,
    pub net_env_broadcast: String,
    pub hook_platform: bool,
    pub hook_platform_modules: bool,
    pub hook_iohook: bool,
    pub hook_devices: bool,
}

impl Default for AdvancedPlatformConfig {
    fn default() -> Self {
        Self {
            allow_amfs_downloads: false,
            clock_timezone: "jst".to_owned(),
            clock_timewarp: 0,
            clock_writeable: false,
            misc_allow_reboot: false,
            misc_allow_master_key_write: false,
            misc_next_process: String::new(),
            epay_hook: true,
            openssl_force_legacy_sha: false,
            net_env_addr_suffix: 11,
            net_env_router_suffix: 254,
            net_env_mac_addr: "01:02:03:04:05:06".to_owned(),
            net_env_broadcast: "255.255.255.255".to_owned(),
            hook_platform: true,
            hook_platform_modules: true,
            hook_iohook: true,
            hook_devices: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AdvancedHardwareConfig {
    pub io4_foreground: bool,
    pub aime_cvt_port: u32,
    pub aime_sp_port: u32,
    pub aime_high_baud: bool,
    pub aime_path: String,
    pub felica_path: String,
    pub authdata_path: String,
    pub aime_gen: bool,
    pub felica_gen: bool,
    pub aime_scan_key: VirtualKey,
    pub aime_gen_version: u8,
    pub aime_proxy_flag: u8,
    pub led_port0: u32,
    pub led_port1: u32,
    pub led_board_number: String,
    pub led_chip_number: String,
    pub led_boot_chip_number: String,
    pub led_fw_ver: u8,
    pub led_fw_sum: u16,
    pub led_high_baud: bool,
    pub vfd_port: u32,
    pub vfd_utf_conversion: bool,
    pub led_cab_pipe: bool,
    pub led_cab_serial: bool,
    pub led_controller_pipe: bool,
    pub led_controller_serial: bool,
    pub led_controller_openithm: bool,
    pub led_serial_port: String,
    pub led_serial_baud: u32,
}

impl Default for AdvancedHardwareConfig {
    fn default() -> Self {
        Self {
            io4_foreground: true,
            aime_cvt_port: 4,
            aime_sp_port: 4,
            aime_high_baud: true,
            aime_path: DEFAULT_AIME_PATH.to_owned(),
            felica_path: r"DEVICE\felica.txt".to_owned(),
            authdata_path: r"DEVICE\authdata.bin".to_owned(),
            aime_gen: true,
            felica_gen: false,
            aime_scan_key: VirtualKey::new(0x0D),
            aime_gen_version: 0,
            aime_proxy_flag: 2,
            led_port0: 0,
            led_port1: 0,
            led_board_number: "15093-06".to_owned(),
            led_chip_number: "6710 ".to_owned(),
            led_boot_chip_number: "6709 ".to_owned(),
            led_fw_ver: 0x90,
            led_fw_sum: 0xADF7,
            led_high_baud: false,
            vfd_port: 0,
            vfd_utf_conversion: false,
            led_cab_pipe: true,
            led_cab_serial: false,
            led_controller_pipe: true,
            led_controller_serial: false,
            led_controller_openithm: false,
            led_serial_port: "COM5".to_owned(),
            led_serial_baud: 921_600,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AdvancedKeysConfig {
    pub ir: VirtualKey,
    pub air: [VirtualKey; 6],
    pub cells: [VirtualKey; 32],
}

impl Default for AdvancedKeysConfig {
    fn default() -> Self {
        Self {
            ir: VirtualKey::new(0x20),
            air: DEFAULT_IR.map(VirtualKey::new),
            cells: DEFAULT_CELLS.map(VirtualKey::new),
        }
    }
}

/// 记录用户在配置文件中显式写过的键（格式：`"Section.Key"` 或 `"Advanced.Sub.Key"`）。
#[derive(Clone, Debug, Default)]
pub struct ExplicitFlags {
    keys: BTreeSet<String>,
}

impl ExplicitFlags {
    pub fn mark(&mut self, path: impl Into<String>) {
        self.keys.insert(path.into());
    }

    pub fn remove(&mut self, path: &str) {
        self.keys.remove(path);
    }

    pub fn set(&mut self, path: impl Into<String>, active: bool) {
        let path = path.into();
        if active {
            self.keys.insert(path);
        } else {
            self.keys.remove(&path);
        }
    }

    pub fn has(&self, path: &str) -> bool {
        self.keys.contains(path)
    }

    pub fn has_prefix(&self, prefix: &str) -> bool {
        self.keys.iter().any(|key| key.starts_with(prefix))
    }
}

/// 保存用户文件中未识别的键或段，写回时以 `#~` 保留而不静默丢弃。
#[derive(Clone, Debug, Default)]
pub struct UnknownEntries {
    pub sections: BTreeMap<String, Vec<(String, toml::Value)>>,
    pub top_level: Vec<(String, toml::Value)>,
    /// 从原文件读取出的既有 `#~` 注释行，保证多次加载写回后仍不丢失。
    pub preserved_top_level: Vec<String>,
    pub preserved_sections: BTreeMap<String, Vec<String>>,
    pub preserved_extra_sections: Vec<(String, Vec<String>)>,
}

/// 从原配置文本中提取既有 `#~` 注释行（以及其所在的 `#[section]` 块）。
pub(crate) fn extract_preserved_unknown_lines(source: &str, unknown: &mut UnknownEntries) {
    let mut current_section: Option<String> = None;
    let mut in_commented_section = false;
    for raw_line in source.lines() {
        let line = raw_line.trim();
        if let Some(rest) = line.strip_prefix("#[") {
            if let Some(name) = rest.strip_suffix(']') {
                current_section = Some(name.trim().to_owned());
                in_commented_section = true;
                continue;
            }
        }
        if let Some(rest) = line.strip_prefix('[') {
            if let Some(name) = rest.strip_suffix(']') {
                current_section = Some(name.trim().to_owned());
                in_commented_section = false;
                continue;
            }
        }
        if !line.starts_with("#~") {
            continue;
        }
        let owned = line.to_owned();
        let entry_key = line
            .strip_prefix("#~")
            .and_then(|s| s.split_once('='))
            .map(|(k, _)| k.trim());
        match current_section.as_deref() {
            None => {
                let already_parsed = entry_key.is_some_and(|k| {
                    unknown
                        .top_level
                        .iter()
                        .any(|(ek, _)| eq_preserved_key(ek, k))
                });
                if !already_parsed && !unknown.preserved_top_level.contains(&owned) {
                    unknown.preserved_top_level.push(owned);
                }
            }
            Some(sec) if in_commented_section => {
                if let Some((_, lines)) = unknown
                    .preserved_extra_sections
                    .iter_mut()
                    .find(|(name, _)| name == sec)
                {
                    if !lines.contains(&owned) {
                        lines.push(owned);
                    }
                } else {
                    unknown
                        .preserved_extra_sections
                        .push((sec.to_owned(), vec![owned]));
                }
            }
            Some(sec) => {
                let already_parsed = entry_key.is_some_and(|k| {
                    unknown.sections.get(sec).is_some_and(|entries| {
                        entries.iter().any(|(ek, _)| eq_preserved_key(ek, k))
                    })
                });
                if !already_parsed {
                    let bucket = unknown
                        .preserved_sections
                        .entry(sec.to_owned())
                        .or_default();
                    if !bucket.contains(&owned) {
                        bucket.push(owned);
                    }
                }
            }
        }
    }
}

fn eq_preserved_key(raw_key: &str, comment_key: &str) -> bool {
    let trimmed = comment_key.trim();
    if trimmed == raw_key {
        return true;
    }
    if let Ok(toml::Value::String(unquoted)) = trimmed.parse::<toml::Value>() {
        return unquoted == raw_key;
    }
    false
}

impl Config {
    /// 首次生成 `AppleChu.toml` 或 `AppleChu.example.toml` 时使用的初始配置。
    pub fn initial_preset() -> (Self, ExplicitFlags) {
        let mut config = Self::default();
        config.server.aimedb = Some(DEFAULT_AIME_HOST.to_owned());
        let mut explicit = ExplicitFlags::default();
        explicit.mark("Server.Default");
        explicit.mark("Server.Aimedb");
        explicit.mark("Server.Keychip");
        explicit.mark("Cabinet.Aime");
        explicit.mark("Cabinet.Controller");
        (config, explicit)
    }

    pub fn effective_aimedb(&self) -> &str {
        self.server
            .aimedb
            .as_deref()
            .filter(|value| !value.is_empty())
            .unwrap_or(&self.server.default)
    }

    pub fn effective_io4(&self) -> bool {
        self.advanced
            .io4
            .unwrap_or(!matches!(self.cabinet.controller, ControllerMode::Native))
    }

    pub fn effective_slider(&self) -> bool {
        self.advanced
            .slider
            .unwrap_or(!matches!(self.cabinet.controller, ControllerMode::Native))
    }

    pub fn effective_led15093(&self) -> bool {
        self.advanced
            .led15093
            .unwrap_or(!matches!(self.cabinet.controller, ControllerMode::Native))
    }

    pub fn effective_vfd(&self) -> bool {
        self.cabinet.mode.is_sp()
            && self
                .advanced
                .vfd
                .unwrap_or(!matches!(self.cabinet.controller, ControllerMode::Native))
    }

    pub fn effective_led_output(&self) -> bool {
        self.advanced
            .led_output
            .unwrap_or(self.effective_led15093() || self.effective_slider())
    }

    pub fn effective_aime_path(&self) -> &str {
        match &self.cabinet.aime {
            AimeMode::File(Some(path)) => path.as_str(),
            _ => self.advanced.hardware.aime_path.as_str(),
        }
    }

    pub fn requires_localhost_patch(&self) -> bool {
        if !self.advanced.dns.enable {
            return false;
        }
        [
            self.server.default.as_str(),
            self.effective_aimedb(),
            self.advanced.dns.router.as_str(),
            self.advanced.dns.startup.as_str(),
            self.advanced.dns.billing.as_str(),
            self.advanced.dns.title.as_str(),
        ]
        .into_iter()
        .any(is_loopback_target)
    }
}

fn is_loopback_target(target: &str) -> bool {
    let target = target.trim();
    let authority = target
        .split_once("://")
        .map_or(target, |(_, authority)| authority)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = endpoint_host(authority).trim_end_matches('.');
    host.eq_ignore_ascii_case("localhost")
        || host
            .to_ascii_lowercase()
            .strip_suffix(".localhost")
            .is_some_and(|prefix| !prefix.is_empty())
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

fn endpoint_host(authority: &str) -> &str {
    if authority.parse::<std::net::IpAddr>().is_ok() {
        return authority;
    }
    if let Some(bracketed) = authority.strip_prefix('[') {
        return bracketed
            .split_once(']')
            .map_or(bracketed, |(host, _)| host);
    }
    authority
        .rsplit_once(':')
        .filter(|(_, port)| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()))
        .map_or(authority, |(host, _)| host)
}

pub(crate) fn find_key<'a>(table: &'a toml::Table, key: &str) -> Option<&'a toml::Value> {
    table.get(key).or_else(|| {
        table
            .iter()
            .find(|(entry_key, _)| keys_equal(entry_key, key))
            .map(|(_, value)| value)
    })
}

pub(crate) fn find_table<'a>(root: &'a toml::Table, name: &str) -> Option<&'a toml::Table> {
    find_key(root, name).and_then(toml::Value::as_table)
}

/// 解析 v2 TOML 表。
pub(crate) fn parse_v2(
    root: &toml::Table,
) -> (Config, ExplicitFlags, UnknownEntries, Vec<ConfigDiagnostic>) {
    let mut cfg = Config::default();
    let mut exp = ExplicitFlags::default();
    let mut unk = UnknownEntries::default();
    let mut diag = Vec::new();
    detect_duplicate_keys(root, "顶层", &mut diag);

    for (key, value) in root {
        if keys_equal(key, "ConfigVersion") || keys_equal(key, "Version") {
            continue;
        }
        if value.is_table()
            && [
                "Server", "Cabinet", "Display", "Gameplay", "Unlocker", "Advanced",
            ]
            .iter()
            .any(|known| keys_equal(key, known))
        {
            continue;
        }
        if value.is_table() {
            diag.push(ConfigDiagnostic::warning(format!(
                "未识别的配置段 [{key}]，已作为注释保留"
            )));
            if let Some(table) = value.as_table() {
                for (sub_k, sub_v) in table {
                    unk.sections
                        .entry(key.clone())
                        .or_default()
                        .push((sub_k.clone(), sub_v.clone()));
                }
            }
        } else {
            diag.push(ConfigDiagnostic::warning(format!(
                "未识别的顶层配置项 {key}，已作为注释保留"
            )));
            unk.top_level.push((key.clone(), value.clone()));
        }
    }

    if let Some(t) = find_table(root, "Server") {
        let mut p = Parser::new("Server", t, &mut exp, &mut unk, &mut diag);
        p.string("Default", &mut cfg.server.default);
        p.opt_nonempty_string("Aimedb", &mut cfg.server.aimedb);
        p.string("Keychip", &mut cfg.server.keychip);
        p.string("GameId", &mut cfg.server.game_id);
        p.finish();
    }

    if let Some(t) = find_table(root, "Cabinet") {
        let mut p = Parser::new("Cabinet", t, &mut exp, &mut unk, &mut diag);
        p.cabinet_mode("Mode", &mut cfg.cabinet.mode);
        p.bool("LanSlave", &mut cfg.cabinet.lan_slave);
        p.bool("AutoStartAmdaemon", &mut cfg.cabinet.auto_start_amdaemon);
        p.aime_mode("Aime", &mut cfg.cabinet.aime);
        p.controller_mode("Controller", &mut cfg.cabinet.controller);
        p.opt_nonempty_string("ChuniIo32", &mut cfg.cabinet.chuniio32);
        p.opt_nonempty_string("ChuniIo64", &mut cfg.cabinet.chuniio64);
        p.vk("TestKey", &mut cfg.cabinet.test_key);
        p.vk("ServiceKey", &mut cfg.cabinet.service_key);
        p.vk("CoinKey", &mut cfg.cabinet.coin_key);
        p.finish();
    }

    if let Some(t) = find_table(root, "Display") {
        let mut p = Parser::new("Display", t, &mut exp, &mut unk, &mut diag);
        p.bool("Windowed", &mut cfg.display.windowed);
        p.bool("Framed", &mut cfg.display.framed);
        p.i32("Monitor", &mut cfg.display.monitor);
        p.bool("ShowFps", &mut cfg.display.show_fps);
        p.bool("DpiAware", &mut cfg.display.dpi_aware);
        p.bool("D3D9Ex", &mut cfg.display.d3d9ex);
        p.bool("NativeHighRes", &mut cfg.display.native_high_res);
        p.bool("ForceSharedAudio", &mut cfg.display.force_shared_audio);
        p.bool("Force2chAudio", &mut cfg.display.force_2ch_audio);
        p.finish();
    }

    if let Some(t) = find_table(root, "Gameplay") {
        let mut p = Parser::new("Gameplay", t, &mut exp, &mut unk, &mut diag);
        p.bool("FreePlay", &mut cfg.gameplay.free_play);
        p.opt_nonempty_string("FreePlayText", &mut cfg.gameplay.free_play_text);
        p.bool("CreditFreeze", &mut cfg.gameplay.credit_freeze);
        p.bool("SkipWarning", &mut cfg.gameplay.skip_warning);
        p.bool("SkipMapAnimation", &mut cfg.gameplay.skip_map_animation);
        p.bool("SkipOutro", &mut cfg.gameplay.skip_outro);
        p.bool("DisableSongTimer", &mut cfg.gameplay.disable_song_timer);
        p.opt_i32("MaxTracks", &mut cfg.gameplay.max_tracks);
        p.bool(
            "UnlockAllDifficulty",
            &mut cfg.gameplay.unlock_all_difficulty,
        );
        p.bool("ImmediateSave", &mut cfg.gameplay.immediate_save);
        p.bool("ResultRetry", &mut cfg.gameplay.result_retry);
        p.opt_nonempty_string("CustomVersion", &mut cfg.gameplay.custom_version);
        p.opt_vk("AutoplayKey", &mut cfg.gameplay.autoplay_key);
        p.opt_vk("RestartSongKey", &mut cfg.gameplay.restart_song_key);
        p.opt_vk("SkipSongKey", &mut cfg.gameplay.skip_song_key);
        p.opt_vk("EndPlayKey", &mut cfg.gameplay.end_play_key);
        p.finish();
    }

    if let Some(t) = find_table(root, "Unlocker") {
        let mut legacy_enable = None;
        let mut chara = None;
        let mut music = None;
        let mut nameplate = None;
        let mut system_voice = None;
        let mut event = None;
        let mut map_icon = None;
        let mut trophy = None;
        {
            let mut p = Parser::new("Unlocker", t, &mut exp, &mut unk, &mut diag);
            // 透明兼容旧版 v2 的 Enable 总开关，不报未知键也不保留到渲染输出
            p.opt_bool("Enable", &mut legacy_enable);
            p.explicit.remove("Unlocker.Enable");
            p.opt_bool("Chara", &mut chara);
            p.opt_bool("Music", &mut music);
            p.opt_bool("NamePlate", &mut nameplate);
            p.opt_bool("SystemVoice", &mut system_voice);
            p.opt_bool("Event", &mut event);
            p.opt_bool("MapIcon", &mut map_icon);
            p.opt_bool("Trophy", &mut trophy);
            p.finish();
        }
        let legacy_defaults = UnlockerConfig::legacy_enabled_defaults();
        let items = [
            (
                "Unlocker.Chara",
                chara,
                &mut cfg.unlocker.chara,
                legacy_defaults.chara,
            ),
            (
                "Unlocker.Music",
                music,
                &mut cfg.unlocker.music,
                legacy_defaults.music,
            ),
            (
                "Unlocker.NamePlate",
                nameplate,
                &mut cfg.unlocker.nameplate,
                legacy_defaults.nameplate,
            ),
            (
                "Unlocker.SystemVoice",
                system_voice,
                &mut cfg.unlocker.system_voice,
                legacy_defaults.system_voice,
            ),
            (
                "Unlocker.Event",
                event,
                &mut cfg.unlocker.event,
                legacy_defaults.event,
            ),
            (
                "Unlocker.MapIcon",
                map_icon,
                &mut cfg.unlocker.map_icon,
                legacy_defaults.map_icon,
            ),
            (
                "Unlocker.Trophy",
                trophy,
                &mut cfg.unlocker.trophy,
                legacy_defaults.trophy,
            ),
        ];
        match legacy_enable {
            Some(true) => {
                for (path, parsed, dst, legacy_def) in items {
                    let val = parsed.unwrap_or(legacy_def);
                    *dst = val;
                    exp.set(path, val);
                }
            }
            Some(false) => {
                for (path, _, dst, _) in items {
                    *dst = false;
                    exp.remove(path);
                }
            }
            None => {
                for (_, parsed, dst, _) in items {
                    if let Some(val) = parsed {
                        *dst = val;
                    }
                }
            }
        }
    }

    if let Some(t) = find_table(root, "Advanced") {
        {
            let mut p = Parser::new("Advanced", t, &mut exp, &mut unk, &mut diag);
            p.allow_subtables(&["Dns", "Keychip", "Amdaemon", "Platform", "Hardware", "Keys"]);
            p.bool("EnableConsole", &mut cfg.advanced.enable_console);
            p.bool("HideAmdaemonWindow", &mut cfg.advanced.hide_amdaemon_window);
            p.bool("EnableCrashHandler", &mut cfg.advanced.enable_crash_handler);
            p.bool("NetLog", &mut cfg.advanced.net_log);
            p.bool("DisableEncryption", &mut cfg.advanced.disable_encryption);
            p.bool("DisableTls", &mut cfg.advanced.disable_tls);
            p.bool("Bypass1080p", &mut cfg.advanced.bypass_1080p);
            p.bool("Bypass120hz", &mut cfg.advanced.bypass_120hz);
            p.bool("BypassAppUser", &mut cfg.advanced.bypass_appuser);
            p.bool("SkipDnsLanDwell", &mut cfg.advanced.skip_dns_lan_dwell);
            p.bool("SkipVersionCheck", &mut cfg.advanced.skip_version_check);
            p.bool("FontFallback", &mut cfg.advanced.font_fallback);
            p.bool("Vfs", &mut cfg.advanced.vfs);
            p.bool("Pcbid", &mut cfg.advanced.pcbid);
            p.bool("AmVideo", &mut cfg.advanced.amvideo);
            p.bool("Dvd", &mut cfg.advanced.dvd);
            p.bool("Epay", &mut cfg.advanced.epay);
            p.bool("Clock", &mut cfg.advanced.clock);
            p.bool("Misc", &mut cfg.advanced.misc);
            p.bool("NetEnv", &mut cfg.advanced.net_env);
            p.opt_nonempty_string("Amfs", &mut cfg.advanced.amfs);
            p.opt_nonempty_string("Appdata", &mut cfg.advanced.appdata);
            p.opt_nonempty_string("Option", &mut cfg.advanced.option);
            p.string("PcbidSerial", &mut cfg.advanced.pcbid_serial);
            p.opt_i8("MapSelectTimer", &mut cfg.advanced.map_select_timer);
            p.opt_i8("TicketSelectTimer", &mut cfg.advanced.ticket_select_timer);
            p.opt_i8("CourseSelectTimer", &mut cfg.advanced.course_select_timer);
            p.opt_bool("Io4", &mut cfg.advanced.io4);
            p.opt_bool("Slider", &mut cfg.advanced.slider);
            p.opt_bool("Led15093", &mut cfg.advanced.led15093);
            p.opt_bool("Vfd", &mut cfg.advanced.vfd);
            p.opt_bool("LedOutput", &mut cfg.advanced.led_output);
            p.finish();
        }

        if let Some(sub) = find_table(t, "Dns") {
            let mut p = Parser::new("Advanced.Dns", sub, &mut exp, &mut unk, &mut diag);
            p.bool("Enable", &mut cfg.advanced.dns.enable);
            p.string("Router", &mut cfg.advanced.dns.router);
            p.string("Startup", &mut cfg.advanced.dns.startup);
            p.string("Billing", &mut cfg.advanced.dns.billing);
            p.string("Title", &mut cfg.advanced.dns.title);
            p.bool("ReplaceHost", &mut cfg.advanced.dns.replace_host);
            p.u16("StartupPort", &mut cfg.advanced.dns.startup_port);
            p.u16("BillingPort", &mut cfg.advanced.dns.billing_port);
            p.u16("AimedbPort", &mut cfg.advanced.dns.aimedb_port);
            p.finish();
        }

        if let Some(sub) = find_table(t, "Keychip") {
            let mut p = Parser::new("Advanced.Keychip", sub, &mut exp, &mut unk, &mut diag);
            p.bool("Enable", &mut cfg.advanced.keychip.enable);
            p.string("PlatformId", &mut cfg.advanced.keychip.platform_id);
            p.u32("Region", &mut cfg.advanced.keychip.region);
            p.u32("BillingType", &mut cfg.advanced.keychip.billing_type);
            p.u32("SystemFlag", &mut cfg.advanced.keychip.system_flag);
            p.string("Subnet", &mut cfg.advanced.keychip.subnet);
            p.string("BillingCa", &mut cfg.advanced.keychip.billing_ca);
            p.string("BillingPub", &mut cfg.advanced.keychip.billing_pub);
            p.finish();
        }

        if let Some(sub) = find_table(t, "Amdaemon") {
            let mut p = Parser::new("Advanced.Amdaemon", sub, &mut exp, &mut unk, &mut diag);
            p.bool("Enable", &mut cfg.advanced.amdaemon.enable);
            p.string("Executable", &mut cfg.advanced.amdaemon.executable);
            p.bool(
                "TerminateOnExit",
                &mut cfg.advanced.amdaemon.terminate_on_exit,
            );
            p.bool(
                "AppendConfigArgs",
                &mut cfg.advanced.amdaemon.append_config_args,
            );
            p.string_vec("ConfigFiles", &mut cfg.advanced.amdaemon.config_files);
            p.finish();
        }

        if let Some(sub) = find_table(t, "Platform") {
            let mut p = Parser::new("Advanced.Platform", sub, &mut exp, &mut unk, &mut diag);
            p.bool(
                "AllowAmfsDownloads",
                &mut cfg.advanced.platform.allow_amfs_downloads,
            );
            p.string("ClockTimezone", &mut cfg.advanced.platform.clock_timezone);
            p.i64("ClockTimewarp", &mut cfg.advanced.platform.clock_timewarp);
            p.bool("ClockWriteable", &mut cfg.advanced.platform.clock_writeable);
            p.bool(
                "MiscAllowReboot",
                &mut cfg.advanced.platform.misc_allow_reboot,
            );
            p.bool(
                "MiscAllowMasterKeyWrite",
                &mut cfg.advanced.platform.misc_allow_master_key_write,
            );
            p.string(
                "MiscNextProcess",
                &mut cfg.advanced.platform.misc_next_process,
            );
            p.bool("EpayHook", &mut cfg.advanced.platform.epay_hook);
            p.bool(
                "OpenSslForceLegacySha",
                &mut cfg.advanced.platform.openssl_force_legacy_sha,
            );
            p.u32(
                "NetEnvAddrSuffix",
                &mut cfg.advanced.platform.net_env_addr_suffix,
            );
            p.u32(
                "NetEnvRouterSuffix",
                &mut cfg.advanced.platform.net_env_router_suffix,
            );
            p.string("NetEnvMacAddr", &mut cfg.advanced.platform.net_env_mac_addr);
            p.string(
                "NetEnvBroadcast",
                &mut cfg.advanced.platform.net_env_broadcast,
            );
            p.bool("HookPlatform", &mut cfg.advanced.platform.hook_platform);
            p.bool(
                "HookPlatformModules",
                &mut cfg.advanced.platform.hook_platform_modules,
            );
            p.bool("HookIoHook", &mut cfg.advanced.platform.hook_iohook);
            p.bool("HookDevices", &mut cfg.advanced.platform.hook_devices);
            p.finish();
        }

        if let Some(sub) = find_table(t, "Hardware") {
            let mut p = Parser::new("Advanced.Hardware", sub, &mut exp, &mut unk, &mut diag);
            p.bool("Io4Foreground", &mut cfg.advanced.hardware.io4_foreground);
            p.u32("AimeCvtPort", &mut cfg.advanced.hardware.aime_cvt_port);
            p.u32("AimeSpPort", &mut cfg.advanced.hardware.aime_sp_port);
            p.bool("AimeHighBaud", &mut cfg.advanced.hardware.aime_high_baud);
            p.string("AimePath", &mut cfg.advanced.hardware.aime_path);
            p.string("FelicaPath", &mut cfg.advanced.hardware.felica_path);
            p.string("AuthdataPath", &mut cfg.advanced.hardware.authdata_path);
            p.bool("AimeGen", &mut cfg.advanced.hardware.aime_gen);
            p.bool("FelicaGen", &mut cfg.advanced.hardware.felica_gen);
            p.vk("AimeScanKey", &mut cfg.advanced.hardware.aime_scan_key);
            p.u8(
                "AimeGenVersion",
                &mut cfg.advanced.hardware.aime_gen_version,
            );
            p.u8("AimeProxyFlag", &mut cfg.advanced.hardware.aime_proxy_flag);
            p.u32("LedPort0", &mut cfg.advanced.hardware.led_port0);
            p.u32("LedPort1", &mut cfg.advanced.hardware.led_port1);
            p.string(
                "LedBoardNumber",
                &mut cfg.advanced.hardware.led_board_number,
            );
            p.string("LedChipNumber", &mut cfg.advanced.hardware.led_chip_number);
            p.string(
                "LedBootChipNumber",
                &mut cfg.advanced.hardware.led_boot_chip_number,
            );
            p.u8("LedFwVer", &mut cfg.advanced.hardware.led_fw_ver);
            p.u16("LedFwSum", &mut cfg.advanced.hardware.led_fw_sum);
            p.bool("LedHighBaud", &mut cfg.advanced.hardware.led_high_baud);
            p.u32("VfdPort", &mut cfg.advanced.hardware.vfd_port);
            p.bool(
                "VfdUtfConversion",
                &mut cfg.advanced.hardware.vfd_utf_conversion,
            );
            p.bool("LedCabPipe", &mut cfg.advanced.hardware.led_cab_pipe);
            p.bool("LedCabSerial", &mut cfg.advanced.hardware.led_cab_serial);
            p.bool(
                "LedControllerPipe",
                &mut cfg.advanced.hardware.led_controller_pipe,
            );
            p.bool(
                "LedControllerSerial",
                &mut cfg.advanced.hardware.led_controller_serial,
            );
            p.bool(
                "LedControllerOpenithm",
                &mut cfg.advanced.hardware.led_controller_openithm,
            );
            p.string("LedSerialPort", &mut cfg.advanced.hardware.led_serial_port);
            p.u32("LedSerialBaud", &mut cfg.advanced.hardware.led_serial_baud);
            p.finish();
        }

        if let Some(sub) = find_table(t, "Keys") {
            let mut p = Parser::new("Advanced.Keys", sub, &mut exp, &mut unk, &mut diag);
            p.vk("Ir", &mut cfg.advanced.keys.ir);
            for idx in 0..6 {
                let name = format!("Air{}", idx + 1);
                p.vk(&name, &mut cfg.advanced.keys.air[idx]);
            }
            for idx in 0..32 {
                let name = format!("Cell{}", idx + 1);
                p.vk(&name, &mut cfg.advanced.keys.cells[idx]);
            }
            p.finish();
        }
    }

    (cfg, exp, unk, diag)
}

/// 跨字段与范围校验。
pub(crate) fn validate(cfg: &Config, diagnostics: &mut Vec<ConfigDiagnostic>) {
    if cfg.advanced.keychip.enable {
        if cfg.server.keychip.trim().is_empty() {
            diagnostics.push(ConfigDiagnostic::error(format!(
                "[Server] Keychip 未填写，请填写 16 位 KeyChip ID（格式：XXXX-YYYYYYYYYYY，例如 {EXAMPLE_KEYCHIP}）"
            )));
        } else if !is_valid_keychip(&cfg.server.keychip) {
            diagnostics.push(ConfigDiagnostic::error(format!(
                "[Server] Keychip = \"{}\" 格式无效，应为 16 位 XXXX-YYYYYYYYYYY（仅限大写字母与数字，例如 {EXAMPLE_KEYCHIP}）",
                cfg.server.keychip
            )));
        }
    }
    if cfg.display.monitor < 0 {
        diagnostics.push(ConfigDiagnostic::error(format!(
            "[Display] Monitor = {} 无效，必须大于或等于 0",
            cfg.display.monitor
        )));
    }
    if let Some(max_tracks) = cfg.gameplay.max_tracks {
        if !(1..=99).contains(&max_tracks) {
            diagnostics.push(ConfigDiagnostic::error(format!(
                "[Gameplay] MaxTracks = {max_tracks} 无效，有效范围为 1~99"
            )));
        }
    }
    if cfg.cabinet.controller == ControllerMode::Split {
        let has_32 = cfg
            .cabinet
            .chuniio32
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let has_64 = cfg
            .cabinet
            .chuniio64
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        if !has_32 || !has_64 {
            diagnostics.push(ConfigDiagnostic::error(
                "[Cabinet] Controller = \"split\" 需要同时填写 ChuniIo32 和 ChuniIo64；若只有一个 DLL 请直接写 Controller = \"<路径>.dll\"".to_owned(),
            ));
        }
    }
    if cfg.advanced.pcbid
        && (cfg.advanced.pcbid_serial.len() != 15 || !cfg.advanced.pcbid_serial.is_ascii())
    {
        diagnostics.push(ConfigDiagnostic::error(format!(
            "[Advanced] PcbidSerial = \"{}\" 无效，必须是恰好 15 位 ASCII 字符",
            cfg.advanced.pcbid_serial
        )));
    }
    if cfg.advanced.hardware.aime_gen_version > 3 {
        diagnostics.push(ConfigDiagnostic::error(format!(
            "[Advanced.Hardware] AimeGenVersion = {} 无效，有效范围为 0~3",
            cfg.advanced.hardware.aime_gen_version
        )));
    }
}

struct Parser<'a> {
    section: &'static str,
    table: &'a toml::Table,
    seen: Vec<&'static str>,
    dynamic_seen: Vec<String>,
    allowed_subtables: &'static [&'static str],
    explicit: &'a mut ExplicitFlags,
    unknown: &'a mut UnknownEntries,
    diagnostics: &'a mut Vec<ConfigDiagnostic>,
}

fn detect_duplicate_keys(
    table: &toml::Table,
    section: &str,
    diagnostics: &mut Vec<ConfigDiagnostic>,
) {
    let keys: Vec<&str> = table.keys().map(String::as_str).collect();
    for (idx, key) in keys.iter().enumerate() {
        for prev in &keys[..idx] {
            if keys_equal(prev, key) {
                diagnostics.push(ConfigDiagnostic::error(format!(
                    "[{section}] 存在重复的配置键：\"{prev}\" 与 \"{key}\"（忽略大小写与下划线后冲突）"
                )));
                break;
            }
        }
    }
}

impl<'a> Parser<'a> {
    fn new(
        section: &'static str,
        table: &'a toml::Table,
        explicit: &'a mut ExplicitFlags,
        unknown: &'a mut UnknownEntries,
        diagnostics: &'a mut Vec<ConfigDiagnostic>,
    ) -> Self {
        detect_duplicate_keys(table, section, diagnostics);
        Self {
            section,
            table,
            seen: Vec::new(),
            dynamic_seen: Vec::new(),
            allowed_subtables: &[],
            explicit,
            unknown,
            diagnostics,
        }
    }

    fn allow_subtables(&mut self, names: &'static [&'static str]) {
        self.allowed_subtables = names;
    }

    fn get(&mut self, key: &str) -> Option<&'a toml::Value> {
        self.dynamic_seen.push(key.to_owned());
        let found = find_key(self.table, key)?;
        self.explicit.mark(format!("{}.{key}", self.section));
        Some(found)
    }

    fn bool(&mut self, key: &'static str, target: &mut bool) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        match value.as_bool() {
            Some(parsed) => *target = parsed,
            None => self.type_error(key, "布尔值 (true/false)"),
        }
    }

    fn opt_bool(&mut self, key: &'static str, target: &mut Option<bool>) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        match value.as_bool() {
            Some(parsed) => *target = Some(parsed),
            None => self.type_error(key, "布尔值 (true/false)"),
        }
    }

    fn string(&mut self, key: &'static str, target: &mut String) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        match value.as_str() {
            Some(parsed) => *target = parsed.to_owned(),
            None => self.type_error(key, "字符串"),
        }
    }

    fn opt_nonempty_string(&mut self, key: &'static str, target: &mut Option<String>) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        match value.as_str() {
            Some(parsed) => {
                let trimmed = parsed.trim();
                if trimmed.is_empty() {
                    *target = None;
                } else {
                    self.explicit.mark(format!("{}.{key}", self.section));
                    *target = Some(parsed.to_owned());
                }
            }
            None => self.type_error(key, "字符串"),
        }
    }

    fn string_vec(&mut self, key: &'static str, target: &mut Vec<String>) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        let Some(items) = value.as_array() else {
            self.type_error(key, "字符串数组");
            return;
        };
        let mut parsed = Vec::with_capacity(items.len());
        for item in items {
            match item.as_str() {
                Some(text) => parsed.push(text.to_owned()),
                None => {
                    self.type_error(key, "字符串数组");
                    return;
                }
            }
        }
        *target = parsed;
    }

    fn i32(&mut self, key: &'static str, target: &mut i32) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        match value.as_integer().and_then(|v| i32::try_from(v).ok()) {
            Some(parsed) => *target = parsed,
            None => self.type_error(key, "整数"),
        }
    }

    fn opt_i32(&mut self, key: &'static str, target: &mut Option<i32>) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        match value.as_integer().and_then(|v| i32::try_from(v).ok()) {
            Some(parsed) => *target = Some(parsed),
            None => self.type_error(key, "整数"),
        }
    }

    fn opt_i8(&mut self, key: &'static str, target: &mut Option<i8>) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        match value.as_integer().and_then(|v| i8::try_from(v).ok()) {
            Some(parsed) => *target = Some(parsed),
            None => self.type_error(key, "整数 (-128~127)"),
        }
    }

    fn i64(&mut self, key: &'static str, target: &mut i64) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        match value.as_integer() {
            Some(parsed) => *target = parsed,
            None => self.type_error(key, "整数"),
        }
    }

    fn u8(&mut self, key: &'static str, target: &mut u8) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        match value.as_integer().and_then(|v| u8::try_from(v).ok()) {
            Some(parsed) => *target = parsed,
            None => self.type_error(key, "整数 (0~255)"),
        }
    }

    fn u16(&mut self, key: &'static str, target: &mut u16) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        match value.as_integer().and_then(|v| u16::try_from(v).ok()) {
            Some(parsed) => *target = parsed,
            None => self.type_error(key, "整数 (0~65535)"),
        }
    }

    fn u32(&mut self, key: &'static str, target: &mut u32) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        match value.as_integer().and_then(|v| u32::try_from(v).ok()) {
            Some(parsed) => *target = parsed,
            None => self.type_error(key, "非负整数"),
        }
    }

    fn vk(&mut self, key: &str, target: &mut VirtualKey) {
        let Some(value) = self.get(key) else {
            return;
        };
        match VirtualKey::parse_value(value) {
            Some(parsed) => *target = parsed,
            None => self.type_error(key, "键名（如 \"Home\"、\"F1\"）或虚拟键码（如 \"0x70\"）"),
        }
    }

    fn opt_vk(&mut self, key: &'static str, target: &mut Option<VirtualKey>) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        if let Some(text) = value.as_str() {
            if text.trim().is_empty() {
                *target = None;
                return;
            }
        }
        match VirtualKey::parse_value(value) {
            Some(parsed) => *target = Some(parsed),
            None => self.type_error(key, "键名（如 \"Home\"、\"F5\"）或虚拟键码（如 \"0x24\"）"),
        }
    }

    fn cabinet_mode(&mut self, key: &'static str, target: &mut CabinetMode) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        match value.as_str().and_then(CabinetMode::parse_str) {
            Some(parsed) => *target = parsed,
            None => self.type_error(key, "\"SP\" 或 \"CVT\""),
        }
    }

    fn aime_mode(&mut self, key: &'static str, target: &mut AimeMode) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        let Some(text) = value.as_str() else {
            self.type_error(
                key,
                "字符串 (\"com\" / \"com<数字>\" / \"file\" / \"*.txt\" / \"*.dll\")",
            );
            return;
        };
        match AimeMode::parse_str(text) {
            Ok(parsed) => *target = parsed,
            Err(message) => self.diagnostics.push(ConfigDiagnostic::error(format!(
                "[{}] {message}",
                self.section
            ))),
        }
    }

    fn controller_mode(&mut self, key: &'static str, target: &mut ControllerMode) {
        self.seen.push(key);
        let Some(value) = find_key(self.table, key) else {
            return;
        };
        self.explicit.mark(format!("{}.{key}", self.section));
        let Some(text) = value.as_str() else {
            self.type_error(
                key,
                "字符串 (\"keyboard\" / \"native\" / \"split\" / \"*.dll\")",
            );
            return;
        };
        match ControllerMode::parse_str(text) {
            Ok(parsed) => *target = parsed,
            Err(message) => self.diagnostics.push(ConfigDiagnostic::error(format!(
                "[{}] {message}",
                self.section
            ))),
        }
    }

    fn type_error(&mut self, key: &str, expected: &str) {
        self.diagnostics.push(ConfigDiagnostic::error(format!(
            "[{}] {key} 类型或格式无效，期望：{expected}",
            self.section
        )));
    }

    fn finish(self) {
        for (raw_key, raw_value) in self.table {
            if self.seen.iter().any(|known| keys_equal(raw_key, known))
                || self
                    .dynamic_seen
                    .iter()
                    .any(|known| keys_equal(raw_key, known))
            {
                continue;
            }
            if raw_value.is_table()
                && self
                    .allowed_subtables
                    .iter()
                    .any(|sub| keys_equal(raw_key, sub))
            {
                continue;
            }
            self.diagnostics.push(ConfigDiagnostic::warning(format!(
                "未识别的配置项 [{}] {raw_key}，已作为注释保留",
                self.section
            )));
            self.unknown
                .sections
                .entry(self.section.to_owned())
                .or_default()
                .push((raw_key.clone(), raw_value.clone()));
        }
    }
}
