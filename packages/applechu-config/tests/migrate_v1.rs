use applechu_config::{AimeMode, ControllerMode, LoadedConfig, VirtualKey};

fn active_lines_in_section(toml_text: &str, section: &str) -> Vec<String> {
    let header = format!("[{section}]");
    let mut in_section = false;
    let mut out = Vec::new();
    for line in toml_text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_section = trimmed == header;
            continue;
        }
        if in_section && !trimmed.is_empty() && !trimmed.starts_with('#') {
            out.push(trimmed.to_owned());
        }
    }
    out
}

#[test]
fn migrates_default_keyboard_config_without_active_advanced_entries() {
    let v1 = r#"
ConfigVersion = 1
[Amdaemon]
Enable = true
AutoStart = false
[Dns]
Enable = true
Default = "play.mumur.net"
Aimedb = "aime.mumur.net"
[Keychip]
Enable = true
Id = "A920-40830433437"
[Aime]
Enable = true
[Io4]
Enable = true
[SliderDevice]
Enable = true
[ChuniIo]
Enable = true
[Led]
Enable = true
[Led15093]
Enable = true
[Vfd]
Enable = true
[Window]
Enable = true
Windowed = true
Framed = true
[DisableEncryption]
Enable = true
[DisableTLS]
Enable = true
[Bypass1080p]
Enable = true
[Bypass120hz]
Enable = true
[BypassAppUser]
Enable = true
[PCBID]
Enable = true
[VFS]
Enable = true
[NetEnv]
Enable = true
"#;
    let cfg = LoadedConfig::parse(".", v1).unwrap();
    assert!(cfg.is_valid());
    assert!(cfg.migrated_from_v1);
    assert_eq!(cfg.cabinet.aime, AimeMode::File(None));
    assert_eq!(cfg.cabinet.controller, ControllerMode::Keyboard);
    assert!(!cfg.cabinet.auto_start_amdaemon);
    assert!(cfg.display.windowed);
    assert!(cfg.display.framed);

    let rendered = cfg.to_toml();
    assert!(active_lines_in_section(&rendered, "Advanced").is_empty());

    // 二次解析必须幂等
    let reparsed = LoadedConfig::parse(".", &rendered).unwrap();
    assert!(reparsed.is_valid());
    assert!(!reparsed.migrated_from_v1);
    assert_eq!(reparsed.to_toml(), rendered);
}

