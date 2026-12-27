use applechu_config::{AimeMode, CabinetMode, ControllerMode, LoadedConfig, VirtualKey};

#[test]
fn migrates_sdhd245_sample_diff_only_and_keeps_aimedb_empty() {
    let ini = r#"
[vfs]
amfs=amfs
option=../option
appdata=appdata

[aime]
enable=1
aimePath=DEVICE\aime.txt
highBaud=1

[vfd]
enable=1

[dns]
default=play.mumur.net
; AimeDB=aime.mumur.net

[netenv]
enable=1
addrSuffix=11

[keychip]
subnet=192.168.139.0
ID=A208-10639053437

[system]
enable=1
freeplay=1
dipsw1=1
dipsw2=0
dipsw3=0

[gfx]
enable=1
windowed=1
framed=1
monitor=0

[led15093]
enable=1

[led]
cabLedOutputPipe=1
cabLedOutputSerial=0
controllerLedOutputPipe=1
controllerLedOutputSerial=0
controllerLedOutputOpeNITHM=0

[aimeio]
; path=

[chuniio]
path=

[io3]
test=0x39
service=0x38
coin=0x7D
ir=0x20

[slider]
enable=1
"#;

    let cfg = LoadedConfig::from_segatools_ini(".", ini);
    assert!(cfg.is_valid(), "诊断: {:?}", cfg.diagnostics());
    assert_eq!(cfg.server.default, "play.mumur.net");
    assert_eq!(cfg.server.aimedb, None);
    assert_eq!(cfg.effective_aimedb(), "play.mumur.net");
    assert_eq!(cfg.server.keychip, "A208-10639053437");
    assert_eq!(cfg.cabinet.mode, CabinetMode::Sp);
    assert!(!cfg.cabinet.lan_slave);
    assert_eq!(cfg.cabinet.aime, AimeMode::File(None));
    assert_eq!(cfg.cabinet.controller, ControllerMode::Keyboard);
    assert_eq!(cfg.cabinet.test_key, VirtualKey::new(0x39));
    assert_eq!(cfg.cabinet.service_key, VirtualKey::new(0x38));
    assert_eq!(cfg.cabinet.coin_key, VirtualKey::new(0x7D));
    assert_eq!(cfg.advanced.amfs, None);
    assert_eq!(cfg.advanced.appdata, None);
    assert_eq!(cfg.advanced.option, None);
    assert!(cfg.display.windowed);
    assert!(cfg.display.framed);
    assert!(cfg.gameplay.free_play);

    let toml = cfg.to_toml();
    assert!(toml.contains("Default = \"play.mumur.net\""));
    assert!(toml.contains("#Aimedb = \"\""));
    assert!(!toml.contains("aime.mumur.net"));
    assert!(toml.contains("Aime = \"file\""));
    assert!(toml.contains("Controller = \"keyboard\""));
    assert!(toml.contains("TestKey = \"Alpha9\""));
    assert!(toml.contains("ServiceKey = \"Alpha8\""));
    assert!(toml.contains("CoinKey = \"F14\""));
    assert!(toml.contains("Windowed = true"));
    assert!(toml.contains("FreePlay = true"));

    let reparsed = LoadedConfig::parse(".", &toml).unwrap();
    assert_eq!(reparsed.cabinet.test_key, VirtualKey::new(0x39));
    assert_eq!(reparsed.cabinet.service_key, VirtualKey::new(0x38));
    // 与默认一致的项不应作为非注释行写入
    assert!(!toml.contains("\nFramed = true"));
    assert!(!toml.contains("\nMode = \"SP\""));
    assert!(!toml.contains("\nAmfs = \"amfs\""));
    assert!(!toml.contains("\nOption = \"../option\""));
    assert!(!toml.contains("\nSubnet = \"192.168.139.0\""));
    assert!(!cfg.explicit.has_prefix("Advanced."));
    let advanced_tail = toml.split("[Advanced]").nth(1).unwrap_or("");
    assert!(
        advanced_tail.lines().all(|line| {
            let t = line.trim();
            t.is_empty() || t.starts_with('#')
        }),
        "不应有非注释的 [Advanced] 项: {advanced_tail}"
    );
}

