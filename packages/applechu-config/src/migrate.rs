//! 从 AppleChu v1 配置自动差量迁移到 v2。
//!
//! 核心原则：
//! - 严格尊重每个旧段的 `Enable` 开关（段关闭时忽略其内部子项）
//! - 能由 v2 默认值或 `Controller`/`Mode` 自动推导出来的值，不写入非注释的 `[Advanced]`

use crate::keys_equal;
use crate::schema::{
    find_key, find_table, Config, ConfigDiagnostic, ExplicitFlags, UnknownEntries, UnlockerConfig,
    DEFAULT_AIME_HOST, DEFAULT_AIME_PATH, DEFAULT_PLAY_HOST,
};
use crate::types::{AimeMode, CabinetMode, ControllerMode, VirtualKey};

pub fn migrate_v1_to_v2(
    root: &toml::Table,
) -> (Config, ExplicitFlags, UnknownEntries, Vec<ConfigDiagnostic>) {
    let mut cfg = Config::default();
    let mut exp = ExplicitFlags::default();
    let mut unk = UnknownEntries::default();
    let mut diag = Vec::new();
    let default = Config::default();

    // 基础常显字段始终标记
    exp.mark("Server.Default");
    exp.mark("Server.Keychip");
    exp.mark("Cabinet.Aime");
    exp.mark("Cabinet.Controller");

    // ------------------------------------------------------------------
    // [System]
    // ------------------------------------------------------------------
    if let Some(t) = find_table(root, "System") {
        let enabled = section_enabled(t, true);
        if enabled {
            if let Some(v) = get_bool(t, "EnableConsole") {
                set_if_diff(
                    &mut cfg.advanced.enable_console,
                    v,
                    default.advanced.enable_console,
                    &mut exp,
                    "Advanced.EnableConsole",
                );
            }
            if let Some(v) = get_bool(t, "EnableCrashHandler") {
                set_if_diff(
                    &mut cfg.advanced.enable_crash_handler,
                    v,
                    default.advanced.enable_crash_handler,
                    &mut exp,
                    "Advanced.EnableCrashHandler",
                );
            }
            if let Some(v) = get_bool(t, "LanSlave") {
                set_if_diff(
                    &mut cfg.cabinet.lan_slave,
                    v,
                    default.cabinet.lan_slave,
                    &mut exp,
                    "Cabinet.LanSlave",
                );
            }
            if let Some(mode) = get_str(t, "Mode").and_then(CabinetMode::parse_str) {
                set_if_diff(
                    &mut cfg.cabinet.mode,
                    mode,
                    default.cabinet.mode,
                    &mut exp,
                    "Cabinet.Mode",
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // [Amdaemon]
    // ------------------------------------------------------------------
    if let Some(t) = find_table(root, "Amdaemon") {
        let enabled = section_enabled(t, true);
        if !enabled {
            cfg.advanced.amdaemon.enable = false;
            exp.mark("Advanced.Amdaemon.Enable");
        } else {
            if let Some(v) = get_bool(t, "AutoStart") {
                set_if_diff(
                    &mut cfg.cabinet.auto_start_amdaemon,
                    v,
                    default.cabinet.auto_start_amdaemon,
                    &mut exp,
                    "Cabinet.AutoStartAmdaemon",
                );
            }
            if let Some(v) = get_bool(t, "HideWindow") {
                set_if_diff(
                    &mut cfg.advanced.hide_amdaemon_window,
                    v,
                    default.advanced.hide_amdaemon_window,
                    &mut exp,
                    "Advanced.HideAmdaemonWindow",
                );
            }
            if let Some(v) = get_str(t, "Executable") {
                set_str_if_diff(
                    &mut cfg.advanced.amdaemon.executable,
                    v,
                    &default.advanced.amdaemon.executable,
                    &mut exp,
                    "Advanced.Amdaemon.Executable",
                );
            }
            if let Some(v) = get_bool(t, "TerminateOnExit") {
                set_if_diff(
                    &mut cfg.advanced.amdaemon.terminate_on_exit,
                    v,
                    default.advanced.amdaemon.terminate_on_exit,
                    &mut exp,
                    "Advanced.Amdaemon.TerminateOnExit",
                );
            }
            if let Some(v) = get_bool(t, "AppendConfigArgs") {
                set_if_diff(
                    &mut cfg.advanced.amdaemon.append_config_args,
                    v,
                    default.advanced.amdaemon.append_config_args,
                    &mut exp,
                    "Advanced.Amdaemon.AppendConfigArgs",
                );
            }
            if let Some(arr) = get_string_vec(t, "ConfigFiles") {
                if arr != default.advanced.amdaemon.config_files {
                    cfg.advanced.amdaemon.config_files = arr;
                    exp.mark("Advanced.Amdaemon.ConfigFiles");
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // [Dns]
    // ------------------------------------------------------------------
    if let Some(t) = find_table(root, "Dns") {
        let enabled = section_enabled(t, true);
        if !enabled {
            cfg.advanced.dns.enable = false;
            exp.mark("Advanced.Dns.Enable");
        } else {
            let explicit_default = get_str(t, "Default")
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(host) = explicit_default {
                cfg.server.default = host.to_owned();
            }

            match get_str(t, "Aimedb") {
                Some(raw) => {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(&cfg.server.default) {
                        cfg.server.aimedb = Some(trimmed.to_owned());
                        exp.mark("Server.Aimedb");
                    }
                }
                None => {
                    if cfg.server.default.eq_ignore_ascii_case(DEFAULT_PLAY_HOST) {
                        cfg.server.aimedb = Some(DEFAULT_AIME_HOST.to_owned());
                        exp.mark("Server.Aimedb");
                    }
                }
            }

            for (old_key, target, path) in [
                (
                    "Router",
                    &mut cfg.advanced.dns.router,
                    "Advanced.Dns.Router",
                ),
                (
                    "Startup",
                    &mut cfg.advanced.dns.startup,
                    "Advanced.Dns.Startup",
                ),
                (
                    "Billing",
                    &mut cfg.advanced.dns.billing,
                    "Advanced.Dns.Billing",
                ),
                ("Title", &mut cfg.advanced.dns.title, "Advanced.Dns.Title"),
            ] {
                if let Some(raw) = get_str(t, old_key) {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(&cfg.server.default) {
                        *target = trimmed.to_owned();
                        exp.mark(path);
                    }
                }
            }

            if let Some(v) = get_bool(t, "ReplaceHost") {
                set_if_diff(
                    &mut cfg.advanced.dns.replace_host,
                    v,
                    default.advanced.dns.replace_host,
                    &mut exp,
                    "Advanced.Dns.ReplaceHost",
                );
            }
            if let Some(v) = get_u16(t, "StartupPort") {
                set_if_diff(
                    &mut cfg.advanced.dns.startup_port,
                    v,
                    0,
                    &mut exp,
                    "Advanced.Dns.StartupPort",
                );
            }
            if let Some(v) = get_u16(t, "BillingPort") {
                set_if_diff(
                    &mut cfg.advanced.dns.billing_port,
                    v,
                    0,
                    &mut exp,
                    "Advanced.Dns.BillingPort",
                );
            }
            if let Some(v) = get_u16(t, "AimedbPort") {
                set_if_diff(
                    &mut cfg.advanced.dns.aimedb_port,
                    v,
                    0,
                    &mut exp,
                    "Advanced.Dns.AimedbPort",
                );
            }
        }
    } else {
        cfg.server.aimedb = Some(DEFAULT_AIME_HOST.to_owned());
        exp.mark("Server.Aimedb");
    }

    // ------------------------------------------------------------------
    // [Keychip]
    // ------------------------------------------------------------------
    if let Some(t) = find_table(root, "Keychip") {
        let enabled = section_enabled(t, true);
        if !enabled {
            cfg.advanced.keychip.enable = false;
            exp.mark("Advanced.Keychip.Enable");
        } else {
            if let Some(id) = get_str(t, "Id").filter(|s| !s.trim().is_empty()) {
                cfg.server.keychip = id.to_owned();
            }
            if let Some(v) = get_str(t, "GameId") {
                set_str_if_diff(
                    &mut cfg.server.game_id,
                    v,
                    &default.server.game_id,
                    &mut exp,
                    "Server.GameId",
                );
            }
            if let Some(v) = get_str(t, "PlatformId") {
                set_str_if_diff(
                    &mut cfg.advanced.keychip.platform_id,
                    v,
                    &default.advanced.keychip.platform_id,
                    &mut exp,
                    "Advanced.Keychip.PlatformId",
                );
            }
            if let Some(v) = get_u32(t, "Region") {
                set_if_diff(
                    &mut cfg.advanced.keychip.region,
                    v,
                    default.advanced.keychip.region,
                    &mut exp,
                    "Advanced.Keychip.Region",
                );
            }
            if let Some(v) = get_u32(t, "BillingType") {
                set_if_diff(
                    &mut cfg.advanced.keychip.billing_type,
                    v,
                    default.advanced.keychip.billing_type,
                    &mut exp,
                    "Advanced.Keychip.BillingType",
                );
            }
            if let Some(v) = get_u32(t, "SystemFlag") {
                set_if_diff(
                    &mut cfg.advanced.keychip.system_flag,
                    v,
                    default.advanced.keychip.system_flag,
                    &mut exp,
                    "Advanced.Keychip.SystemFlag",
                );
            }
            if let Some(v) = get_str(t, "Subnet") {
                set_str_if_diff(
                    &mut cfg.advanced.keychip.subnet,
                    v,
                    &default.advanced.keychip.subnet,
                    &mut exp,
                    "Advanced.Keychip.Subnet",
                );
            }
            if let Some(v) = get_str(t, "BillingCa") {
                set_str_if_diff(
                    &mut cfg.advanced.keychip.billing_ca,
                    v,
                    &default.advanced.keychip.billing_ca,
                    &mut exp,
                    "Advanced.Keychip.BillingCa",
                );
            }
            if let Some(v) = get_str(t, "BillingPub") {
                set_str_if_diff(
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
    // [Aime] + 历史 [AimeIo]
    // ------------------------------------------------------------------
    let aime_table = find_table(root, "Aime");
    let aime_enabled = aime_table.is_none_or(|t| section_enabled(t, true));
    let aime_io_table = find_table(root, "AimeIo");
    let aime_io_dll = aime_io_table
        .filter(|t| section_enabled(t, false))
        .and_then(|t| {
            get_nonempty_str(t, "Path")
                .or_else(|| get_nonempty_str(t, "Path64"))
                .or_else(|| get_nonempty_str(t, "Path32"))
        });

    if let Some(dll) = aime_table
        .filter(|_| aime_enabled)
        .and_then(|t| get_nonempty_str(t, "Iodll"))
        .or(aime_io_dll)
    {
        cfg.cabinet.aime = AimeMode::Dll(dll.to_owned());
    } else if !aime_enabled {
        cfg.cabinet.aime = AimeMode::Com;
    } else {
        let aime_path = aime_table.and_then(|t| get_nonempty_str(t, "AimePath"));
        if let Some(path) = aime_path.filter(|p| !same_path_literal(p, DEFAULT_AIME_PATH)) {
            cfg.cabinet.aime = AimeMode::File(Some(path.to_owned()));
        } else {
            cfg.cabinet.aime = AimeMode::File(None);
        }
    }

    if let Some(t) = aime_table.filter(|_| aime_enabled) {
        let h = &mut cfg.advanced.hardware;
        let dh = &default.advanced.hardware;
        if let Some(v) = get_u32(t, "CvtPort") {
            set_if_diff(
                &mut h.aime_cvt_port,
                v,
                dh.aime_cvt_port,
                &mut exp,
                "Advanced.Hardware.AimeCvtPort",
            );
        }
        if let Some(v) = get_u32(t, "SpPort") {
            set_if_diff(
                &mut h.aime_sp_port,
                v,
                dh.aime_sp_port,
                &mut exp,
                "Advanced.Hardware.AimeSpPort",
            );
        }
        if let Some(v) = get_bool(t, "HighBaud") {
            set_if_diff(
                &mut h.aime_high_baud,
                v,
                dh.aime_high_baud,
                &mut exp,
                "Advanced.Hardware.AimeHighBaud",
            );
        }
        if let Some(v) = get_str(t, "FelicaPath") {
            set_str_if_diff(
                &mut h.felica_path,
                v,
                &dh.felica_path,
                &mut exp,
                "Advanced.Hardware.FelicaPath",
            );
        }
        if let Some(v) = get_str(t, "AuthdataPath") {
            set_str_if_diff(
                &mut h.authdata_path,
                v,
                &dh.authdata_path,
                &mut exp,
                "Advanced.Hardware.AuthdataPath",
            );
        }
        if let Some(v) = get_bool(t, "AimeGen") {
            set_if_diff(
                &mut h.aime_gen,
                v,
                dh.aime_gen,
                &mut exp,
                "Advanced.Hardware.AimeGen",
            );
        }
        if let Some(v) = get_bool(t, "FelicaGen") {
            set_if_diff(
                &mut h.felica_gen,
                v,
                dh.felica_gen,
                &mut exp,
                "Advanced.Hardware.FelicaGen",
            );
        }
        if let Some(v) = get_vk(t, "Scan") {
            set_if_diff(
                &mut h.aime_scan_key,
                v,
                dh.aime_scan_key,
                &mut exp,
                "Advanced.Hardware.AimeScanKey",
            );
        }
        if let Some(v) = get_u8(t, "Gen") {
            set_if_diff(
                &mut h.aime_gen_version,
                v,
                dh.aime_gen_version,
                &mut exp,
                "Advanced.Hardware.AimeGenVersion",
            );
        }
        if let Some(v) = get_u8(t, "ProxyFlag") {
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
    // [ChuniIo] + 硬件开关差量迁移
    // ------------------------------------------------------------------
    let chuniio_table = find_table(root, "ChuniIo");
    let chuniio_enabled = chuniio_table.is_none_or(|t| section_enabled(t, true));
    let io4_table = find_table(root, "Io4");
    let slider_table = find_table(root, "SliderDevice");
    let led_output_table = find_table(root, "Led");
    let led15093_table = find_table(root, "Led15093");
    let vfd_table = find_table(root, "Vfd");

    let old_io4_on = io4_table.is_none_or(|t| section_enabled(t, true));
    let old_slider_on = slider_table.is_none_or(|t| section_enabled(t, true));
    let old_led_output_on = led_output_table.is_none_or(|t| section_enabled(t, true));
    let old_led15093_on = led15093_table.is_none_or(|t| section_enabled(t, true));
    let old_vfd_on = vfd_table.is_none_or(|t| section_enabled(t, true));

    let path_single = chuniio_table
        .filter(|_| chuniio_enabled)
        .and_then(|t| get_nonempty_str(t, "Path"));
    let path_32 = chuniio_table
        .filter(|_| chuniio_enabled)
        .and_then(|t| get_nonempty_str(t, "Path32"));
    let path_64 = chuniio_table
        .filter(|_| chuniio_enabled)
        .and_then(|t| get_nonempty_str(t, "Path64"));

    if path_32.is_some() && path_64.is_some() {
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
        // 仅填写 64 位 DLL 时保留 split 并让后续校验给出明确提示
        cfg.cabinet.controller = ControllerMode::Split;
        cfg.cabinet.chuniio64 = Some(p.to_owned());
        exp.mark("Cabinet.ChuniIo64");
    } else if let Some(p) = path_single {
        cfg.cabinet.controller = ControllerMode::Dll(p.to_owned());
    } else if !old_io4_on && !old_slider_on {
        cfg.cabinet.controller = ControllerMode::Native;
    } else {
        cfg.cabinet.controller = ControllerMode::Keyboard;
    }

    // 差量比较硬件模拟状态：只有与自动推导结果不同时才写入 [Advanced]
    if io4_table.is_some() && old_io4_on != cfg.effective_io4() {
        cfg.advanced.io4 = Some(old_io4_on);
        exp.mark("Advanced.Io4");
    }
    if slider_table.is_some() && old_slider_on != cfg.effective_slider() {
        cfg.advanced.slider = Some(old_slider_on);
        exp.mark("Advanced.Slider");
    }
    if led15093_table.is_some() && old_led15093_on != cfg.effective_led15093() {
        cfg.advanced.led15093 = Some(old_led15093_on);
        exp.mark("Advanced.Led15093");
    }
    if vfd_table.is_some() && cfg.cabinet.mode.is_sp() && old_vfd_on != cfg.effective_vfd() {
        cfg.advanced.vfd = Some(old_vfd_on);
        exp.mark("Advanced.Vfd");
    }
    if led_output_table.is_some() && old_led_output_on != cfg.effective_led_output() {
        cfg.advanced.led_output = Some(old_led_output_on);
        exp.mark("Advanced.LedOutput");
    }

    // ------------------------------------------------------------------
    // [Io4] / 历史 [Buttons] / [Air] / [Slider] 键位与细项
    // ------------------------------------------------------------------
    if let Some(t) = io4_table.filter(|_| old_io4_on) {
        if let Some(v) = get_bool(t, "Foreground") {
            set_if_diff(
                &mut cfg.advanced.hardware.io4_foreground,
                v,
                default.advanced.hardware.io4_foreground,
                &mut exp,
                "Advanced.Hardware.Io4Foreground",
            );
        }
        migrate_keys_from(t, &mut cfg, &default, &mut exp);
    }
    for legacy_sec in ["Buttons", "Air", "Slider"] {
        if let Some(t) = find_table(root, legacy_sec).filter(|t| section_enabled(t, true)) {
            migrate_keys_from(t, &mut cfg, &default, &mut exp);
        }
    }

    // ------------------------------------------------------------------
    // [Led] / [Led15093] / [Vfd] 细项
    // ------------------------------------------------------------------
    if let Some(t) = led_output_table.filter(|_| old_led_output_on) {
        let h = &mut cfg.advanced.hardware;
        let dh = &default.advanced.hardware;
        for (old, dst, dhv, path) in [
            (
                "CabLedOutputPipe",
                &mut h.led_cab_pipe,
                dh.led_cab_pipe,
                "Advanced.Hardware.LedCabPipe",
            ),
            (
                "CabLedOutputSerial",
                &mut h.led_cab_serial,
                dh.led_cab_serial,
                "Advanced.Hardware.LedCabSerial",
            ),
            (
                "ControllerLedOutputPipe",
                &mut h.led_controller_pipe,
                dh.led_controller_pipe,
                "Advanced.Hardware.LedControllerPipe",
            ),
            (
                "ControllerLedOutputSerial",
                &mut h.led_controller_serial,
                dh.led_controller_serial,
                "Advanced.Hardware.LedControllerSerial",
            ),
            (
                "ControllerLedOutputOpeNITHM",
                &mut h.led_controller_openithm,
                dh.led_controller_openithm,
                "Advanced.Hardware.LedControllerOpenithm",
            ),
        ] {
            if let Some(v) = get_bool(t, old) {
                set_if_diff(dst, v, dhv, &mut exp, path);
            }
        }
        if let Some(v) = get_str(t, "SerialPort") {
            set_str_if_diff(
                &mut h.led_serial_port,
                v,
                &dh.led_serial_port,
                &mut exp,
                "Advanced.Hardware.LedSerialPort",
            );
        }
        if let Some(v) = get_u32(t, "SerialBaud") {
            set_if_diff(
                &mut h.led_serial_baud,
                v,
                dh.led_serial_baud,
                &mut exp,
                "Advanced.Hardware.LedSerialBaud",
            );
        }
    }

    if let Some(t) = led15093_table.filter(|_| old_led15093_on) {
        let h = &mut cfg.advanced.hardware;
        let dh = &default.advanced.hardware;
        if let Some(v) = get_u32(t, "Port0") {
            set_if_diff(
                &mut h.led_port0,
                v,
                dh.led_port0,
                &mut exp,
                "Advanced.Hardware.LedPort0",
            );
        }
        if let Some(v) = get_u32(t, "Port1") {
            set_if_diff(
                &mut h.led_port1,
                v,
                dh.led_port1,
                &mut exp,
                "Advanced.Hardware.LedPort1",
            );
        }
        if let Some(v) = get_str(t, "BoardNumber") {
            set_str_if_diff(
                &mut h.led_board_number,
                v,
                &dh.led_board_number,
                &mut exp,
                "Advanced.Hardware.LedBoardNumber",
            );
        }
        if let Some(v) = get_str(t, "ChipNumber") {
            set_str_if_diff(
                &mut h.led_chip_number,
                v,
                &dh.led_chip_number,
                &mut exp,
                "Advanced.Hardware.LedChipNumber",
            );
        }
        if let Some(v) = get_str(t, "BootChipNumber") {
            set_str_if_diff(
                &mut h.led_boot_chip_number,
                v,
                &dh.led_boot_chip_number,
                &mut exp,
                "Advanced.Hardware.LedBootChipNumber",
            );
        }
        if let Some(v) = get_u8(t, "FwVer") {
            set_if_diff(
                &mut h.led_fw_ver,
                v,
                dh.led_fw_ver,
                &mut exp,
                "Advanced.Hardware.LedFwVer",
            );
        }
        if let Some(v) = get_u16(t, "FwSum") {
            set_if_diff(
                &mut h.led_fw_sum,
                v,
                dh.led_fw_sum,
                &mut exp,
                "Advanced.Hardware.LedFwSum",
            );
        }
        if let Some(v) = get_bool(t, "HighBaud") {
            set_if_diff(
                &mut h.led_high_baud,
                v,
                dh.led_high_baud,
                &mut exp,
                "Advanced.Hardware.LedHighBaud",
            );
        }
    }

    if let Some(t) = vfd_table.filter(|_| old_vfd_on) {
        let h = &mut cfg.advanced.hardware;
        let dh = &default.advanced.hardware;
        if let Some(v) = get_u32(t, "PortNo") {
            set_if_diff(
                &mut h.vfd_port,
                v,
                dh.vfd_port,
                &mut exp,
                "Advanced.Hardware.VfdPort",
            );
        }
        if let Some(v) = get_bool(t, "UtfConversion") {
            set_if_diff(
                &mut h.vfd_utf_conversion,
                v,
                dh.vfd_utf_conversion,
                &mut exp,
                "Advanced.Hardware.VfdUtfConversion",
            );
        }
    }

    // ------------------------------------------------------------------
    // [Window] / 显示与音频（严格检查 Enable）
    // ------------------------------------------------------------------
    if let Some(t) = find_table(root, "Window").filter(|t| section_enabled(t, true)) {
        if let Some(v) = get_bool(t, "Windowed") {
            set_if_diff(
                &mut cfg.display.windowed,
                v,
                default.display.windowed,
                &mut exp,
                "Display.Windowed",
            );
        }
        if let Some(v) = get_bool(t, "Framed") {
            set_if_diff(
                &mut cfg.display.framed,
                v,
                default.display.framed,
                &mut exp,
                "Display.Framed",
            );
        }
        if let Some(v) = get_i32(t, "Monitor") {
            set_if_diff(
                &mut cfg.display.monitor,
                v,
                default.display.monitor,
                &mut exp,
                "Display.Monitor",
            );
        }
    }

    migrate_bool_section(
        root,
        "FpsDisplay",
        false,
        &mut cfg.display.show_fps,
        default.display.show_fps,
        &mut exp,
        "Display.ShowFps",
    );
    migrate_bool_section(
        root,
        "DpiAware",
        false,
        &mut cfg.display.dpi_aware,
        default.display.dpi_aware,
        &mut exp,
        "Display.DpiAware",
    );
    migrate_bool_section(
        root,
        "ForceSharedAudio",
        false,
        &mut cfg.display.force_shared_audio,
        default.display.force_shared_audio,
        &mut exp,
        "Display.ForceSharedAudio",
    );
    migrate_bool_section(
        root,
        "Force2chAudio",
        false,
        &mut cfg.display.force_2ch_audio,
        default.display.force_2ch_audio,
        &mut exp,
        "Display.Force2chAudio",
    );

    // ------------------------------------------------------------------
    // Gameplay 补丁
    // ------------------------------------------------------------------
    if let Some(t) = find_table(root, "FreePlay").filter(|t| section_enabled(t, false)) {
        cfg.gameplay.free_play = true;
        exp.mark("Gameplay.FreePlay");
        if let Some(text) = get_nonempty_str(t, "CustomText") {
            cfg.gameplay.free_play_text = Some(text.to_owned());
            exp.mark("Gameplay.FreePlayText");
        }
    }
    migrate_bool_section(
        root,
        "CreditFreeze",
        false,
        &mut cfg.gameplay.credit_freeze,
        false,
        &mut exp,
        "Gameplay.CreditFreeze",
    );
    migrate_bool_section(
        root,
        "SkipWarning",
        false,
        &mut cfg.gameplay.skip_warning,
        false,
        &mut exp,
        "Gameplay.SkipWarning",
    );
    migrate_bool_section(
        root,
        "SkipMapAnimation",
        false,
        &mut cfg.gameplay.skip_map_animation,
        false,
        &mut exp,
        "Gameplay.SkipMapAnimation",
    );
    migrate_bool_section(
        root,
        "DisableTimer",
        false,
        &mut cfg.gameplay.disable_song_timer,
        false,
        &mut exp,
        "Gameplay.DisableSongTimer",
    );
    if let Some(t) = find_table(root, "UnlockTracks").filter(|t| section_enabled(t, false)) {
        let max = get_i32(t, "Max").unwrap_or(3).clamp(1, 99);
        cfg.gameplay.max_tracks = Some(max);
        exp.mark("Gameplay.MaxTracks");
    }
    migrate_bool_section(
        root,
        "UnlockAllDifficulty",
        false,
        &mut cfg.gameplay.unlock_all_difficulty,
        false,
        &mut exp,
        "Gameplay.UnlockAllDifficulty",
    );
    for sec_name in ["CustomVersionText", "General"] {
        if let Some(t) = find_table(root, sec_name).filter(|t| section_enabled(t, false)) {
            if let Some(text) = get_nonempty_str(t, "VersionText") {
                cfg.gameplay.custom_version = Some(text.to_owned());
                exp.mark("Gameplay.CustomVersion");
            }
        }
    }
    if let Some(t) = find_table(root, "Autoplay").filter(|t| section_enabled(t, false)) {
        let key = get_vk(t, "Hotkey").unwrap_or(VirtualKey::new(0x24));
        cfg.gameplay.autoplay_key = Some(key);
        exp.mark("Gameplay.AutoplayKey");
    }
    if let Some(t) = find_table(root, "RestartSong").filter(|t| section_enabled(t, false)) {
        let key = get_vk(t, "Hotkey").unwrap_or(VirtualKey::new(0x24));
        cfg.gameplay.restart_song_key = Some(key);
        exp.mark("Gameplay.RestartSongKey");
    }

    // ------------------------------------------------------------------
    // [CustomTimers]
    // ------------------------------------------------------------------
    if let Some(t) = find_table(root, "CustomTimers").filter(|t| section_enabled(t, false)) {
        // 旧版 CustomTimers 启用时缺失字段默认即为 60 秒
        cfg.advanced.map_select_timer = Some(get_i8(t, "MapSelect").unwrap_or(60));
        exp.mark("Advanced.MapSelectTimer");
        cfg.advanced.ticket_select_timer = Some(get_i8(t, "TicketSelect").unwrap_or(60));
        exp.mark("Advanced.TicketSelectTimer");
        cfg.advanced.course_select_timer = Some(get_i8(t, "CourseSelect").unwrap_or(60));
        exp.mark("Advanced.CourseSelectTimer");
    }

    // ------------------------------------------------------------------
    // [Unlocker]
    // ------------------------------------------------------------------
    if let Some(t) = find_table(root, "Unlocker").filter(|t| section_enabled(t, false)) {
        let legacy_defaults = UnlockerConfig::legacy_enabled_defaults();
        for (old, dst, legacy_default, path) in [
            (
                "UnlockChara",
                &mut cfg.unlocker.chara,
                legacy_defaults.chara,
                "Unlocker.Chara",
            ),
            (
                "UnlockMusic",
                &mut cfg.unlocker.music,
                legacy_defaults.music,
                "Unlocker.Music",
            ),
            (
                "UnlockNamePlate",
                &mut cfg.unlocker.nameplate,
                legacy_defaults.nameplate,
                "Unlocker.NamePlate",
            ),
            (
                "UnlockSystemVoice",
                &mut cfg.unlocker.system_voice,
                legacy_defaults.system_voice,
                "Unlocker.SystemVoice",
            ),
            (
                "UnlockEvent",
                &mut cfg.unlocker.event,
                legacy_defaults.event,
                "Unlocker.Event",
            ),
            (
                "UnlockMapIcon",
                &mut cfg.unlocker.map_icon,
                legacy_defaults.map_icon,
                "Unlocker.MapIcon",
            ),
            (
                "UnlockTrophy",
                &mut cfg.unlocker.trophy,
                legacy_defaults.trophy,
                "Unlocker.Trophy",
            ),
        ] {
            let v = get_bool(t, old).unwrap_or(legacy_default);
            set_if_diff(dst, v, false, &mut exp, path);
        }
    }

    // ------------------------------------------------------------------
    // 私服绕过 / 日志 / 平台兼容开关（差量迁移）
    // ------------------------------------------------------------------
    migrate_bool_section(
        root,
        "DisableEncryption",
        true,
        &mut cfg.advanced.disable_encryption,
        default.advanced.disable_encryption,
        &mut exp,
        "Advanced.DisableEncryption",
    );
    migrate_bool_section(
        root,
        "DisableTLS",
        true,
        &mut cfg.advanced.disable_tls,
        default.advanced.disable_tls,
        &mut exp,
        "Advanced.DisableTls",
    );
    migrate_bool_section(
        root,
        "Bypass1080p",
        true,
        &mut cfg.advanced.bypass_1080p,
        default.advanced.bypass_1080p,
        &mut exp,
        "Advanced.Bypass1080p",
    );
    migrate_bool_section(
        root,
        "Bypass120hz",
        true,
        &mut cfg.advanced.bypass_120hz,
        default.advanced.bypass_120hz,
        &mut exp,
        "Advanced.Bypass120hz",
    );
    migrate_bool_section(
        root,
        "BypassAppUser",
        true,
        &mut cfg.advanced.bypass_appuser,
        default.advanced.bypass_appuser,
        &mut exp,
        "Advanced.BypassAppUser",
    );
    migrate_bool_section(
        root,
        "NetLog",
        false,
        &mut cfg.advanced.net_log,
        default.advanced.net_log,
        &mut exp,
        "Advanced.NetLog",
    );

    // [PCBID]
    if let Some(t) = find_table(root, "PCBID") {
        let on = section_enabled(t, true);
        set_if_diff(
            &mut cfg.advanced.pcbid,
            on,
            default.advanced.pcbid,
            &mut exp,
            "Advanced.Pcbid",
        );
        if on {
            if let Some(v) = get_str(t, "SerialNo") {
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

    // [VFS]
    if let Some(t) = find_table(root, "VFS") {
        let on = section_enabled(t, true);
        set_if_diff(
            &mut cfg.advanced.vfs,
            on,
            default.advanced.vfs,
            &mut exp,
            "Advanced.Vfs",
        );
        if on {
            if let Some(v) = get_str(t, "Amfs") {
                set_opt_path_if_diff(
                    &mut cfg.advanced.amfs,
                    v,
                    crate::DEFAULT_AMFS_DIR,
                    &mut exp,
                    "Advanced.Amfs",
                );
            }
            if let Some(v) = get_str(t, "Appdata") {
                set_opt_path_if_diff(
                    &mut cfg.advanced.appdata,
                    v,
                    crate::DEFAULT_APPDATA_DIR,
                    &mut exp,
                    "Advanced.Appdata",
                );
            }
            if let Some(v) = get_str(t, "Option") {
                set_opt_path_if_diff(
                    &mut cfg.advanced.option,
                    v,
                    crate::DEFAULT_OPTION_DIR,
                    &mut exp,
                    "Advanced.Option",
                );
            }
            if let Some(v) = get_bool(t, "AllowAmfsDownloads") {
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

    // [NetEnv]
    if let Some(t) = find_table(root, "NetEnv") {
        let on = section_enabled(t, true);
        set_if_diff(
            &mut cfg.advanced.net_env,
            on,
            default.advanced.net_env,
            &mut exp,
            "Advanced.NetEnv",
        );
        if on {
            let p = &mut cfg.advanced.platform;
            let dp = &default.advanced.platform;
            if let Some(v) = get_u32(t, "AddrSuffix") {
                set_if_diff(
                    &mut p.net_env_addr_suffix,
                    v,
                    dp.net_env_addr_suffix,
                    &mut exp,
                    "Advanced.Platform.NetEnvAddrSuffix",
                );
            }
            if let Some(v) = get_u32(t, "RouterSuffix") {
                set_if_diff(
                    &mut p.net_env_router_suffix,
                    v,
                    dp.net_env_router_suffix,
                    &mut exp,
                    "Advanced.Platform.NetEnvRouterSuffix",
                );
            }
            if let Some(v) = get_str(t, "MacAddr") {
                set_str_if_diff(
                    &mut p.net_env_mac_addr,
                    v,
                    &dp.net_env_mac_addr,
                    &mut exp,
                    "Advanced.Platform.NetEnvMacAddr",
                );
            }
            if let Some(v) = get_str(t, "Broadcast") {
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

    // [AMVideo] / [DVD] / [Epay] / [Clock] / [Misc] / [OpenSsl] / [HookMode]
    migrate_bool_section(
        root,
        "AMVideo",
        true,
        &mut cfg.advanced.amvideo,
        default.advanced.amvideo,
        &mut exp,
        "Advanced.AmVideo",
    );
    migrate_bool_section(
        root,
        "DVD",
        true,
        &mut cfg.advanced.dvd,
        default.advanced.dvd,
        &mut exp,
        "Advanced.Dvd",
    );
    if let Some(t) = find_table(root, "Epay") {
        let on = section_enabled(t, true);
        set_if_diff(
            &mut cfg.advanced.epay,
            on,
            default.advanced.epay,
            &mut exp,
            "Advanced.Epay",
        );
        if on {
            if let Some(v) = get_bool(t, "Hook") {
                set_if_diff(
                    &mut cfg.advanced.platform.epay_hook,
                    v,
                    default.advanced.platform.epay_hook,
                    &mut exp,
                    "Advanced.Platform.EpayHook",
                );
            }
        }
    }
    if let Some(t) = find_table(root, "Clock") {
        let on = section_enabled(t, true);
        set_if_diff(
            &mut cfg.advanced.clock,
            on,
            default.advanced.clock,
            &mut exp,
            "Advanced.Clock",
        );
        if on {
            let p = &mut cfg.advanced.platform;
            let dp = &default.advanced.platform;
            if let Some(v) = get_str(t, "Timezone") {
                set_str_if_diff(
                    &mut p.clock_timezone,
                    v,
                    &dp.clock_timezone,
                    &mut exp,
                    "Advanced.Platform.ClockTimezone",
                );
            }
            if let Some(v) = get_i64(t, "Timewarp") {
                set_if_diff(
                    &mut p.clock_timewarp,
                    v,
                    dp.clock_timewarp,
                    &mut exp,
                    "Advanced.Platform.ClockTimewarp",
                );
            }
            if let Some(v) = get_bool(t, "Writeable") {
                set_if_diff(
                    &mut p.clock_writeable,
                    v,
                    dp.clock_writeable,
                    &mut exp,
                    "Advanced.Platform.ClockWriteable",
                );
            }
        }
    }
    if let Some(t) = find_table(root, "Misc") {
        let on = section_enabled(t, true);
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
            if let Some(v) = get_bool(t, "AllowReboot") {
                set_if_diff(
                    &mut p.misc_allow_reboot,
                    v,
                    dp.misc_allow_reboot,
                    &mut exp,
                    "Advanced.Platform.MiscAllowReboot",
                );
            }
            if let Some(v) = get_bool(t, "AllowMasterKeyWrite") {
                set_if_diff(
                    &mut p.misc_allow_master_key_write,
                    v,
                    dp.misc_allow_master_key_write,
                    &mut exp,
                    "Advanced.Platform.MiscAllowMasterKeyWrite",
                );
            }
            if let Some(v) = get_str(t, "NextProcessFilePath") {
                set_str_if_diff(
                    &mut p.misc_next_process,
                    v,
                    &dp.misc_next_process,
                    &mut exp,
                    "Advanced.Platform.MiscNextProcess",
                );
            }
        }
    }
    if let Some(t) = find_table(root, "OpenSsl").filter(|t| section_enabled(t, true)) {
        if let Some(v) = get_bool(t, "ForceLegacySha") {
            set_if_diff(
                &mut cfg.advanced.platform.openssl_force_legacy_sha,
                v,
                default.advanced.platform.openssl_force_legacy_sha,
                &mut exp,
                "Advanced.Platform.OpenSslForceLegacySha",
            );
        }
    }
    if let Some(t) = find_table(root, "HookMode").filter(|t| section_enabled(t, true)) {
        let p = &mut cfg.advanced.platform;
        let dp = &default.advanced.platform;
        if let Some(v) = get_bool(t, "Platform") {
            set_if_diff(
                &mut p.hook_platform,
                v,
                dp.hook_platform,
                &mut exp,
                "Advanced.Platform.HookPlatform",
            );
        }
        if let Some(v) = get_bool(t, "PlatformModules") {
            set_if_diff(
                &mut p.hook_platform_modules,
                v,
                dp.hook_platform_modules,
                &mut exp,
                "Advanced.Platform.HookPlatformModules",
            );
        }
        if let Some(v) = get_bool(t, "IoHook") {
            set_if_diff(
                &mut p.hook_iohook,
                v,
                dp.hook_iohook,
                &mut exp,
                "Advanced.Platform.HookIoHook",
            );
        }
        if let Some(v) = get_bool(t, "Devices") {
            set_if_diff(
                &mut p.hook_devices,
                v,
                dp.hook_devices,
                &mut exp,
                "Advanced.Platform.HookDevices",
            );
        }
    }

    // 提醒已移除的废弃选项（仅在原文件显式启用时发警告）
    for removed in ["Unlock120fps", "FrameLock", "SkipStartup"] {
        if let Some(t) = find_table(root, removed).filter(|t| section_enabled(t, false)) {
            let _ = t;
            diag.push(ConfigDiagnostic::warning(format!(
                "旧选项 [{removed}] 已在 ConfigVersion = 2 中移除，迁移时已忽略"
            )));
        }
    }

    // 保留未识别的旧版顶层键和配置段，写回时以 #~ 注释保留
    const KNOWN_V1_TOP_KEYS: &[&str] = &["ConfigVersion", "Version"];
    const KNOWN_V1_SECTIONS: &[&str] = &[
        "System",
        "Amdaemon",
        "Dns",
        "Keychip",
        "Aime",
        "AimeIo",
        "ChuniIo",
        "Io4",
        "SliderDevice",
        "Led",
        "Led15093",
        "Vfd",
        "Buttons",
        "Air",
        "Slider",
        "Window",
        "FpsDisplay",
        "DpiAware",
        "ForceSharedAudio",
        "Force2chAudio",
        "FreePlay",
        "CreditFreeze",
        "SkipStartup",
        "SkipWarning",
        "SkipMapAnimation",
        "DisableTimer",
        "UnlockTracks",
        "UnlockAllDifficulty",
        "CustomVersionText",
        "General",
        "Autoplay",
        "RestartSong",
        "CustomTimers",
        "Unlocker",
        "DisableEncryption",
        "DisableTLS",
        "Bypass1080p",
        "Bypass120hz",
        "BypassAppUser",
        "NetLog",
        "PCBID",
        "VFS",
        "NetEnv",
        "AMVideo",
        "DVD",
        "Epay",
        "Clock",
        "Misc",
        "OpenSsl",
        "HookMode",
        "Unlock120fps",
        "FrameLock",
    ];
    for (key, value) in root {
        if value.is_table() {
            if KNOWN_V1_SECTIONS.iter().any(|known| keys_equal(key, known)) {
                continue;
            }
            diag.push(ConfigDiagnostic::warning(format!(
                "未识别的旧版配置段 [{key}]，迁移后已作为注释保留"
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
            if KNOWN_V1_TOP_KEYS.iter().any(|known| keys_equal(key, known)) {
                continue;
            }
            diag.push(ConfigDiagnostic::warning(format!(
                "未识别的旧版顶层配置项 {key}，迁移后已作为注释保留"
            )));
            unk.top_level.push((key.clone(), value.clone()));
        }
    }

    diag.push(ConfigDiagnostic::warning(
        "已自动将旧版 v1 配置迁移为 ConfigVersion = 2（原文件已备份）".to_owned(),
    ));

    (cfg, exp, unk, diag)
}

fn migrate_keys_from(
    table: &toml::Table,
    cfg: &mut Config,
    default: &Config,
    exp: &mut ExplicitFlags,
) {
    if let Some(v) = get_vk(table, "Test") {
        set_if_diff(
            &mut cfg.cabinet.test_key,
            v,
            default.cabinet.test_key,
            exp,
            "Cabinet.TestKey",
        );
    }
    if let Some(v) = get_vk(table, "Service") {
        set_if_diff(
            &mut cfg.cabinet.service_key,
            v,
            default.cabinet.service_key,
            exp,
            "Cabinet.ServiceKey",
        );
    }
    if let Some(v) = get_vk(table, "Coin") {
        set_if_diff(
            &mut cfg.cabinet.coin_key,
            v,
            default.cabinet.coin_key,
            exp,
            "Cabinet.CoinKey",
        );
    }
    if let Some(v) = get_vk(table, "Ir") {
        set_if_diff(
            &mut cfg.advanced.keys.ir,
            v,
            default.advanced.keys.ir,
            exp,
            "Advanced.Keys.Ir",
        );
    }
    for idx in 0..6 {
        let name = format!("Air{}", idx + 1);
        if let Some(v) = get_vk(table, &name) {
            set_if_diff(
                &mut cfg.advanced.keys.air[idx],
                v,
                default.advanced.keys.air[idx],
                exp,
                &format!("Advanced.Keys.{name}"),
            );
        }
    }
    for idx in 0..32 {
        let name = format!("Cell{}", idx + 1);
        if let Some(v) = get_vk(table, &name) {
            set_if_diff(
                &mut cfg.advanced.keys.cells[idx],
                v,
                default.advanced.keys.cells[idx],
                exp,
                &format!("Advanced.Keys.{name}"),
            );
        }
    }
}

fn migrate_bool_section(
    root: &toml::Table,
    section: &str,
    old_default_on: bool,
    target: &mut bool,
    new_default: bool,
    exp: &mut ExplicitFlags,
    path: &str,
) {
    let Some(t) = find_table(root, section) else {
        return;
    };
    let on = section_enabled(t, old_default_on);
    set_if_diff(target, on, new_default, exp, path);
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

fn set_opt_path_if_diff(
    target: &mut Option<String>,
    value: &str,
    default: &str,
    exp: &mut ExplicitFlags,
    path: &str,
) {
    let trimmed = value.trim();
    if !trimmed.is_empty() && !same_path_literal(trimmed, default) {
        *target = Some(trimmed.to_owned());
        exp.mark(path);
    } else {
        *target = None;
    }
}

fn section_enabled(table: &toml::Table, default_on: bool) -> bool {
    get_bool(table, "Enable").unwrap_or(default_on)
}

fn get_bool(table: &toml::Table, key: &str) -> Option<bool> {
    match find_key(table, key)? {
        toml::Value::Boolean(v) => Some(*v),
        toml::Value::Integer(v) => Some(*v != 0),
        toml::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Some(true),
            "false" | "0" | "no" | "off" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn get_str<'a>(table: &'a toml::Table, key: &str) -> Option<&'a str> {
    find_key(table, key)?.as_str()
}

fn get_nonempty_str<'a>(table: &'a toml::Table, key: &str) -> Option<&'a str> {
    let value = get_str(table, key)?.trim();
    (!value.is_empty()).then_some(value)
}

fn get_i8(table: &toml::Table, key: &str) -> Option<i8> {
    i8::try_from(find_key(table, key)?.as_integer()?).ok()
}

fn get_i32(table: &toml::Table, key: &str) -> Option<i32> {
    i32::try_from(find_key(table, key)?.as_integer()?).ok()
}

fn get_i64(table: &toml::Table, key: &str) -> Option<i64> {
    find_key(table, key)?.as_integer()
}

fn get_u8(table: &toml::Table, key: &str) -> Option<u8> {
    u8::try_from(find_key(table, key)?.as_integer()?).ok()
}

fn get_u16(table: &toml::Table, key: &str) -> Option<u16> {
    u16::try_from(find_key(table, key)?.as_integer()?).ok()
}

fn get_u32(table: &toml::Table, key: &str) -> Option<u32> {
    u32::try_from(find_key(table, key)?.as_integer()?).ok()
}

fn get_vk(table: &toml::Table, key: &str) -> Option<VirtualKey> {
    VirtualKey::parse_value(find_key(table, key)?)
}

fn get_string_vec(table: &toml::Table, key: &str) -> Option<Vec<String>> {
    let items = find_key(table, key)?.as_array()?;
    items
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect()
}

fn same_path_literal(left: &str, right: &str) -> bool {
    left.trim()
        .replace('/', "\\")
        .eq_ignore_ascii_case(&right.trim().replace('/', "\\"))
}