#[test]
fn respects_disabled_window_and_chuniio_and_migrates_diff_only() {
    let v1 = r#"
ConfigVersion = 1
[System]
Enable = true
EnableConsole = false
EnableCrashHandler = false
[Dns]
Enable = true
Default = "play.mumur.net"
Aimedb = "aime.mumur.net"
Router = "223.5.5.5"
Startup = "play.mumur.net"
[Keychip]
Enable = true
Id = "A723-50461293437"
[ChuniIo]
Enable = false
Path = "tasoller_plus.dll"
[Io4]
Enable = false
[SliderDevice]
Enable = false
[Led]
Enable = true
[Led15093]
Enable = true
[Vfd]
Enable = true
[Window]
Enable = false
Windowed = true
Framed = false
[PCBID]
Enable = false
[VFS]
Enable = false
[Misc]
Enable = false
[CreditFreeze]
Enable = true
[DisableTimer]
Enable = true
[UnlockAllDifficulty]
Enable = true
[Unlocker]
Enable = true
UnlockChara = false
UnlockNamePlate = false
UnlockSystemVoice = false
UnlockEvent = false
UnlockMapIcon = false
UnlockTrophy = false
[Autoplay]
Enable = true
Hotkey = 0x24
"#;
    let cfg = LoadedConfig::parse(".", v1).unwrap();
    assert!(cfg.is_valid());
    assert_eq!(cfg.cabinet.controller, ControllerMode::Native);
    assert!(!cfg.display.windowed);
    assert!(cfg.display.framed);
    assert!(cfg.gameplay.credit_freeze);
    assert!(cfg.gameplay.disable_song_timer);
    assert!(cfg.gameplay.unlock_all_difficulty);
    assert_eq!(cfg.gameplay.autoplay_key, Some(VirtualKey::new(0x24)));
    assert_eq!(cfg.advanced.led15093, Some(true));
    assert_eq!(cfg.advanced.vfd, Some(true));
    assert_eq!(cfg.advanced.io4, None);
    assert_eq!(cfg.advanced.slider, None);
    assert_eq!(cfg.advanced.led_output, None);
    assert_eq!(cfg.advanced.dns.router, "223.5.5.5");
    assert_eq!(cfg.advanced.dns.startup, "");
    // v1 [Unlocker] Enable = true 时未显式关闭的 UnlockMusic 应按旧默认开启
    assert!(cfg.unlocker.music);
    assert!(!cfg.unlocker.chara);
    assert!(!cfg.unlocker.nameplate);
    assert!(!cfg.unlocker.system_voice);
    assert!(!cfg.unlocker.event);
    assert!(!cfg.unlocker.map_icon);
    assert!(!cfg.unlocker.trophy);

    let rendered = cfg.to_toml();
    let adv_active = active_lines_in_section(&rendered, "Advanced");
    assert!(adv_active.contains(&"Led15093 = true".to_owned()));
    assert!(adv_active.contains(&"Vfd = true".to_owned()));
    assert!(!adv_active.iter().any(|l| l.starts_with("Io4")));
    assert!(!adv_active.iter().any(|l| l.starts_with("Slider")));
    assert!(!adv_active.iter().any(|l| l.starts_with("LedOutput")));
    assert!(active_lines_in_section(&rendered, "Advanced.Dns") == vec!["Router = \"223.5.5.5\""]);
}

#[test]
fn migrates_legacy_sections_and_split_chuniio_and_aime_dll() {
    let v1 = r#"
config_version = 1
[Keychip]
Enable = true
Id = "A723-50461293437"
[General]
enable = true
version_text = "CUSTOM"
[ChuniIo]
enable = true
path32 = "x86.dll"
path64 = "x64.dll"
[Aime]
enable = true
iodll = "aimeio.dll"
[Buttons]
enable = true
test = 112
coin = 115
[Air]
enable = true
air1 = 50
[Unlock120fps]
enable = true
[SkipStartup]
enable = true
"#;
    let cfg = LoadedConfig::parse(".", v1).unwrap();
    assert!(cfg.is_valid());
    assert_eq!(cfg.cabinet.controller, ControllerMode::Split);
    assert_eq!(cfg.cabinet.chuniio32.as_deref(), Some("x86.dll"));
    assert_eq!(cfg.cabinet.chuniio64.as_deref(), Some("x64.dll"));
    assert_eq!(cfg.cabinet.aime, AimeMode::Dll("aimeio.dll".to_owned()));
    assert_eq!(cfg.gameplay.custom_version.as_deref(), Some("CUSTOM"));
    assert_eq!(cfg.cabinet.coin_key, VirtualKey::new(115));
    assert_eq!(cfg.advanced.keys.air[0], VirtualKey::new(50));
    assert!(cfg
        .diagnostics()
        .iter()
        .any(|d| d.message.contains("Unlock120fps")));
    assert!(cfg
        .diagnostics()
        .iter()
        .any(|d| d.message.contains("SkipStartup")));
}

