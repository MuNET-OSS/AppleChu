//! 从 `segatools.ini` 差量迁移到 AppleChu v2 配置。
//!
//! 遵循与 v1 → v2 相同的原则：
//! - 能由 v2 默认值或 `Cabinet.Controller` / `Cabinet.Mode` 自动推导出的值不写入非注释项
//! - 兼容 segatools 新旧写法（如 `[system]`/`[gpio]`、`[io3]`/`[io4]`、`portNo1`/`port0`、`nextProcessFilePath`/`path`）
//! - `[dns]` 未写 `aimedb` 时保持留空，运行时自动跟随 `Server.Default`

use std::collections::HashMap;

use crate::schema::{Config, ConfigDiagnostic, ExplicitFlags, UnknownEntries, DEFAULT_AIME_PATH};
use crate::types::{AimeMode, CabinetMode, ControllerMode, VirtualKey};

pub const SEGATOOLS_FILENAME: &str = "segatools.ini";

#[derive(Default)]
struct IniDoc {
    sections: HashMap<String, HashMap<String, String>>,
}

impl IniDoc {
    fn parse(source: &str) -> Self {
        let mut doc = Self::default();
        let cleaned = source.strip_prefix('\u{feff}').unwrap_or(source);
        let mut current: Option<String> = None;

        for raw_line in cleaned.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix('[') {
                if let Some(end) = rest.find(']') {
                    let name = rest[..end].trim().to_ascii_lowercase();
                    if !name.is_empty() {
                        current = Some(name);
                    }
                    continue;
                }
            }
            let Some(section) = current.as_deref() else {
                continue;
            };
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            if key.is_empty() {
                continue;
            }
            let mut val = value.trim();
            // 仅去除首尾成对双引号，不截断行内分号（路径等值可能包含分号）
            if val.len() >= 2 && val.starts_with('"') && val.ends_with('"') {
                val = &val[1..val.len() - 1];
            }
            doc.sections
                .entry(section.to_owned())
                .or_default()
                .insert(key, val.to_owned());
        }

        doc
    }

    fn section(&self, name: &str) -> Option<&HashMap<String, String>> {
        self.sections.get(&name.to_ascii_lowercase())
    }

    fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.section(section)?
            .get(&key.to_ascii_lowercase())
            .map(String::as_str)
    }

    fn get_nonempty(&self, section: &str, key: &str) -> Option<&str> {
        let value = self.get(section, key)?.trim();
        (!value.is_empty()).then_some(value)
    }

    fn get_bool(&self, section: &str, key: &str) -> Option<bool> {
        parse_ini_bool(self.get(section, key)?)
    }

    fn get_i32(&self, section: &str, key: &str) -> Option<i32> {
        parse_ini_i64(self.get(section, key)?).and_then(|v| i32::try_from(v).ok())
    }

    fn get_i64(&self, section: &str, key: &str) -> Option<i64> {
        parse_ini_i64(self.get(section, key)?)
    }

    fn get_u8(&self, section: &str, key: &str) -> Option<u8> {
        parse_ini_u64(self.get(section, key)?).and_then(|v| u8::try_from(v).ok())
    }

    fn get_u16(&self, section: &str, key: &str) -> Option<u16> {
        parse_ini_u64(self.get(section, key)?).and_then(|v| u16::try_from(v).ok())
    }

    fn get_u32(&self, section: &str, key: &str) -> Option<u32> {
        parse_ini_u64(self.get(section, key)?).and_then(|v| u32::try_from(v).ok())
    }

    fn get_vk(&self, section: &str, key: &str) -> Option<VirtualKey> {
        let raw = self.get(section, key)?.trim();
        if raw.is_empty() {
            return None;
        }
        if let Some(num) = parse_ini_u64(raw) {
            return u8::try_from(num).ok().map(VirtualKey::new);
        }
        VirtualKey::parse_str(raw)
    }

    fn section_enabled(&self, section: &str, default_on: bool) -> bool {
        self.get_bool(section, "enable").unwrap_or(default_on)
    }
}

