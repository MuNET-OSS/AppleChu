//! 规范化 TOML 渲染器：单一真相源输出 `AppleChu.toml`、`AppleChu.example.toml` 和 `AppleChu.full.toml`。

use std::fmt::Write as _;

use crate::schema::{Config, ExplicitFlags, UnknownEntries, EXAMPLE_KEYCHIP};
use crate::CONFIG_VERSION;

const HEADER: &str = "\
## AppleChu 配置文件
## - 单井号 # 开头的是未启用或使用默认值的项，取消注释即可生效/修改
## - 双井号 ## 开头的是说明文字
## - 删除或注释某行即恢复默认
";

#[derive(Clone, Copy)]
enum Mode<'a> {
    User {
        explicit: &'a ExplicitFlags,
        unknown: &'a UnknownEntries,
    },
    Example,
    Full,
}

/// 渲染用户的规范化 `AppleChu.toml`（保留显式设置、默认注释未设置项、`#~` 保留未知项）。
pub fn render_user_toml(
    cfg: &Config,
    explicit: &ExplicitFlags,
    unknown: &UnknownEntries,
) -> String {
    render(cfg, Mode::User { explicit, unknown })
}

/// 渲染首次全新生成的默认 `AppleChu.toml` 文本。
pub fn render_initial_toml() -> String {
    let (cfg, explicit) = Config::initial_preset();
    render_user_toml(&cfg, &explicit, &UnknownEntries::default())
}

/// 渲染随发行包附带的 `AppleChu.example.toml`。
pub fn render_example_toml() -> String {
    let (mut cfg, _) = Config::initial_preset();
    cfg.server.keychip = EXAMPLE_KEYCHIP.to_owned();
    render(&cfg, Mode::Example)
}

/// 渲染包含全部 `[Advanced.*]` 细项的 `AppleChu.full.toml`。
pub fn render_full_toml() -> String {
    let (mut cfg, _) = Config::initial_preset();
    cfg.server.keychip = EXAMPLE_KEYCHIP.to_owned();
    render(&cfg, Mode::Full)
}