#[test]
fn save_if_needed_creates_v1_backup_before_overwriting() {
    let dir = std::env::temp_dir().join(format!(
        "applechu-migrate-backup-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let v1_text = "ConfigVersion = 1\n[Dns]\nDefault = \"my.server\"\n[Keychip]\nEnable = true\nId = \"A723-50461293437\"\n";
    std::fs::write(dir.join("AppleChu.toml"), v1_text).unwrap();

    let cfg = LoadedConfig::load_from_dir(&dir);
    assert!(cfg.migrated_from_v1);
    assert_eq!(cfg.effective_aimedb(), "my.server");
    let (wrote, backup) = cfg.save_if_needed().unwrap();
    assert!(wrote);
    let backup = backup.unwrap();
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), v1_text);
    assert!(std::fs::read_to_string(dir.join("AppleChu.toml"))
        .unwrap()
        .contains("ConfigVersion = 2"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn migrates_custom_timers_defaults_hide_window_and_unknown_entries() {
    let v1 = r#"
ConfigVersion = 1
OldTopKey = "keep-me"
[Keychip]
Enable = true
Id = "A723-50461293437"
[Amdaemon]
Enable = true
HideWindow = true
[ChuniIo]
Enable = true
Path32 = "only32.dll"
[CustomTimers]
Enable = true
MapSelect = 45
[CustomLegacySection]
Flag = true
"#;
    let cfg = LoadedConfig::parse(".", v1).unwrap();
    assert!(cfg.is_valid());
    assert!(cfg.advanced.hide_amdaemon_window);
    assert_eq!(
        cfg.cabinet.controller,
        ControllerMode::Dll("only32.dll".to_owned())
    );
    assert_eq!(cfg.advanced.map_select_timer, Some(45));
    assert_eq!(cfg.advanced.ticket_select_timer, Some(60));
    assert_eq!(cfg.advanced.course_select_timer, Some(60));

    let rendered = cfg.to_toml();
    assert!(rendered.contains("HideAmdaemonWindow = true"));
    assert!(rendered.contains("#~ OldTopKey = \"keep-me\""));
    assert!(rendered.contains("#[CustomLegacySection]"));
    assert!(rendered.contains("#~ Flag = true"));
}

#[test]
fn migrates_legacy_integer_and_string_booleans() {
    let v1 = r#"
ConfigVersion = 1
[Keychip]
Enable = true
Id = "A723-50461293437"
[VFS]
Enable = 0
[Misc]
Enable = "false"
[FpsDisplay]
Enable = 1
[SkipWarning]
Enable = "true"
"#;
    let cfg = LoadedConfig::parse(".", v1).unwrap();
    assert!(cfg.is_valid());
    assert!(!cfg.advanced.vfs);
    assert!(!cfg.advanced.misc);
    assert!(cfg.display.show_fps);
    assert!(cfg.gameplay.skip_warning);
}

#[test]
fn migrates_v1_with_missing_or_placeholder_keychip_as_invalid() {
    let dir = std::env::temp_dir().join(format!(
        "applechu-migrate-bad-keychip-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let v1_placeholder = "ConfigVersion = 1\n[Keychip]\nEnable = true\nId = \"这里填狗号\"\n";
    std::fs::write(dir.join("AppleChu.toml"), v1_placeholder).unwrap();
    let cfg = LoadedConfig::load_from_dir(&dir);
    assert!(cfg.migrated_from_v1);
    assert!(!cfg.is_valid());
    assert!(cfg.errors().iter().any(|d| d.message.contains("Keychip")));
    let (wrote, backup) = cfg.save_if_needed().unwrap();
    assert!(!wrote);
    assert!(backup.is_none());
    assert_eq!(
        std::fs::read_to_string(dir.join("AppleChu.toml")).unwrap(),
        v1_placeholder
    );

    let missing_id =
        LoadedConfig::parse(".", "ConfigVersion = 1\n[Dns]\nDefault = \"a\"\n").unwrap();
    assert!(!missing_id.is_valid());
    assert!(missing_id
        .errors()
        .iter()
        .any(|d| d.message.contains("未填写")));

    let disabled_kc =
        LoadedConfig::parse(".", "ConfigVersion = 1\n[Keychip]\nEnable = false\n").unwrap();
    assert!(disabled_kc.is_valid());

    let _ = std::fs::remove_dir_all(&dir);
}