#[test]
fn migrates_dist_template_defaults_and_empty_vfs_paths() {
    let ini = "\u{feff}[vfs]\namfs=\noption=\nappdata=\n[dns]\ndefault=127.0.0.1\n[keychip]\nid=A69E-01A88888888\n[system]\nenable=1\nfreeplay=0\ndipsw1=1\ndipsw2=1\ndipsw3=1\n[gfx]\nenable=1\nwindowed=1\nframed=0\nmonitor=0\ndpiAware=1\n[io3]\ntest=0x70\nservice=0x71\ncoin=0x72\nir=0x20\n";

    let cfg = LoadedConfig::from_segatools_ini(".", ini);
    assert!(cfg.is_valid(), "诊断: {:?}", cfg.diagnostics());
    assert_eq!(cfg.server.default, "127.0.0.1");
    assert_eq!(cfg.cabinet.mode, CabinetMode::Cvt);
    assert_eq!(cfg.advanced.amfs, None);
    assert_eq!(cfg.advanced.effective_amfs(), "amfs");
    assert_eq!(cfg.advanced.option, None);
    assert_eq!(cfg.advanced.appdata, None);
    assert_eq!(cfg.advanced.effective_appdata(), "appdata");
    assert!(cfg.display.windowed);
    assert!(!cfg.display.framed);
    assert!(cfg.display.dpi_aware);

    let toml = cfg.to_toml();
    assert!(toml.contains("Mode = \"CVT\""));
    assert!(toml.contains("Framed = false"));
    assert!(toml.contains("DpiAware = true"));
    assert!(!cfg.explicit.has_prefix("Advanced."));
    let advanced_tail = toml.split("[Advanced]").nth(1).unwrap_or("");
    assert!(advanced_tail.lines().all(|line| {
        let t = line.trim();
        t.is_empty() || t.starts_with('#')
    }));
}

#[test]
fn migrates_legacy_keys_sections_and_com_redirect() {
    let ini = r#"
[vfs]
amfs=custom_amfs
option=option
redirection0from=\\.\COM4
redirection0to=\\.\COM7

[aime]
enable=0

[gpio]
enable=1
freeplay=1
dipsw1=0
dipsw2=1

[io4]
enable=0
test=115
service=116
coin=117
foreground=0

[slider]
enable=0

[led15093]
enable=1
port0=20
port1=21
boardNumber=15093-06
chipNumber=6710

[led]
serialPort=\\.\COM9
serialBaud=115200
controllerLedOutputOpeNITHM=1

[misc]
path=DEVICE\MyNext.txt

[clock]
timezone=0
writeable=1

[openssl]
override=1

[dns]
default=play.example.com
aimedb=aime.example.com
startup=startup.example.com
replaceHost=0
aimedbPort=22345

[keychip]
id=A69E-01A88888888
"#;

    let cfg = LoadedConfig::from_segatools_ini(".", ini);
    assert!(cfg.is_valid(), "诊断: {:?}", cfg.diagnostics());
    assert_eq!(cfg.cabinet.aime, AimeMode::ComRedirect(7));
    assert_eq!(cfg.cabinet.mode, CabinetMode::Cvt);
    assert!(cfg.cabinet.lan_slave);
    assert_eq!(cfg.cabinet.controller, ControllerMode::Native);
    // led15093 显式启用，与 native 推导的 false 不同，必须写入覆写
    assert_eq!(cfg.advanced.led15093, Some(true));
    assert_eq!(cfg.advanced.io4, None);
    assert_eq!(cfg.advanced.slider, None);
    assert_eq!(cfg.cabinet.test_key, VirtualKey::new(115));
    assert_eq!(cfg.cabinet.service_key, VirtualKey::new(116));
    assert_eq!(cfg.cabinet.coin_key, VirtualKey::new(117));
    assert_eq!(cfg.advanced.amfs.as_deref(), Some("custom_amfs"));
    assert_eq!(cfg.advanced.option.as_deref(), Some("option"));
    assert_eq!(cfg.advanced.hardware.led_port0, 20);
    assert_eq!(cfg.advanced.hardware.led_port1, 21);
    assert_eq!(cfg.advanced.hardware.led_serial_port, "COM9");
    assert_eq!(cfg.advanced.hardware.led_serial_baud, 115_200);
    assert!(cfg.advanced.hardware.led_controller_openithm);
    assert_eq!(
        cfg.advanced.platform.misc_next_process,
        r"DEVICE\MyNext.txt"
    );
    assert_eq!(cfg.advanced.platform.clock_timezone, "real");
    assert!(cfg.advanced.platform.clock_writeable);
    assert!(cfg.advanced.platform.openssl_force_legacy_sha);
    assert_eq!(cfg.server.aimedb.as_deref(), Some("aime.example.com"));
    assert_eq!(cfg.advanced.dns.startup, "startup.example.com");
    assert!(!cfg.advanced.dns.replace_host);
    assert_eq!(cfg.advanced.dns.aimedb_port, 22345);

    let toml = cfg.to_toml();
    assert!(toml.contains("Aime = \"com7\""));
    assert!(toml.contains("Controller = \"native\""));
    assert!(toml.contains("Led15093 = true"));
    // boardNumber / chipNumber trim 后与默认值相等，不应写入非注释行
    assert!(!toml.contains("\nLedBoardNumber ="));
    assert!(!toml.contains("\nLedChipNumber ="));
    // io4 已关闭，foreground 不应迁移
    assert!(!toml.contains("\nIo4Foreground ="));
}