fn render(cfg: &Config, mode: Mode<'_>) -> String {
    let mut w = Writer {
        out: String::with_capacity(4096),
        mode,
    };
    w.out.push_str(HEADER);
    let _ = writeln!(w.out, "\nConfigVersion = {CONFIG_VERSION}");

    if let Mode::User { unknown, .. } = mode {
        for (key, value) in &unknown.top_level {
            let _ = writeln!(
                w.out,
                "#~ {} = {}",
                format_toml_key(key),
                format_value(value)
            );
        }
        for line in &unknown.preserved_top_level {
            let _ = writeln!(w.out, "{line}");
        }
    }

    // [Server]
    w.section("Server", "服务器与认证");
    w.always_str("Server", "Default", &cfg.server.default, "游戏服务器地址");
    w.comment("Aime 读卡服务器地址（删除或注释则自动使用 Default）");
    match (&cfg.server.aimedb, mode) {
        (Some(val), _) => {
            if matches!(mode, Mode::User { .. }) {
                w.opt_str("Server", "Aimedb", Some(val), "");
            } else {
                w.line("Aimedb", &toml_str(val), true);
            }
        }
        (None, _) => {
            w.line("Aimedb", &toml_str(""), false);
        }
    }
    w.always_str(
        "Server",
        "Keychip",
        &cfg.server.keychip,
        &format!("Keychip ID（必填，格式：XXXX-YYYYYYYYYYY，例如 {EXAMPLE_KEYCHIP}）"),
    );
    w.str("Server", "GameId", &cfg.server.game_id, "游戏 ID");
    w.unknown_for("Server");

    // [Cabinet]
    w.section("Cabinet", "机台与输入");
    w.str(
        "Cabinet",
        "Mode",
        cfg.cabinet.mode.as_str(),
        "机台模式：\"SP\"（120Hz）或 \"CVT\"（60Hz）",
    );
    w.bool(
        "Cabinet",
        "LanSlave",
        cfg.cabinet.lan_slave,
        "店内联机从机模式",
    );
    w.bool(
        "Cabinet",
        "AutoStartAmdaemon",
        cfg.cabinet.auto_start_amdaemon,
        "启动游戏时自动拉起 AM Daemon",
    );
    w.always_str(
        "Cabinet",
        "Aime",
        &cfg.cabinet.aime.to_config_string(),
        "读卡器模式：\"com\"（真实串口）/ \"com4\"（重定向串口）/ \"file\" 或 \"*.txt\"（卡号文件模拟）/ \"*.dll\"（外部 AimeIO）",
    );
    w.always_str(
        "Cabinet",
        "Controller",
        &cfg.cabinet.controller.to_config_string(),
        "控制器模式：\"keyboard\"（键盘模拟）/ \"native\"（官拆直通）/ \"*.dll\"（单 ChuniIO DLL）/ \"split\"（32/64 位双 DLL）",
    );
    w.opt_str(
        "Cabinet",
        "ChuniIo32",
        cfg.cabinet.chuniio32.as_deref(),
        "chuniio_x86.dll",
    );
    w.opt_str(
        "Cabinet",
        "ChuniIo64",
        cfg.cabinet.chuniio64.as_deref(),
        "chuniio_x64.dll",
    );
    w.comment("常用机台按键（键盘模拟与外部 DLL 模式生效；支持 \"F1\"/\"Home\" 等键名，也兼容 0x70 十六进制键码）");
    w.vk("Cabinet", "TestKey", cfg.cabinet.test_key);
    w.vk("Cabinet", "ServiceKey", cfg.cabinet.service_key);
    w.vk("Cabinet", "CoinKey", cfg.cabinet.coin_key);
    w.unknown_for("Cabinet");

    // [Display]
    w.section("Display", "显示与音频");
    w.bool("Display", "Windowed", cfg.display.windowed, "窗口化运行");
    w.bool("Display", "Framed", cfg.display.framed, "显示窗口边框");
    w.i32(
        "Display",
        "Monitor",
        cfg.display.monitor,
        "显示器编号（0 为主显示器）",
    );
    w.bool(
        "Display",
        "ShowFps",
        cfg.display.show_fps,
        "画面内显示实时 FPS",
    );
    w.bool(
        "Display",
        "DpiAware",
        cfg.display.dpi_aware,
        "启用 Per-Monitor V2 DPI 感知",
    );
    w.bool(
        "Display",
        "D3D9Ex",
        cfg.display.d3d9ex,
        "启用 D3D9Ex（实验性，防切屏闪退）",
    );
    w.bool(
        "Display",
        "NativeHighRes",
        cfg.display.native_high_res,
        "原生 2K/4K 渲染（跟随显示器 16:9 分辨率）",
    );
    w.bool(
        "Display",
        "ForceSharedAudio",
        cfg.display.force_shared_audio,
        "强制共享音频（系统采样率须为 48000Hz，可能增加延迟）",
    );
    w.bool(
        "Display",
        "Force2chAudio",
        cfg.display.force_2ch_audio,
        "强制双声道输出",
    );
    w.unknown_for("Display");

    // [Gameplay]
    w.section("Gameplay", "游玩增强");
    w.bool(
        "Gameplay",
        "FreePlay",
        cfg.gameplay.free_play,
        "免费游玩（强制 FREE PLAY）",
    );
    w.comment("自定义 FREE PLAY 显示文本（取消注释生效）");
    w.opt_str(
        "Gameplay",
        "FreePlayText",
        cfg.gameplay.free_play_text.as_deref(),
        "FREE PLAY",
    );
    w.bool(
        "Gameplay",
        "CreditFreeze",
        cfg.gameplay.credit_freeze,
        "阻止 Credit 被消耗（AM Daemon 补丁）",
    );
    w.bool(
        "Gameplay",
        "SkipWarning",
        cfg.gameplay.skip_warning,
        "跳过进入游戏前的警告画面",
    );
    w.bool(
        "Gameplay",
        "SkipMapAnimation",
        cfg.gameplay.skip_map_animation,
        "跳过地图过场动画",
    );
    w.bool(
        "Gameplay",
        "SkipOutro",
        cfg.gameplay.skip_outro,
        "音符结束后显示跳过按钮",
    );
    w.bool(
        "Gameplay",
        "DisableSongTimer",
        cfg.gameplay.disable_song_timer,
        "禁用选歌界面倒计时",
    );
    w.comment("解锁单局最大曲数（取消注释生效，范围 1~99）");
    w.opt_i32("Gameplay", "MaxTracks", cfg.gameplay.max_tracks, 5);
    w.bool(
        "Gameplay",
        "UnlockAllDifficulty",
        cfg.gameplay.unlock_all_difficulty,
        "直接解锁全部难度",
    );
    w.bool(
        "Gameplay",
        "ImmediateSave",
        cfg.gameplay.immediate_save,
        "打完一首歌立即向服务器保存成绩（实验性）",
    );
    w.bool(
        "Gameplay",
        "ResultRetry",
        cfg.gameplay.result_retry,
        "歌曲结算页显示重开（Retry）按钮，保留当前 Track 计数直接重打",
    );
    w.comment("自定义版本号显示文本（取消注释生效）");
    w.opt_str(
        "Gameplay",
        "CustomVersion",
        cfg.gameplay.custom_version.as_deref(),
        "X-VERSE",
    );
    w.comment("自动游玩热键（取消注释即启用；游玩中开启会在结算时屏蔽成绩上传）");
    w.opt_vk("Gameplay", "AutoplayKey", cfg.gameplay.autoplay_key, "Home");
    w.comment("热键重开当前歌曲（实验性，取消注释即启用）");
    w.opt_vk(
        "Gameplay",
        "RestartSongKey",
        cfg.gameplay.restart_song_key,
        "F5",
    );
    w.comment("打歌中途热键跳关（取消注释即启用）");
    w.opt_vk("Gameplay", "SkipSongKey", cfg.gameplay.skip_song_key, "F6");
    w.comment("提前结束本局热键（实验性，选歌/打歌途中可用，取消注释即启用）");
    w.opt_vk("Gameplay", "EndPlayKey", cfg.gameplay.end_play_key, "F7");
    w.unknown_for("Gameplay");

    // [Unlocker]
    w.section("Unlocker", "内容解锁（内存改写 XML，不改磁盘文件）");
    w.bool("Unlocker", "Chara", cfg.unlocker.chara, "");
    w.bool("Unlocker", "Music", cfg.unlocker.music, "");
    w.bool("Unlocker", "NamePlate", cfg.unlocker.nameplate, "");
    w.bool("Unlocker", "SystemVoice", cfg.unlocker.system_voice, "");
    w.bool("Unlocker", "Event", cfg.unlocker.event, "");
    w.bool("Unlocker", "MapIcon", cfg.unlocker.map_icon, "");
    w.bool("Unlocker", "Trophy", cfg.unlocker.trophy, "");
    w.unknown_for("Unlocker");

    // [Advanced]
    w.section("Advanced", "高级选项（通常无需修改）");
    w.comment("系统控制台、崩溃捕获与网络日志");
    w.bool("Advanced", "EnableConsole", cfg.advanced.enable_console, "");
    w.bool(
        "Advanced",
        "HideAmdaemonWindow",
        cfg.advanced.hide_amdaemon_window,
        "隐藏 AM Daemon 控制台窗口",
    );
    w.bool(
        "Advanced",
        "EnableCrashHandler",
        cfg.advanced.enable_crash_handler,
        "",
    );
    w.bool("Advanced", "NetLog", cfg.advanced.net_log, "");
    w.comment("私服网络与环境检测绕过（默认开启）");
    w.bool(
        "Advanced",
        "DisableEncryption",
        cfg.advanced.disable_encryption,
        "",
    );
    w.bool("Advanced", "DisableTls", cfg.advanced.disable_tls, "");
    w.bool("Advanced", "Bypass1080p", cfg.advanced.bypass_1080p, "");
    w.bool("Advanced", "Bypass120hz", cfg.advanced.bypass_120hz, "");
    w.bool("Advanced", "BypassAppUser", cfg.advanced.bypass_appuser, "");
    w.bool(
        "Advanced",
        "SkipDnsLanDwell",
        cfg.advanced.skip_dns_lan_dwell,
        "跳过 AMDaemon DNS(LAN) 20 秒等待",
    );
    w.comment("如果账号版本比当前游戏设定的版本高的话，就会不能登录");
    w.bool(
        "Advanced",
        "SkipVersionCheck",
        cfg.advanced.skip_version_check,
        "开启这个功能就可以登录了",
    );
    w.bool(
        "Advanced",
        "FontFallback",
        cfg.advanced.font_fallback,
        "在原版字库缺少对应中文字符时动态补字",
    );
    w.comment("平台兼容模拟（默认开启；真机/segaboot 环境按需关闭）");
    w.bool("Advanced", "Vfs", cfg.advanced.vfs, "");
    w.bool("Advanced", "Pcbid", cfg.advanced.pcbid, "");
    w.bool("Advanced", "AmVideo", cfg.advanced.amvideo, "");
    w.bool("Advanced", "Dvd", cfg.advanced.dvd, "");
    w.bool("Advanced", "Epay", cfg.advanced.epay, "");
    w.bool("Advanced", "Clock", cfg.advanced.clock, "");
    w.bool(
        "Advanced",
        "Misc",
        cfg.advanced.misc,
        "模拟 ALLS 系统注册表（含 Master/NextProcess）并拦截重启；真机 segaboot 环境设为 false",
    );
    w.bool("Advanced", "NetEnv", cfg.advanced.net_env, "");
    w.comment("虚拟目录与序列号");
    w.opt_str(
        "Advanced",
        "Amfs",
        cfg.advanced.amfs.as_deref(),
        crate::DEFAULT_AMFS_DIR,
    );
    w.opt_str(
        "Advanced",
        "Appdata",
        cfg.advanced.appdata.as_deref(),
        crate::DEFAULT_APPDATA_DIR,
    );
    w.comment("Option 目录路径（留空或注释则自动搜索，发现多个非空目录时禁止启动）");
    w.opt_str(
        "Advanced",
        "Option",
        cfg.advanced.option.as_deref(),
        crate::DEFAULT_OPTION_DIR,
    );
    w.str("Advanced", "PcbidSerial", &cfg.advanced.pcbid_serial, "");
    w.comment("自定义倒计时秒数（取消注释生效，范围 -128~127）");
    w.opt_i8(
        "Advanced",
        "MapSelectTimer",
        cfg.advanced.map_select_timer,
        60,
    );
    w.opt_i8(
        "Advanced",
        "TicketSelectTimer",
        cfg.advanced.ticket_select_timer,
        60,
    );
    w.opt_i8(
        "Advanced",
        "CourseSelectTimer",
        cfg.advanced.course_select_timer,
        60,
    );
    w.comment("硬件模拟独立覆盖（默认按 Controller 与 Mode 自动推导；半官拆/混搭时取消注释覆盖）");
    w.opt_bool("Advanced", "Io4", cfg.advanced.io4, cfg.effective_io4());
    w.opt_bool(
        "Advanced",
        "Slider",
        cfg.advanced.slider,
        cfg.effective_slider(),
    );
    w.opt_bool(
        "Advanced",
        "Led15093",
        cfg.advanced.led15093,
        cfg.effective_led15093(),
    );
    w.opt_bool("Advanced", "Vfd", cfg.advanced.vfd, cfg.effective_vfd());
    w.opt_bool(
        "Advanced",
        "LedOutput",
        cfg.advanced.led_output,
        cfg.effective_led_output(),
    );
    w.unknown_for("Advanced");

    // [Advanced.Dns]
    if w.should_emit_subtable("Advanced.Dns.") {
        w.section("Advanced.Dns", "分服务 DNS 与端口重定向");
        let d = &cfg.advanced.dns;
        w.bool("Advanced.Dns", "Enable", d.enable, "");
        w.str("Advanced.Dns", "Router", &d.router, "");
        w.str("Advanced.Dns", "Startup", &d.startup, "");
        w.str("Advanced.Dns", "Billing", &d.billing, "");
        w.str("Advanced.Dns", "Title", &d.title, "");
        w.bool(
            "Advanced.Dns",
            "ReplaceHost",
            d.replace_host,
            "替换 HTTP Host",
        );
        w.u32("Advanced.Dns", "StartupPort", u32::from(d.startup_port), "");
        w.u32("Advanced.Dns", "BillingPort", u32::from(d.billing_port), "");
        w.u32("Advanced.Dns", "AimedbPort", u32::from(d.aimedb_port), "");
        w.unknown_for("Advanced.Dns");
    }

    // [Advanced.Keychip]
    if w.should_emit_subtable("Advanced.Keychip.") {
        w.section("Advanced.Keychip", "Keychip 高级参数");
        let k = &cfg.advanced.keychip;
        w.bool("Advanced.Keychip", "Enable", k.enable, "");
        w.str(
            "Advanced.Keychip",
            "PlatformId",
            &k.platform_id,
            "留空使用当前平台默认值",
        );
        w.u32("Advanced.Keychip", "Region", k.region, "");
        w.u32("Advanced.Keychip", "BillingType", k.billing_type, "");
        w.u32("Advanced.Keychip", "SystemFlag", k.system_flag, "");
        w.str("Advanced.Keychip", "Subnet", &k.subnet, "");
        w.str("Advanced.Keychip", "BillingCa", &k.billing_ca, "");
        w.str("Advanced.Keychip", "BillingPub", &k.billing_pub, "");
        w.unknown_for("Advanced.Keychip");
    }

    // [Advanced.Amdaemon]
    if w.should_emit_subtable("Advanced.Amdaemon.") {
        w.section("Advanced.Amdaemon", "AM Daemon 启动细项");
        let a = &cfg.advanced.amdaemon;
        w.bool("Advanced.Amdaemon", "Enable", a.enable, "");
        w.str("Advanced.Amdaemon", "Executable", &a.executable, "");
        w.bool(
            "Advanced.Amdaemon",
            "TerminateOnExit",
            a.terminate_on_exit,
            "ChusanApp 退出时终止 AM Daemon",
        );
        w.bool(
            "Advanced.Amdaemon",
            "AppendConfigArgs",
            a.append_config_args,
            "无完整 -c 参数时补充 JSON 配置",
        );
        w.str_vec(
            "Advanced.Amdaemon",
            "ConfigFiles",
            &a.config_files,
            "JSON 配置文件列表",
        );
        w.unknown_for("Advanced.Amdaemon");
    }

    // [Advanced.Platform]
    if w.should_emit_subtable("Advanced.Platform.") {
        w.section("Advanced.Platform", "平台细项与诊断开关");
        let p = &cfg.advanced.platform;
        w.bool(
            "Advanced.Platform",
            "AllowAmfsDownloads",
            p.allow_amfs_downloads,
            "允许写入 AMFS 下载内容",
        );
        w.str(
            "Advanced.Platform",
            "ClockTimezone",
            &p.clock_timezone,
            "时区模式：jst 或 real",
        );
        w.i64(
            "Advanced.Platform",
            "ClockTimewarp",
            p.clock_timewarp,
            "跳过每日维护时段；0 关闭，非 0 开启",
        );
        w.bool(
            "Advanced.Platform",
            "ClockWriteable",
            p.clock_writeable,
            "允许游戏修改系统时间",
        );
        w.bool(
            "Advanced.Platform",
            "MiscAllowReboot",
            p.misc_allow_reboot,
            "允许游戏重启系统（需保持 Misc = true）",
        );
        w.bool(
            "Advanced.Platform",
            "MiscAllowMasterKeyWrite",
            p.misc_allow_master_key_write,
            "允许写入主密钥",
        );
        w.str(
            "Advanced.Platform",
            "MiscNextProcess",
            &p.misc_next_process,
            "下一个进程路径",
        );
        w.bool(
            "Advanced.Platform",
            "EpayHook",
            p.epay_hook,
            "使用本地支付接口桩",
        );
        w.bool(
            "Advanced.Platform",
            "OpenSslForceLegacySha",
            p.openssl_force_legacy_sha,
            "强制禁用 OpenSSL SHA 扩展路径",
        );
        w.u32(
            "Advanced.Platform",
            "NetEnvAddrSuffix",
            p.net_env_addr_suffix,
            "",
        );
        w.u32(
            "Advanced.Platform",
            "NetEnvRouterSuffix",
            p.net_env_router_suffix,
            "",
        );
        w.str(
            "Advanced.Platform",
            "NetEnvMacAddr",
            &p.net_env_mac_addr,
            "",
        );
        w.str(
            "Advanced.Platform",
            "NetEnvBroadcast",
            &p.net_env_broadcast,
            "",
        );
        w.bool("Advanced.Platform", "HookPlatform", p.hook_platform, "");
        w.bool(
            "Advanced.Platform",
            "HookPlatformModules",
            p.hook_platform_modules,
            "",
        );
        w.bool("Advanced.Platform", "HookIoHook", p.hook_iohook, "");
        w.bool("Advanced.Platform", "HookDevices", p.hook_devices, "");
        w.unknown_for("Advanced.Platform");
    }

    // [Advanced.Hardware]
    if w.should_emit_subtable("Advanced.Hardware.") {
        w.section("Advanced.Hardware", "硬件仿真与灯光输出细项");
        let h = &cfg.advanced.hardware;
        w.bool(
            "Advanced.Hardware",
            "Io4Foreground",
            h.io4_foreground,
            "仅在游戏窗口位于前台时读取输入",
        );
        w.u32("Advanced.Hardware", "AimeCvtPort", h.aime_cvt_port, "");
        w.u32("Advanced.Hardware", "AimeSpPort", h.aime_sp_port, "");
        w.bool("Advanced.Hardware", "AimeHighBaud", h.aime_high_baud, "");
        w.str("Advanced.Hardware", "AimePath", &h.aime_path, "");
        w.str("Advanced.Hardware", "FelicaPath", &h.felica_path, "");
        w.str("Advanced.Hardware", "AuthdataPath", &h.authdata_path, "");
        w.bool("Advanced.Hardware", "AimeGen", h.aime_gen, "");
        w.bool("Advanced.Hardware", "FelicaGen", h.felica_gen, "");
        w.vk("Advanced.Hardware", "AimeScanKey", h.aime_scan_key);
        w.u32(
            "Advanced.Hardware",
            "AimeGenVersion",
            u32::from(h.aime_gen_version),
            "0 表示按机台模式自动选择",
        );
        w.u32(
            "Advanced.Hardware",
            "AimeProxyFlag",
            u32::from(h.aime_proxy_flag),
            "",
        );
        w.u32("Advanced.Hardware", "LedPort0", h.led_port0, "");
        w.u32("Advanced.Hardware", "LedPort1", h.led_port1, "");
        w.str(
            "Advanced.Hardware",
            "LedBoardNumber",
            &h.led_board_number,
            "",
        );
        w.str("Advanced.Hardware", "LedChipNumber", &h.led_chip_number, "");
        w.str(
            "Advanced.Hardware",
            "LedBootChipNumber",
            &h.led_boot_chip_number,
            "",
        );
        w.u32("Advanced.Hardware", "LedFwVer", u32::from(h.led_fw_ver), "");
        w.u32("Advanced.Hardware", "LedFwSum", u32::from(h.led_fw_sum), "");
        w.bool("Advanced.Hardware", "LedHighBaud", h.led_high_baud, "");
        w.u32("Advanced.Hardware", "VfdPort", h.vfd_port, "");
        w.bool(
            "Advanced.Hardware",
            "VfdUtfConversion",
            h.vfd_utf_conversion,
            "",
        );
        w.bool("Advanced.Hardware", "LedCabPipe", h.led_cab_pipe, "");
        w.bool("Advanced.Hardware", "LedCabSerial", h.led_cab_serial, "");
        w.bool(
            "Advanced.Hardware",
            "LedControllerPipe",
            h.led_controller_pipe,
            "",
        );
        w.bool(
            "Advanced.Hardware",
            "LedControllerSerial",
            h.led_controller_serial,
            "",
        );
        w.bool(
            "Advanced.Hardware",
            "LedControllerOpenithm",
            h.led_controller_openithm,
            "",
        );
        w.str("Advanced.Hardware", "LedSerialPort", &h.led_serial_port, "");
        w.u32("Advanced.Hardware", "LedSerialBaud", h.led_serial_baud, "");
        w.unknown_for("Advanced.Hardware");
    }

    // [Advanced.Keys]
    if w.should_emit_subtable("Advanced.Keys.") {
        w.section("Advanced.Keys", "红外与滑条键位映射");
        let k = &cfg.advanced.keys;
        w.vk("Advanced.Keys", "Ir", k.ir);
        for idx in 0..6 {
            w.vk("Advanced.Keys", &format!("Air{}", idx + 1), k.air[idx]);
        }
        for idx in 0..32 {
            w.vk("Advanced.Keys", &format!("Cell{}", idx + 1), k.cells[idx]);
        }
        w.unknown_for("Advanced.Keys");
    }

    // 保留所有完全未识别的段
    if let Mode::User { unknown, .. } = mode {
        let known_sections = [
            "Server",
            "Cabinet",
            "Display",
            "Gameplay",
            "Unlocker",
            "Advanced",
            "Advanced.Dns",
            "Advanced.Keychip",
            "Advanced.Amdaemon",
            "Advanced.Platform",
            "Advanced.Hardware",
            "Advanced.Keys",
        ];
        for (name, entries) in &unknown.sections {
            if known_sections.contains(&name.as_str()) {
                continue;
            }
            let header = format_section_header(name);
            let _ = writeln!(w.out, "\n## 未识别的配置段（已保留为注释）\n#[{header}]");
            for (k, v) in entries {
                let _ = writeln!(w.out, "#~ {} = {}", format_toml_key(k), format_value(v));
            }
            let mut emitted_lines = Vec::new();
            for line in unknown
                .preserved_sections
                .get(name)
                .into_iter()
                .flatten()
                .chain(
                    unknown
                        .preserved_extra_sections
                        .iter()
                        .filter(|(extra_name, _)| extra_name == name)
                        .flat_map(|(_, lines)| lines.iter()),
                )
            {
                let key_part = line
                    .strip_prefix("#~")
                    .and_then(|s| s.split_once('='))
                    .map(|(k, _)| k.trim());
                let dup_with_entry = key_part.is_some_and(|k| {
                    entries
                        .iter()
                        .any(|(ek, _)| k == format_toml_key(ek) || k == ek)
                });
                if !dup_with_entry && !emitted_lines.contains(&line) {
                    emitted_lines.push(line);
                    let _ = writeln!(w.out, "{line}");
                }
            }
        }
        for (name, lines) in &unknown.preserved_extra_sections {
            if known_sections.contains(&name.as_str()) || unknown.sections.contains_key(name) {
                continue;
            }
            let header = format_section_header(name);
            let _ = writeln!(w.out, "\n## 未识别的配置段（已保留为注释）\n#[{header}]");
            for line in lines {
                let _ = writeln!(w.out, "{line}");
            }
        }
    }

    w.out
}