pub fn migrate_segatools_ini(
    source: &str,
) -> (Config, ExplicitFlags, UnknownEntries, Vec<ConfigDiagnostic>) {
    let ini = IniDoc::parse(source);
    let mut cfg = Config::default();
    let mut exp = ExplicitFlags::default();
    let unk = UnknownEntries::default();
    let mut diag = Vec::new();
    let default = Config::default();

    // 基础常显字段始终标记
    exp.mark("Server.Default");
    exp.mark("Server.Keychip");
    exp.mark("Cabinet.Aime");
    exp.mark("Cabinet.Controller");

    // ------------------------------------------------------------------
    // [dns]
    // ------------------------------------------------------------------
    if ini.section("dns").is_some() {
        let enabled = ini.section_enabled("dns", true);
        if !enabled {
            cfg.advanced.dns.enable = false;
            exp.mark("Advanced.Dns.Enable");
        } else {
            if let Some(host) = ini.get_nonempty("dns", "default") {
                cfg.server.default = host.to_owned();
            }
            // 未写 aimedb 时保持留空，运行时自动跟随 Server.Default
            if let Some(aimedb) = ini.get_nonempty("dns", "aimedb") {
                if !aimedb.eq_ignore_ascii_case(&cfg.server.default) {
                    cfg.server.aimedb = Some(aimedb.to_owned());
                    exp.mark("Server.Aimedb");
                }
            }
            for (key, target, path) in [
                (
                    "router",
                    &mut cfg.advanced.dns.router,
                    "Advanced.Dns.Router",
                ),
                (
                    "startup",
                    &mut cfg.advanced.dns.startup,
                    "Advanced.Dns.Startup",
                ),
                (
                    "billing",
                    &mut cfg.advanced.dns.billing,
                    "Advanced.Dns.Billing",
                ),
            ] {
                if let Some(host) = ini.get_nonempty("dns", key) {
                    if !host.eq_ignore_ascii_case(&cfg.server.default) {
                        *target = host.to_owned();
                        exp.mark(path);
                    }
                }
            }
            if let Some(title) = ini.get_nonempty("dns", "title") {
                if !title.eq_ignore_ascii_case("title")
                    && !title.eq_ignore_ascii_case(&cfg.server.default)
                {
                    cfg.advanced.dns.title = title.to_owned();
                    exp.mark("Advanced.Dns.Title");
                }
            }
            if let Some(v) = ini.get_bool("dns", "replaceHost") {
                set_if_diff(
                    &mut cfg.advanced.dns.replace_host,
                    v,
                    default.advanced.dns.replace_host,
                    &mut exp,
                    "Advanced.Dns.ReplaceHost",
                );
            }
            for (key, target, path) in [
                (
                    "startupPort",
                    &mut cfg.advanced.dns.startup_port,
                    "Advanced.Dns.StartupPort",
                ),
                (
                    "billingPort",
                    &mut cfg.advanced.dns.billing_port,
                    "Advanced.Dns.BillingPort",
                ),
                (
                    "aimedbPort",
                    &mut cfg.advanced.dns.aimedb_port,
                    "Advanced.Dns.AimedbPort",
                ),
            ] {
                if let Some(port) = ini.get_u16("dns", key) {
                    if port > 0 {
                        *target = port;
                        exp.mark(path);
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // [keychip]
    // ------------------------------------------------------------------
    if ini.section("keychip").is_some() {
        let enabled = ini.section_enabled("keychip", true);
        if !enabled {
            cfg.advanced.keychip.enable = false;
            exp.mark("Advanced.Keychip.Enable");
        } else {
            if let Some(id) = ini.get_nonempty("keychip", "id") {
                cfg.server.keychip = id.to_owned();
            }
            if let Some(v) = ini.get_nonempty("keychip", "gameId") {
                set_str_if_diff(
                    &mut cfg.server.game_id,
                    v,
                    &default.server.game_id,
                    &mut exp,
                    "Server.GameId",
                );
            }
            if let Some(v) = ini.get_nonempty("keychip", "platformId") {
                set_str_if_diff(
                    &mut cfg.advanced.keychip.platform_id,
                    v,
                    &default.advanced.keychip.platform_id,
                    &mut exp,
                    "Advanced.Keychip.PlatformId",
                );
            }
            if let Some(v) = ini.get_u32("keychip", "region") {
                set_if_diff(
                    &mut cfg.advanced.keychip.region,
                    v,
                    default.advanced.keychip.region,
                    &mut exp,
                    "Advanced.Keychip.Region",
                );
            }
            if let Some(v) = ini.get_u32("keychip", "billingType") {
                set_if_diff(
                    &mut cfg.advanced.keychip.billing_type,
                    v,
                    default.advanced.keychip.billing_type,
                    &mut exp,
                    "Advanced.Keychip.BillingType",
                );
            }
            if let Some(v) = ini.get_u32("keychip", "systemFlag") {
                set_if_diff(
                    &mut cfg.advanced.keychip.system_flag,
                    v,
                    default.advanced.keychip.system_flag,
                    &mut exp,
                    "Advanced.Keychip.SystemFlag",
                );
            }
            if let Some(v) = ini.get_nonempty("keychip", "subnet") {
                set_str_if_diff(
                    &mut cfg.advanced.keychip.subnet,
                    v,
                    &default.advanced.keychip.subnet,
                    &mut exp,
                    "Advanced.Keychip.Subnet",
                );
            }
            if let Some(v) = ini.get_nonempty("keychip", "billingCa") {
                set_path_if_diff(
                    &mut cfg.advanced.keychip.billing_ca,
                    v,
                    &default.advanced.keychip.billing_ca,
                    &mut exp,
                    "Advanced.Keychip.BillingCa",
                );
            }
            if let Some(v) = ini.get_nonempty("keychip", "billingPub") {
                set_path_if_diff(
                    &mut cfg.advanced.keychip.billing_pub,
                    v,
                    &default.advanced.keychip.billing_pub,
                    &mut exp,
                    "Advanced.Keychip.BillingPub",
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // [system]（优先）或旧版 [gpio]
    // ------------------------------------------------------------------
    let sys_section = if ini.section("system").is_some() {
        Some("system")
    } else if ini.section("gpio").is_some() {
        Some("gpio")
    } else {
        None
    };
    if let Some(sec) = sys_section {
        if ini.section_enabled(sec, true) {
            if let Some(freeplay) = ini.get_bool(sec, "freeplay") {
                set_if_diff(
                    &mut cfg.gameplay.free_play,
                    freeplay,
                    default.gameplay.free_play,
                    &mut exp,
                    "Gameplay.FreePlay",
                );
            }
            if let Some(dipsw1) = ini.get_bool(sec, "dipsw1") {
                set_if_diff(
                    &mut cfg.cabinet.lan_slave,
                    !dipsw1,
                    default.cabinet.lan_slave,
                    &mut exp,
                    "Cabinet.LanSlave",
                );
            }
            let dipsw3 = ini.get_bool(sec, "dipsw3");
            let dipsw2 = ini.get_bool(sec, "dipsw2");
            let is_cvt = match (dipsw3, dipsw2) {
                (Some(d3), _) => d3,
                (None, Some(d2)) => d2,
                (None, None) => false,
            };
            let mode = if is_cvt {
                CabinetMode::Cvt
            } else {
                CabinetMode::Sp
            };
            set_if_diff(
                &mut cfg.cabinet.mode,
                mode,
                default.cabinet.mode,
                &mut exp,
                "Cabinet.Mode",
            );
        }
    }

    // ------------------------------------------------------------------
    // [vfs] 串口重定向检测（用于推导 Aime = "com<M>"）
    // ------------------------------------------------------------------
    let aime_port_no = ini.get_u32("aime", "portNo").unwrap_or(0);
    let expected_aime_port = if aime_port_no != 0 { aime_port_no } else { 4 };
    let aime_com_redirect = if ini.section_enabled("vfs", true) {
        find_com_redirect(&ini, expected_aime_port)
    } else {
        None
    };

    // ------------------------------------------------------------------
    // [aime] + [aimeio]
    // ------------------------------------------------------------------
    let aime_enabled = ini.section_enabled("aime", true);
    if !aime_enabled {
        cfg.cabinet.aime = match aime_com_redirect {
            Some(port) => AimeMode::ComRedirect(port),
            None => AimeMode::Com,
        };
    } else {
        let aime_dll = ini
            .get_nonempty("aimeio", "path")
            .or_else(|| ini.get_nonempty("aimeio", "path64"))
            .or_else(|| ini.get_nonempty("aimeio", "path32"));
        if let Some(dll) = aime_dll {
            cfg.cabinet.aime = AimeMode::Dll(dll.to_owned());
        } else if let Some(path) = ini.get_nonempty("aime", "aimePath") {
            if same_path_literal(path, DEFAULT_AIME_PATH) {
                cfg.cabinet.aime = AimeMode::File(None);
            } else {
                cfg.cabinet.aime = AimeMode::File(Some(path.to_owned()));
            }
        } else {
            cfg.cabinet.aime = AimeMode::File(None);
        }

        let h = &mut cfg.advanced.hardware;
        let dh = &default.advanced.hardware;
        if aime_port_no != 0 {
            if cfg.cabinet.mode.is_sp() {
                set_if_diff(
                    &mut h.aime_sp_port,
                    aime_port_no,
                    dh.aime_sp_port,
                    &mut exp,
                    "Advanced.Hardware.AimeSpPort",
                );
            } else {
                set_if_diff(
                    &mut h.aime_cvt_port,
                    aime_port_no,
                    dh.aime_cvt_port,
                    &mut exp,
                    "Advanced.Hardware.AimeCvtPort",
                );
            }
        }
        if let Some(v) = ini.get_bool("aime", "highBaud") {
            set_if_diff(
                &mut h.aime_high_baud,
                v,
                dh.aime_high_baud,
                &mut exp,
                "Advanced.Hardware.AimeHighBaud",
            );
        }
        if let Some(v) = ini.get_nonempty("aime", "felicaPath") {
            set_path_if_diff(
                &mut h.felica_path,
                v,
                &dh.felica_path,
                &mut exp,
                "Advanced.Hardware.FelicaPath",
            );
        }
        if let Some(v) = ini.get_nonempty("aime", "authdataPath") {
            set_path_if_diff(
                &mut h.authdata_path,
                v,
                &dh.authdata_path,
                &mut exp,
                "Advanced.Hardware.AuthdataPath",
            );
        }
        if let Some(v) = ini.get_bool("aime", "aimeGen") {
            set_if_diff(
                &mut h.aime_gen,
                v,
                dh.aime_gen,
                &mut exp,
                "Advanced.Hardware.AimeGen",
            );
        }
        if let Some(v) = ini.get_bool("aime", "felicaGen") {
            set_if_diff(
                &mut h.felica_gen,
                v,
                dh.felica_gen,
                &mut exp,
                "Advanced.Hardware.FelicaGen",
            );
        }
        if let Some(v) = ini.get_vk("aime", "scan") {
            set_if_diff(
                &mut h.aime_scan_key,
                v,
                dh.aime_scan_key,
                &mut exp,
                "Advanced.Hardware.AimeScanKey",
            );
        }
        if let Some(v) = ini.get_u8("aime", "gen") {
            set_if_diff(
                &mut h.aime_gen_version,
                v,
                dh.aime_gen_version,
                &mut exp,
                "Advanced.Hardware.AimeGenVersion",
            );
        }
        if let Some(v) = ini.get_u8("aime", "proxyFlag") {
            set_if_diff(
                &mut h.aime_proxy_flag,
                v,
                dh.aime_proxy_flag,
                &mut exp,
                "Advanced.Hardware.AimeProxyFlag",
            );
        }
    }

    // ------------------------------------------------------------------
    // [chuniio] + [io4] / [slider] / [led15093] / [vfd] / [led]
    // ------------------------------------------------------------------
    let path_single = ini.get_nonempty("chuniio", "path");
    let path_32 = ini.get_nonempty("chuniio", "path32");
    let path_64 = ini.get_nonempty("chuniio", "path64");

    let io4_explicit = ini.get_bool("io4", "enable");
    let slider_explicit = ini.get_bool("slider", "enable");
    let led15093_explicit = ini.get_bool("led15093", "enable");
    let vfd_explicit = ini.get_bool("vfd", "enable");

    let io4_on = io4_explicit.unwrap_or(true);
    let slider_on = slider_explicit.unwrap_or(true);

    if let Some(p) = path_single {
        cfg.cabinet.controller = ControllerMode::Dll(p.to_owned());
    } else if path_32.is_some() && path_64.is_some() {
        cfg.cabinet.controller = ControllerMode::Split;
        if let Some(p) = path_32 {
            cfg.cabinet.chuniio32 = Some(p.to_owned());
            exp.mark("Cabinet.ChuniIo32");
        }
        if let Some(p) = path_64 {
            cfg.cabinet.chuniio64 = Some(p.to_owned());
            exp.mark("Cabinet.ChuniIo64");
        }
    } else if let Some(p) = path_32 {
        cfg.cabinet.controller = ControllerMode::Dll(p.to_owned());
    } else if let Some(p) = path_64 {
        cfg.cabinet.controller = ControllerMode::Split;
        cfg.cabinet.chuniio64 = Some(p.to_owned());
        exp.mark("Cabinet.ChuniIo64");
    } else if !io4_on && !slider_on {
        cfg.cabinet.controller = ControllerMode::Native;
    } else {
        cfg.cabinet.controller = ControllerMode::Keyboard;
    }

    // 仅当原文件显式写出开关且与自动推导结果不同时，才写入 [Advanced]
    if let Some(on) = io4_explicit {
        if on != cfg.effective_io4() {
            cfg.advanced.io4 = Some(on);
            exp.mark("Advanced.Io4");
        }
    }
    if let Some(on) = slider_explicit {
        if on != cfg.effective_slider() {
            cfg.advanced.slider = Some(on);
            exp.mark("Advanced.Slider");
        }
    }
    if let Some(on) = led15093_explicit {
        if on != cfg.effective_led15093() {
            cfg.advanced.led15093 = Some(on);
            exp.mark("Advanced.Led15093");
        }
    }
    if let Some(on) = vfd_explicit {
        if cfg.cabinet.mode.is_sp() && on != cfg.effective_vfd() {
            cfg.advanced.vfd = Some(on);
            exp.mark("Advanced.Vfd");
        }
    }

    if io4_on {
        if let Some(v) = ini.get_bool("io4", "foreground") {
            set_if_diff(
                &mut cfg.advanced.hardware.io4_foreground,
                v,
                default.advanced.hardware.io4_foreground,
                &mut exp,
                "Advanced.Hardware.Io4Foreground",
            );
        }
    }

    if led15093_explicit.unwrap_or(true) {
        let h = &mut cfg.advanced.hardware;
        let dh = &default.advanced.hardware;
        if let Some(v) = ini
            .get_u32("led15093", "portNo1")
            .or_else(|| ini.get_u32("led15093", "port0"))
        {
            set_if_diff(
                &mut h.led_port0,
                v,
                dh.led_port0,
                &mut exp,
                "Advanced.Hardware.LedPort0",
            );
        }
        if let Some(v) = ini
            .get_u32("led15093", "portNo2")
            .or_else(|| ini.get_u32("led15093", "port1"))
        {
            set_if_diff(
                &mut h.led_port1,
                v,
                dh.led_port1,
                &mut exp,
                "Advanced.Hardware.LedPort1",
            );
        }
        if let Some(v) = ini.get_bool("led15093", "highBaud") {
            set_if_diff(
                &mut h.led_high_baud,
                v,
                dh.led_high_baud,
                &mut exp,
                "Advanced.Hardware.LedHighBaud",
            );
        }
        if let Some(v) = ini.get_u8("led15093", "fwVer") {
            set_if_diff(
                &mut h.led_fw_ver,
                v,
                dh.led_fw_ver,
                &mut exp,
                "Advanced.Hardware.LedFwVer",
            );
        }
        if let Some(v) = ini.get_u16("led15093", "fwSum") {
            set_if_diff(
                &mut h.led_fw_sum,
                v,
                dh.led_fw_sum,
                &mut exp,
                "Advanced.Hardware.LedFwSum",
            );
        }
        for (key, dst, def, path) in [
            (
                "boardNumber",
                &mut h.led_board_number,
                dh.led_board_number.as_str(),
                "Advanced.Hardware.LedBoardNumber",
            ),
            (
                "chipNumber",
                &mut h.led_chip_number,
                dh.led_chip_number.as_str(),
                "Advanced.Hardware.LedChipNumber",
            ),
            (
                "bootChipNumber",
                &mut h.led_boot_chip_number,
                dh.led_boot_chip_number.as_str(),
                "Advanced.Hardware.LedBootChipNumber",
            ),
        ] {
            if let Some(raw) = ini.get_nonempty("led15093", key) {
                if raw.trim() != def.trim() {
                    *dst = raw.to_owned();
                    exp.mark(path);
                }
            }
        }
    }

    if vfd_explicit.unwrap_or(true) {
        let h = &mut cfg.advanced.hardware;
        let dh = &default.advanced.hardware;
        if let Some(v) = ini.get_u32("vfd", "portNo") {
            set_if_diff(
                &mut h.vfd_port,
                v,
                dh.vfd_port,
                &mut exp,
                "Advanced.Hardware.VfdPort",
            );
        }
        if let Some(v) = ini.get_bool("vfd", "utfConversion") {
            set_if_diff(
                &mut h.vfd_utf_conversion,
                v,
                dh.vfd_utf_conversion,
                &mut exp,
                "Advanced.Hardware.VfdUtfConversion",
            );
        }
    }

    if ini.section("led").is_some() {
        let h = &mut cfg.advanced.hardware;
        let dh = &default.advanced.hardware;
        for (key, dst, def, path) in [
            (
                "cabLedOutputPipe",
                &mut h.led_cab_pipe,
                dh.led_cab_pipe,
                "Advanced.Hardware.LedCabPipe",
            ),
            (
                "cabLedOutputSerial",
                &mut h.led_cab_serial,
                dh.led_cab_serial,
                "Advanced.Hardware.LedCabSerial",
            ),
            (
                "controllerLedOutputPipe",
                &mut h.led_controller_pipe,
                dh.led_controller_pipe,
                "Advanced.Hardware.LedControllerPipe",
            ),
            (
                "controllerLedOutputSerial",
                &mut h.led_controller_serial,
                dh.led_controller_serial,
                "Advanced.Hardware.LedControllerSerial",
            ),
            (
                "controllerLedOutputOpeNITHM",
                &mut h.led_controller_openithm,
                dh.led_controller_openithm,
                "Advanced.Hardware.LedControllerOpenithm",
            ),
        ] {
            if let Some(v) = ini.get_bool("led", key) {
                set_if_diff(dst, v, def, &mut exp, path);
            }
        }
        if let Some(raw_port) = ini.get_nonempty("led", "serialPort") {
            let port = raw_port
                .strip_prefix(r"\\.\")
                .or_else(|| raw_port.strip_prefix("//./"))
                .unwrap_or(raw_port);
            if !port.eq_ignore_ascii_case(&dh.led_serial_port) {
                h.led_serial_port = port.to_owned();
                exp.mark("Advanced.Hardware.LedSerialPort");
            }
        }
        if let Some(v) = ini.get_u32("led", "serialBaud") {
            set_if_diff(
                &mut h.led_serial_baud,
                v,
                dh.led_serial_baud,
                &mut exp,
                "Advanced.Hardware.LedSerialBaud",
            );
        }
    }

    // ------------------------------------------------------------------
    // 键位：[io3]（优先）或 [io4]、[ir]、[slider]
    // ------------------------------------------------------------------
    let key_sec = if ini.section("io3").is_some() {
        Some("io3")
    } else if ini.section("io4").is_some() {
        Some("io4")
    } else {
        None
    };
    if let Some(sec) = key_sec {
        if let Some(v) = ini.get_vk(sec, "test") {
            set_if_diff(
                &mut cfg.cabinet.test_key,
                v,
                default.cabinet.test_key,
                &mut exp,
                "Cabinet.TestKey",
            );
        }
        if let Some(v) = ini.get_vk(sec, "service") {
            set_if_diff(
                &mut cfg.cabinet.service_key,
                v,
                default.cabinet.service_key,
                &mut exp,
                "Cabinet.ServiceKey",
            );
        }
        if let Some(v) = ini.get_vk(sec, "coin") {
            set_if_diff(
                &mut cfg.cabinet.coin_key,
                v,
                default.cabinet.coin_key,
                &mut exp,
                "Cabinet.CoinKey",
            );
        }
        if let Some(v) = ini.get_vk(sec, "ir") {
            set_if_diff(
                &mut cfg.advanced.keys.ir,
                v,
                default.advanced.keys.ir,
                &mut exp,
                "Advanced.Keys.Ir",
            );
        }
    }
    if ini.section("ir").is_some() {
        for idx in 0..6 {
            let key = format!("ir{}", idx + 1);
            if let Some(v) = ini.get_vk("ir", &key) {
                set_if_diff(
                    &mut cfg.advanced.keys.air[idx],
                    v,
                    default.advanced.keys.air[idx],
                    &mut exp,
                    &format!("Advanced.Keys.Air{}", idx + 1),
                );
            }
        }
    }
    if slider_on && ini.section("slider").is_some() {
        for idx in 0..32 {
            let key = format!("cell{}", idx + 1);
            if let Some(v) = ini.get_vk("slider", &key) {
                set_if_diff(
                    &mut cfg.advanced.keys.cells[idx],
                    v,
                    default.advanced.keys.cells[idx],
                    &mut exp,
                    &format!("Advanced.Keys.Cell{}", idx + 1),
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // [gfx]
    // ------------------------------------------------------------------
    if ini.section("gfx").is_some() && ini.section_enabled("gfx", true) {
        if let Some(v) = ini.get_bool("gfx", "windowed") {
            set_if_diff(
                &mut cfg.display.windowed,
                v,
                default.display.windowed,
                &mut exp,
                "Display.Windowed",
            );
        }
        if let Some(v) = ini.get_bool("gfx", "framed") {
            set_if_diff(
                &mut cfg.display.framed,
                v,
                default.display.framed,
                &mut exp,
                "Display.Framed",
            );
        }
        if let Some(v) = ini.get_i32("gfx", "monitor") {
            set_if_diff(
                &mut cfg.display.monitor,
                v,
                default.display.monitor,
                &mut exp,
                "Display.Monitor",
            );
        }
        if let Some(v) = ini.get_bool("gfx", "dpiAware") {
            set_if_diff(
                &mut cfg.display.dpi_aware,
                v,
                default.display.dpi_aware,
                &mut exp,
                "Display.DpiAware",
            );
        }
    }

    // ------------------------------------------------------------------
    // [vfs]
    // ------------------------------------------------------------------
    if ini.section("vfs").is_some() {
        let on = ini.section_enabled("vfs", true);
        set_if_diff(
            &mut cfg.advanced.vfs,
            on,
            default.advanced.vfs,
            &mut exp,
            "Advanced.Vfs",
        );
        if on {
            // segatools 模板里 amfs=/appdata=/option= 常为空字符串，此时保留 AppleChu 默认值
            if let Some(v) = ini.get_nonempty("vfs", "amfs") {
                set_opt_path_if_diff(
                    &mut cfg.advanced.amfs,
                    v,
                    crate::DEFAULT_AMFS_DIR,
                    &mut exp,
                    "Advanced.Amfs",
                );
            }
            if let Some(v) = ini.get_nonempty("vfs", "appdata") {
                set_opt_path_if_diff(
                    &mut cfg.advanced.appdata,
                    v,
                    crate::DEFAULT_APPDATA_DIR,
                    &mut exp,
                    "Advanced.Appdata",
                );
            }
            if let Some(v) = ini.get_nonempty("vfs", "option") {
                set_opt_path_if_diff(
                    &mut cfg.advanced.option,
                    v,
                    crate::DEFAULT_OPTION_DIR,
                    &mut exp,
                    "Advanced.Option",
                );
            }
            if let Some(v) = ini.get_bool("vfs", "allowAmfsDownloads") {
                set_if_diff(
                    &mut cfg.advanced.platform.allow_amfs_downloads,
                    v,
                    default.advanced.platform.allow_amfs_downloads,
                    &mut exp,
                    "Advanced.Platform.AllowAmfsDownloads",
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // [pcbid]
    // ------------------------------------------------------------------
    if ini.section("pcbid").is_some() {
        let on = ini.section_enabled("pcbid", true);
        set_if_diff(
            &mut cfg.advanced.pcbid,
            on,
            default.advanced.pcbid,
            &mut exp,
            "Advanced.Pcbid",
        );
        if on {
            if let Some(v) = ini.get_nonempty("pcbid", "serialNo") {
                set_str_if_diff(
                    &mut cfg.advanced.pcbid_serial,
                    v,
                    &default.advanced.pcbid_serial,
                    &mut exp,
                    "Advanced.PcbidSerial",
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // [netenv]
    // ------------------------------------------------------------------
    if ini.section("netenv").is_some() {
        // 仅当显式 enable=0 时关闭；避免未写 enable 时误关虚拟局域网环境
        if ini.get_bool("netenv", "enable") == Some(false) {
            cfg.advanced.net_env = false;
            exp.mark("Advanced.NetEnv");
        } else {
            let p = &mut cfg.advanced.platform;
            let dp = &default.advanced.platform;
            if let Some(v) = ini.get_u32("netenv", "addrSuffix") {
                set_if_diff(
                    &mut p.net_env_addr_suffix,
                    v,
                    dp.net_env_addr_suffix,
                    &mut exp,
                    "Advanced.Platform.NetEnvAddrSuffix",
                );
            }
            if let Some(v) = ini.get_u32("netenv", "routerSuffix") {
                set_if_diff(
                    &mut p.net_env_router_suffix,
                    v,
                    dp.net_env_router_suffix,
                    &mut exp,
                    "Advanced.Platform.NetEnvRouterSuffix",
                );
            }
            if let Some(v) = ini.get_nonempty("netenv", "macAddr") {
                set_str_if_diff(
                    &mut p.net_env_mac_addr,
                    v,
                    &dp.net_env_mac_addr,
                    &mut exp,
                    "Advanced.Platform.NetEnvMacAddr",
                );
            }
            if let Some(v) = ini.get_nonempty("netenv", "broadcast") {
                set_str_if_diff(
                    &mut p.net_env_broadcast,
                    v,
                    &dp.net_env_broadcast,
                    &mut exp,
                    "Advanced.Platform.NetEnvBroadcast",
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // [amvideo] / [dvd] / [epay] / [clock] / [misc] / [openssl]
    // ------------------------------------------------------------------
    if let Some(on) = ini.get_bool("amvideo", "enable") {
        set_if_diff(
            &mut cfg.advanced.amvideo,
            on,
            default.advanced.amvideo,
            &mut exp,
            "Advanced.AmVideo",
        );
    }
    if let Some(on) = ini.get_bool("dvd", "enable") {
        set_if_diff(
            &mut cfg.advanced.dvd,
            on,
            default.advanced.dvd,
            &mut exp,
            "Advanced.Dvd",
        );
    }
    if ini.section("epay").is_some() {
        let on = ini.section_enabled("epay", true);
        set_if_diff(
            &mut cfg.advanced.epay,
            on,
            default.advanced.epay,
            &mut exp,
            "Advanced.Epay",
        );
        if on {
            if let Some(hook) = ini.get_bool("epay", "hook") {
                set_if_diff(
                    &mut cfg.advanced.platform.epay_hook,
                    hook,
                    default.advanced.platform.epay_hook,
                    &mut exp,
                    "Advanced.Platform.EpayHook",
                );
            }
        }
    }
    if ini.section("clock").is_some() {
        let p = &mut cfg.advanced.platform;
        let dp = &default.advanced.platform;
        if let Some(raw_tz) = ini.get_nonempty("clock", "timezone") {
            let tz = match raw_tz.to_ascii_lowercase().as_str() {
                "0" | "false" | "real" | "local" | "system" => "real",
                _ => "jst",
            };
            set_str_if_diff(
                &mut p.clock_timezone,
                tz,
                &dp.clock_timezone,
                &mut exp,
                "Advanced.Platform.ClockTimezone",
            );
        }
        if let Some(v) = ini.get_i64("clock", "timewarp") {
            set_if_diff(
                &mut p.clock_timewarp,
                v,
                dp.clock_timewarp,
                &mut exp,
                "Advanced.Platform.ClockTimewarp",
            );
        }
        if let Some(v) = ini.get_bool("clock", "writeable") {
            set_if_diff(
                &mut p.clock_writeable,
                v,
                dp.clock_writeable,
                &mut exp,
                "Advanced.Platform.ClockWriteable",
            );
        }
    }
    if ini.section("misc").is_some() {
        let on = ini.section_enabled("misc", true);
        set_if_diff(
            &mut cfg.advanced.misc,
            on,
            default.advanced.misc,
            &mut exp,
            "Advanced.Misc",
        );
        if on {
            let p = &mut cfg.advanced.platform;
            let dp = &default.advanced.platform;
            if let Some(v) = ini.get_bool("misc", "allowReboot") {
                set_if_diff(
                    &mut p.misc_allow_reboot,
                    v,
                    dp.misc_allow_reboot,
                    &mut exp,
                    "Advanced.Platform.MiscAllowReboot",
                );
            }
            if let Some(v) = ini.get_bool("misc", "allowMasterKeyWrite") {
                set_if_diff(
                    &mut p.misc_allow_master_key_write,
                    v,
                    dp.misc_allow_master_key_write,
                    &mut exp,
                    "Advanced.Platform.MiscAllowMasterKeyWrite",
                );
            }
            if let Some(v) = ini
                .get_nonempty("misc", "nextProcessFilePath")
                .or_else(|| ini.get_nonempty("misc", "nextProcessFile"))
                .or_else(|| ini.get_nonempty("misc", "path"))
            {
                if !same_path_literal(v, r"DEVICE\NextProcess.txt") {
                    p.misc_next_process = v.to_owned();
                    exp.mark("Advanced.Platform.MiscNextProcess");
                }
            }
        }
    }
    if let Some(override_sha) = ini.get_bool("openssl", "override") {
        set_if_diff(
            &mut cfg.advanced.platform.openssl_force_legacy_sha,
            override_sha,
            default.advanced.platform.openssl_force_legacy_sha,
            &mut exp,
            "Advanced.Platform.OpenSslForceLegacySha",
        );
    }

    diag.push(ConfigDiagnostic::warning(
        "已从 segatools.ini 迁移配置为 ConfigVersion = 2".to_owned(),
    ));

    (cfg, exp, unk, diag)
}

fn find_com_redirect(ini: &IniDoc, source_port: u32) -> Option<u32> {
    let vfs = ini.section("vfs")?;
    for (key, from_val) in vfs {
        let Some(rest) = key.strip_prefix("redirection") else {
            continue;
        };
        let Some(index) = rest.strip_suffix("from") else {
            continue;
        };
        if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if parse_com_port(from_val) != Some(source_port) {
            continue;
        }
        let to_key = format!("redirection{index}to");
        if let Some(to_val) = vfs.get(&to_key) {
            if let Some(target) = parse_com_port(to_val) {
                if target != source_port {
                    return Some(target);
                }
            }
        }
    }
    None
}

fn parse_com_port(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix(r"\\.\")
        .or_else(|| trimmed.strip_prefix("//./"))
        .unwrap_or(trimmed);
    let lower = stripped.to_ascii_lowercase();
    let digits = lower.strip_prefix("com")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port = digits.parse::<u32>().ok()?;
    (1..=255).contains(&port).then_some(port)
}

fn parse_ini_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => parse_ini_i64(raw).map(|v| v != 0),
    }
}

fn parse_ini_u64(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<u64>().ok()
    }
}

fn parse_ini_i64(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        i64::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<i64>().ok()
    }
}

fn set_if_diff<T: PartialEq>(
    target: &mut T,
    value: T,
    default: T,
    exp: &mut ExplicitFlags,
    path: &str,
) {
    *target = value;
    if *target != default {
        exp.mark(path);
    }
}

fn set_str_if_diff(
    target: &mut String,
    value: &str,
    default: &str,
    exp: &mut ExplicitFlags,
    path: &str,
) {
    *target = value.to_owned();
    if target != default {
        exp.mark(path);
    }
}

fn set_path_if_diff(
    target: &mut String,
    value: &str,
    default: &str,
    exp: &mut ExplicitFlags,
    path: &str,
) {
    *target = value.to_owned();
    if !same_path_literal(value, default) {
        exp.mark(path);
    }
}

fn set_opt_path_if_diff(
    target: &mut Option<String>,
    value: &str,
    default: &str,
    exp: &mut ExplicitFlags,
    path: &str,
) {
    if !same_path_literal(value, default) {
        *target = Some(value.to_owned());
        exp.mark(path);
    } else {
        *target = None;
    }
}

fn same_path_literal(left: &str, right: &str) -> bool {
    left.trim()
        .replace('/', "\\")
        .eq_ignore_ascii_case(&right.trim().replace('/', "\\"))
}