#[test]
fn migrates_chuniio_and_aimeio_modes() {
    let single_ini = r#"
[dns]
default=play.example.com
aimedb=play.example.com
[keychip]
id=A69E-01A88888888
[aime]
enable=1
aimePath=DEVICE\my_card.txt
[aimeio]
path=custom_aime.dll
[chuniio]
path=tasoller_plus.dll
[led15093]
portNo1=12
portNo2=13
"#;
    let cfg = LoadedConfig::from_segatools_ini(".", single_ini);
    assert!(cfg.is_valid());
    assert_eq!(cfg.server.aimedb, None);
    assert_eq!(
        cfg.cabinet.aime,
        AimeMode::Dll("custom_aime.dll".to_owned())
    );
    assert_eq!(
        cfg.cabinet.controller,
        ControllerMode::Dll("tasoller_plus.dll".to_owned())
    );
    assert_eq!(cfg.advanced.hardware.led_port0, 12);
    assert_eq!(cfg.advanced.hardware.led_port1, 13);

    let split_ini = r#"
[dns]
default=play.example.com
[keychip]
id=A69E-01A88888888
[aime]
enable=1
aimePath=DEVICE\alt.txt
[chuniio]
path32=io_x86.dll
path64=io_x64.dll
"#;
    let split = LoadedConfig::from_segatools_ini(".", split_ini);
    assert!(split.is_valid());
    assert_eq!(
        split.cabinet.aime,
        AimeMode::File(Some(r"DEVICE\alt.txt".to_owned()))
    );
    assert_eq!(split.cabinet.controller, ControllerMode::Split);
    assert_eq!(split.cabinet.chuniio32.as_deref(), Some("io_x86.dll"));
    assert_eq!(split.cabinet.chuniio64.as_deref(), Some("io_x64.dll"));
}

#[test]
fn migrates_missing_keychip_can_write_rendered_atomic() {
    let dir = std::env::temp_dir().join(format!("applechu-segatools-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("segatools.ini"),
        "[dns]\ndefault=play.example.com\n",
    )
    .unwrap();

    let cfg = LoadedConfig::load_segatools_from_dir(&dir).unwrap();
    assert!(!cfg.is_valid());
    cfg.write_rendered_atomic().unwrap();
    let written = std::fs::read_to_string(dir.join("AppleChu.toml")).unwrap();
    assert!(written.contains("Default = \"play.example.com\""));
    assert!(written.contains("Keychip = \"\""));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn disabled_vfs_ignores_com_redirect() {
    let ini = r#"
[vfs]
enable=0
redirection0from=\\.\COM4
redirection0to=\\.\COM7

[aime]
enable=0

[keychip]
id=A69E-01A88888888
"#;

    let cfg = LoadedConfig::from_segatools_ini(".", ini);
    assert!(cfg.is_valid(), "诊断: {:?}", cfg.diagnostics());
    assert!(!cfg.advanced.vfs);
    assert_eq!(cfg.cabinet.aime, AimeMode::Com);
}