struct Writer<'a> {
    out: String,
    mode: Mode<'a>,
}

impl<'a> Writer<'a> {
    fn is_explicit(&self, section: &str, key: &str) -> bool {
        match self.mode {
            Mode::User { explicit, .. } => explicit.has(&format!("{section}.{key}")),
            Mode::Example | Mode::Full => false,
        }
    }

    fn should_emit_subtable(&self, prefix: &str) -> bool {
        match self.mode {
            Mode::Full => true,
            Mode::Example => false,
            Mode::User { explicit, unknown } => {
                let sec = prefix.trim_end_matches('.');
                explicit.has_prefix(prefix)
                    || unknown.sections.contains_key(sec)
                    || unknown.preserved_sections.contains_key(sec)
            }
        }
    }

    fn section(&mut self, name: &str, comment: &str) {
        let _ = writeln!(self.out, "\n## {comment}\n[{name}]");
    }

    fn comment(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        for line in text.lines() {
            let _ = writeln!(self.out, "## {}", line.trim());
        }
    }

    fn line(&mut self, key: &str, literal: &str, active: bool) {
        if !active {
            self.out.push('#');
        }
        let _ = writeln!(self.out, "{key} = {literal}");
    }

    fn always_str(&mut self, _section: &str, key: &str, value: &str, comment: &str) {
        self.comment(comment);
        self.line(key, &toml_str(value), true);
    }

    fn str(&mut self, section: &str, key: &str, value: &str, comment: &str) {
        self.comment(comment);
        let active = self.is_explicit(section, key);
        self.line(key, &toml_str(value), active);
    }

    fn opt_str(&mut self, _section: &str, key: &str, value: Option<&str>, example: &str) {
        match value {
            Some(v) => self.line(key, &toml_str(v), true),
            None => self.line(key, &toml_str(example), false),
        }
    }

    fn str_vec(&mut self, section: &str, key: &str, values: &[String], comment: &str) {
        self.comment(comment);
        let active = self.is_explicit(section, key);
        let items = values
            .iter()
            .map(|item| toml_str(item))
            .collect::<Vec<_>>()
            .join(", ");
        self.line(key, &format!("[{items}]"), active);
    }

    fn bool(&mut self, section: &str, key: &str, value: bool, comment: &str) {
        self.comment(comment);
        let active = self.is_explicit(section, key);
        self.line(key, if value { "true" } else { "false" }, active);
    }

    fn opt_bool(&mut self, section: &str, key: &str, value: Option<bool>, derived: bool) {
        let active = self.is_explicit(section, key) && value.is_some();
        let shown = value.unwrap_or(derived);
        self.line(key, if shown { "true" } else { "false" }, active);
    }

    fn i32(&mut self, section: &str, key: &str, value: i32, comment: &str) {
        self.comment(comment);
        let active = self.is_explicit(section, key);
        self.line(key, &value.to_string(), active);
    }

    fn opt_i32(&mut self, _section: &str, key: &str, value: Option<i32>, example: i32) {
        match value {
            Some(v) => self.line(key, &v.to_string(), true),
            None => self.line(key, &example.to_string(), false),
        }
    }

    fn opt_i8(&mut self, _section: &str, key: &str, value: Option<i8>, example: i8) {
        match value {
            Some(v) => self.line(key, &v.to_string(), true),
            None => self.line(key, &example.to_string(), false),
        }
    }

    fn i64(&mut self, section: &str, key: &str, value: i64, comment: &str) {
        self.comment(comment);
        let active = self.is_explicit(section, key);
        self.line(key, &value.to_string(), active);
    }

    fn u32(&mut self, section: &str, key: &str, value: u32, comment: &str) {
        self.comment(comment);
        let active = self.is_explicit(section, key);
        self.line(key, &value.to_string(), active);
    }

    fn vk(&mut self, section: &str, key: &str, value: crate::types::VirtualKey) {
        let active = self.is_explicit(section, key);
        self.line(key, &toml_str(&value.display_name()), active);
    }

    fn opt_vk(
        &mut self,
        _section: &str,
        key: &str,
        value: Option<crate::types::VirtualKey>,
        example: &str,
    ) {
        match value {
            Some(v) => self.line(key, &toml_str(&v.display_name()), true),
            None => self.line(key, &toml_str(example), false),
        }
    }

    fn unknown_for(&mut self, section: &str) {
        if let Mode::User { unknown, .. } = self.mode {
            if let Some(entries) = unknown.sections.get(section) {
                for (key, value) in entries {
                    let _ = writeln!(
                        self.out,
                        "#~ {} = {}",
                        format_toml_key(key),
                        format_value(value)
                    );
                }
            }
            if let Some(lines) = unknown.preserved_sections.get(section) {
                for line in lines {
                    let _ = writeln!(self.out, "{line}");
                }
            }
        }
    }
}

fn format_toml_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        key.to_owned()
    } else {
        toml::Value::String(key.to_owned()).to_string()
    }
}

fn format_section_header(name: &str) -> String {
    name.split('.')
        .map(format_toml_key)
        .collect::<Vec<_>>()
        .join(".")
}

fn toml_str(value: &str) -> String {
    if value.contains('\\') && !value.contains('\'') && !value.contains('\n') {
        format!("'{value}'")
    } else {
        toml::Value::String(value.to_owned()).to_string()
    }
}

fn format_value(value: &toml::Value) -> String {
    value.to_string()
}
