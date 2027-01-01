use applechu_config::{
    compare_build_ids, extract_build_id_from_bytes, is_valid_keychip, parse_build_id,
    render_example_toml, render_full_toml, render_initial_toml, verify_dll_consistency,
    verify_dll_consistency_with_embedded, AimeMode, CabinetMode, ControllerMode, DiagnosticLevel,
    DllStatus, DllVersionRelation, LoadedConfig, ParsedBuildId, VirtualKey, BUILD_ID,
    BUILD_MARKER_BYTES,
};

const TEST_KEYCHIP: &str = "A69E-01A88888888";

#[test]
fn virtual_key_parses_all_forms_and_never_renders_decimal() {
    let hex = VirtualKey::parse_value(&toml::Value::String("0x70".to_owned())).unwrap();
    let dec_int = VirtualKey::parse_value(&toml::Value::Integer(112)).unwrap();
    let named = VirtualKey::parse_value(&toml::Value::String("f1".to_owned())).unwrap();
    assert_eq!(hex, dec_int);
    assert_eq!(named, dec_int);
    assert_eq!(hex.display_name(), "F1");

    let exotic = VirtualKey::parse_value(&toml::Value::String("0xE2".to_owned())).unwrap();
    assert_eq!(exotic.display_name(), "0xE2");

    let cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Cabinet]\nTestKey = 0x70\nServiceKey = 113\nCoinKey = \"f3\"\n[Gameplay]\nAutoplayKey = 0x24\nRestartSongKey = 0xE2\nSkipSongKey = \"f6\"\nEndPlayKey = 0x76\n",
    )
    .unwrap();
    assert!(cfg.is_valid());
    let rendered = cfg.to_toml();
    assert!(rendered.contains("TestKey = \"F1\""));
    assert!(rendered.contains("ServiceKey = \"F2\""));
    assert!(rendered.contains("CoinKey = \"F3\""));
    assert!(rendered.contains("AutoplayKey = \"Home\""));
    assert!(rendered.contains("RestartSongKey = \"0xE2\""));
    assert!(rendered.contains("SkipSongKey = \"F6\""));
    assert!(rendered.contains("EndPlayKey = \"F7\""));
    assert!(!rendered.contains("= 112"));
    assert!(!rendered.contains("= 113"));
    assert!(!rendered.contains("= 36"));
}

#[test]
fn aime_mode_parsing_and_validation() {
    assert_eq!(AimeMode::parse_str("com").unwrap(), AimeMode::Com);
    assert_eq!(
        AimeMode::parse_str("COM4").unwrap(),
        AimeMode::ComRedirect(4)
    );
    assert_eq!(
        AimeMode::parse_str("com12").unwrap(),
        AimeMode::ComRedirect(12)
    );
    assert_eq!(AimeMode::parse_str("file").unwrap(), AimeMode::File(None));
    assert_eq!(
        AimeMode::parse_str(r"DEVICE\my_aime.txt").unwrap(),
        AimeMode::File(Some(r"DEVICE\my_aime.txt".to_owned()))
    );
    assert_eq!(
        AimeMode::parse_str("aimeio.dll").unwrap(),
        AimeMode::Dll("aimeio.dll".to_owned())
    );
    assert!(AimeMode::parse_str("com0").is_err());
    assert!(AimeMode::parse_str("com256").is_err());
    assert!(AimeMode::parse_str("invalid").is_err());
}

#[test]
fn controller_mode_and_hardware_derivation() {
    assert_eq!(
        ControllerMode::parse_str("keyboard").unwrap(),
        ControllerMode::Keyboard
    );
    assert_eq!(
        ControllerMode::parse_str("NATIVE").unwrap(),
        ControllerMode::Native
    );
    assert_eq!(
        ControllerMode::parse_str("split").unwrap(),
        ControllerMode::Split
    );
    assert_eq!(
        ControllerMode::parse_str("tasoller_plus.dll").unwrap(),
        ControllerMode::Dll("tasoller_plus.dll".to_owned())
    );
    assert!(ControllerMode::parse_str("foo").is_err());

    let native = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Cabinet]\nController = \"native\"\n",
    )
    .unwrap();
    assert!(native.is_valid());
    assert!(!native.effective_io4());
    assert!(!native.effective_slider());
    assert!(!native.effective_led15093());
    assert!(!native.effective_vfd());
    assert!(!native.effective_led_output());

    let half_native = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Cabinet]\nController = \"native\"\n[Advanced]\nLed15093 = true\n",
    )
    .unwrap();
    assert!(half_native.is_valid());
    assert!(!half_native.effective_io4());
    assert!(!half_native.effective_slider());
    assert!(half_native.effective_led15093());
    assert!(half_native.effective_led_output());

    let cvt = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Cabinet]\nMode = \"CVT\"\n",
    )
    .unwrap();
    assert_eq!(cvt.cabinet.mode, CabinetMode::Cvt);
    assert!(!cvt.effective_vfd());
}

#[test]
fn aimedb_removed_falls_back_to_default_and_never_restores_munet_host() {
    let initial = render_initial_toml();
    assert!(initial.contains("Aimedb = \"aime.mumur.net\""));

    let custom = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nDefault = \"play.example.com\"\nKeychip = \"A69E-01A88888888\"\n",
    )
    .unwrap();
    assert!(custom.is_valid());
    assert_eq!(custom.server.aimedb, None);
    assert_eq!(custom.effective_aimedb(), "play.example.com");
    let rendered = custom.to_toml();
    assert!(rendered.contains("#Aimedb = \"\""));
    assert!(!rendered.contains("aime.mumur.net"));
}

#[test]
fn unknown_keys_warn_and_preserve_as_tilde_comments() {
    let cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\nTopTypo = 123\n\"bad.top key\" = true\n[Server]\nDefault = \"play.example.com\"\nKeychip = \"A69E-01A88888888\"\nTypoKey = \"abc\"\n\"spaced key\" = 7\n[LegacyStuff]\nFoo = true\n",
    )
    .unwrap();
    assert!(cfg.is_valid());
    assert!(!cfg.diagnostics().is_empty());
    assert!(cfg
        .diagnostics()
        .iter()
        .all(|d| d.level == DiagnosticLevel::Warning));
    let rendered = cfg.to_toml();
    assert!(rendered.contains("#~ TopTypo = 123"));
    assert!(rendered.contains("#~ \"bad.top key\" = true"));
    assert!(rendered.contains("#~ TypoKey = \"abc\""));
    assert!(rendered.contains("#~ \"spaced key\" = 7"));
    assert!(rendered.contains("#[LegacyStuff]"));
    assert!(rendered.contains("#~ Foo = true"));

    // 多次加载渲染后 #~ 注释仍应保留
    let cfg2 = LoadedConfig::parse(".", &rendered).unwrap();
    assert!(cfg2.is_valid());
    let rendered2 = cfg2.to_toml();
    assert!(rendered2.contains("#~ TopTypo = 123"));
    assert!(rendered2.contains("#~ \"bad.top key\" = true"));
    assert!(rendered2.contains("#~ TypoKey = \"abc\""));
    assert!(rendered2.contains("#~ \"spaced key\" = 7"));
    assert!(rendered2.contains("#[LegacyStuff]"));
    assert!(rendered2.contains("#~ Foo = true"));
}

#[test]
fn invalid_values_and_split_without_dlls_fail_validation() {
    let bad_split = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Cabinet]\nController = \"split\"\n",
    )
    .unwrap();
    assert!(!bad_split.is_valid());

    let half_split = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Cabinet]\nController = \"split\"\nChuniIo32 = \"a.dll\"\n",
    )
    .unwrap();
    assert!(!half_split.is_valid());

    let bad_tracks =
        LoadedConfig::parse(".", "ConfigVersion = 2\n[Gameplay]\nMaxTracks = 0\n").unwrap();
    assert!(!bad_tracks.is_valid());

    let bad_pcbid = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Advanced]\nPcbidSerial = \"SHORT\"\n",
    )
    .unwrap();
    assert!(!bad_pcbid.is_valid());

    let disabled_pcbid = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Advanced]\nPcbid = false\nPcbidSerial = \"SHORT\"\n",
    )
    .unwrap();
    assert!(disabled_pcbid.is_valid());

    let future_ver = LoadedConfig::parse(".", "ConfigVersion = 99\n").unwrap();
    assert!(!future_ver.is_valid());

    let zero_ver = LoadedConfig::parse(".", "ConfigVersion = 0\n").unwrap();
    assert!(!zero_ver.is_valid());

    let neg_ver = LoadedConfig::parse(".", "ConfigVersion = -1\n").unwrap();
    assert!(!neg_ver.is_valid());

    let dup_key = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Display]\nShowFps = true\nshow_fps = false\n",
    )
    .unwrap();
    assert!(!dup_key.is_valid());
}

#[test]
fn virtual_key_alpha_keypad_and_roundtrip() {
    for d in 0u8..=9 {
        let digit = d.to_string();
        let vk = VirtualKey::new(0x30 + d);
        let alpha = format!("Alpha{d}");
        assert_eq!(VirtualKey::parse_str(&digit), Some(vk));
        assert_eq!(VirtualKey::parse_str(&alpha), Some(vk));
        assert_eq!(VirtualKey::parse_str(&format!("Digit{d}")), Some(vk));
        assert_eq!(VirtualKey::parse_str(&format!("D{d}")), Some(vk));
        assert_eq!(vk.display_name(), alpha);

        let kp = VirtualKey::new(0x60 + d);
        let keypad = format!("Keypad{d}");
        assert_eq!(VirtualKey::parse_str(&keypad), Some(kp));
        assert_eq!(VirtualKey::parse_str(&format!("Numpad{d}")), Some(kp));
        assert_eq!(kp.display_name(), keypad);
    }
    assert_eq!(
        VirtualKey::parse_str("VK_NUMPAD1"),
        Some(VirtualKey::new(0x61))
    );

    let keypad_ops = [
        (0x6A, "KeypadMultiply", &["NumpadMultiply", "Multiply"][..]),
        (0x6B, "KeypadPlus", &["NumpadPlus", "NumpadAdd", "Add"][..]),
        (
            0x6D,
            "KeypadMinus",
            &["NumpadMinus", "NumpadSubtract", "Subtract"][..],
        ),
        (
            0x6E,
            "KeypadPeriod",
            &["NumpadPeriod", "NumpadDecimal", "Decimal"][..],
        ),
        (0x6F, "KeypadDivide", &["NumpadDivide", "Divide"][..]),
    ];
    for (code, display, aliases) in keypad_ops {
        let vk = VirtualKey::new(code);
        assert_eq!(vk.display_name(), display);
        assert_eq!(VirtualKey::parse_str(display), Some(vk));
        for alias in aliases {
            assert_eq!(VirtualKey::parse_str(alias), Some(vk));
        }
    }

    assert_eq!(VirtualKey::parse_str("None"), Some(VirtualKey::new(0x00)));
    assert_eq!(VirtualKey::parse_str("0x00"), Some(VirtualKey::new(0x00)));
    assert_eq!(
        VirtualKey::parse_value(&toml::Value::Integer(0)),
        Some(VirtualKey::new(0x00))
    );
    assert_eq!(VirtualKey::new(0x00).display_name(), "0x00");
    assert_eq!(VirtualKey::parse_str("112"), None);

    let cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Cabinet]\nTestKey = 0x31\n",
    )
    .unwrap();
    let rendered = cfg.to_toml();
    assert!(rendered.contains("TestKey = \"Alpha1\""));
    let reparsed = LoadedConfig::parse(".", &rendered).unwrap();
    assert_eq!(reparsed.cabinet.test_key, VirtualKey::new(0x31));

    for code in 0u8..=255 {
        let vk = VirtualKey::new(code);
        assert_eq!(
            VirtualKey::parse_str(&vk.display_name()),
            Some(vk),
            "roundtrip failed for 0x{code:02X} ({})",
            vk.display_name()
        );
    }
}

#[test]
fn hide_amdaemon_window_lives_in_advanced() {
    let cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Advanced]\nHideAmdaemonWindow = true\n",
    )
    .unwrap();
    assert!(cfg.is_valid());
    assert!(cfg.advanced.hide_amdaemon_window);
    assert!(cfg.to_toml().contains("HideAmdaemonWindow = true"));
}

#[test]
fn example_and_full_templates_roundtrip_cleanly() {
    let example = render_example_toml();
    let full = render_full_toml();
    assert!(!example.contains("[Advanced.Hardware]"));
    assert!(full.contains("[Advanced.Hardware]"));
    assert!(full.contains("[Advanced.Keys]"));
    assert!(!example.contains("Unlock120fps"));
    assert!(!example.contains("FrameLock"));
    assert!(!example.contains("SkipStartup"));
    assert!(!full.contains("Unlock120fps"));
    assert!(!full.contains("FrameLock"));
    assert!(!full.contains("SkipStartup"));
    assert!(example.contains("D3D9Ex = false"));
    assert!(full.contains("D3D9Ex = false"));
    assert!(example.contains("NativeHighRes = false"));
    assert!(full.contains("NativeHighRes = false"));

    let parsed_example = LoadedConfig::parse(".", &example).unwrap();
    assert!(parsed_example.is_valid());
    assert!(parsed_example.diagnostics().is_empty());
    assert!(!parsed_example.display.d3d9ex);
    assert!(!parsed_example.display.native_high_res);

    let parsed_full = LoadedConfig::parse(".", &full).unwrap();
    assert!(parsed_full.is_valid());
    assert!(parsed_full.diagnostics().is_empty());
    assert!(!parsed_full.display.d3d9ex);
    assert!(!parsed_full.display.native_high_res);
}

#[test]
fn d3d9ex_display_option_parses_and_roundtrips() {
    let raw =
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Display]\nD3D9Ex = true\n";
    let cfg = LoadedConfig::parse(".", raw).unwrap();
    assert!(cfg.is_valid());
    assert!(cfg.diagnostics().is_empty());
    assert!(cfg.display.d3d9ex);
    assert!(cfg.to_toml().contains("D3D9Ex = true"));
}

#[test]
fn native_high_res_display_option_parses_and_roundtrips() {
    let raw =
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Display]\nNativeHighRes = true\n";
    let cfg = LoadedConfig::parse(".", raw).unwrap();
    assert!(cfg.is_valid());
    assert!(cfg.diagnostics().is_empty());
    assert!(cfg.display.native_high_res);
    assert!(cfg.to_toml().contains("NativeHighRes = true"));
}

#[test]
fn keychip_validation_rejects_missing_empty_and_bad_format() {
    assert!(is_valid_keychip("A69E-01A88888888"));
    assert!(is_valid_keychip("A723-50461293437"));
    assert!(!is_valid_keychip(""));
    assert!(!is_valid_keychip("这里填狗号"));
    assert!(!is_valid_keychip("A69E01A88888888"));
    assert!(!is_valid_keychip("A69E-01A8888888"));
    assert!(!is_valid_keychip("A69E-01A888888888"));
    assert!(!is_valid_keychip("a69e-01a88888888"));
    assert!(!is_valid_keychip(" A69E-01A88888888"));
    assert!(!is_valid_keychip("A69E-01A88888888 "));

    let missing = LoadedConfig::parse(".", "ConfigVersion = 2\n").unwrap();
    assert!(!missing.is_valid());
    assert!(missing
        .errors()
        .iter()
        .any(|d| d.message.contains("未填写")));

    for bad in [
        "",
        "   ",
        "这里填狗号",
        "A69E01A88888888",
        "A69E-01A8888888",
        "A69E-01A888888888",
        "a69e-01a88888888",
        " A69E-01A88888888 ",
    ] {
        let cfg = LoadedConfig::parse(
            ".",
            &format!("ConfigVersion = 2\n[Server]\nKeychip = \"{bad}\"\n"),
        )
        .unwrap();
        assert!(!cfg.is_valid(), "应拒绝无效狗号: {bad:?}");
        assert!(cfg.errors().iter().any(|d| d.message.contains("Keychip")));
    }

    for good in ["A69E-01A88888888", "A723-50461293437"] {
        let cfg = LoadedConfig::parse(
            ".",
            &format!("ConfigVersion = 2\n[Server]\nKeychip = \"{good}\"\n"),
        )
        .unwrap();
        assert!(cfg.is_valid(), "应接受合法狗号: {good}");
    }

    let disabled = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"\"\n[Advanced.Keychip]\nEnable = false\n",
    )
    .unwrap();
    assert!(disabled.is_valid());
}

#[test]
fn save_if_needed_skips_unchanged_and_backs_up_v1() {
    let dir = std::env::temp_dir().join(format!("applechu-config-v2-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mut cfg = LoadedConfig::load_from_dir(&dir);
    assert!(cfg.created_new);
    assert!(!cfg.is_valid());
    assert!(cfg.write_initial_if_missing().unwrap());
    assert!(!cfg.write_initial_if_missing().unwrap());
    let (wrote_invalid, _) = cfg.save_if_needed().unwrap();
    assert!(!wrote_invalid);

    let initial_text = std::fs::read_to_string(dir.join("AppleChu.toml")).unwrap();
    assert!(initial_text.contains("Keychip = \"\""));
    assert!(!initial_text.contains(&format!("Keychip = \"{TEST_KEYCHIP}\"")));

    cfg.config.server.keychip = TEST_KEYCHIP.to_owned();
    cfg.validate();
    assert!(cfg.is_valid());
    let (wrote, backup) = cfg.save_if_needed().unwrap();
    assert!(wrote);
    assert!(backup.is_none());

    let cfg2 = LoadedConfig::load_from_dir(&dir);
    assert!(cfg2.is_valid());
    assert!(!cfg2.created_new);
    assert!(!cfg2.migrated_from_v1);
    let (wrote2, _) = cfg2.save_if_needed().unwrap();
    assert!(!wrote2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_id_marker_extraction_and_dll_consistency_report() {
    let mut fake_pe = vec![0u8; 128];
    fake_pe.extend_from_slice(BUILD_MARKER_BYTES);
    fake_pe.extend_from_slice(&[0u8; 32]);
    assert_eq!(
        extract_build_id_from_bytes(&fake_pe).as_deref(),
        Some(BUILD_ID)
    );
    assert_eq!(extract_build_id_from_bytes(b"no marker here"), None);

    let dir = std::env::temp_dir().join(format!("applechu-build-id-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 全部缺失
    let report = verify_dll_consistency(&dir);
    assert!(report.has_missing());
    assert!(!report.has_mismatch());
    assert!(!report.is_ok());

    // winhttp 匹配，winmm 为旧版无标记 DLL
    std::fs::write(dir.join("winhttp.dll"), &fake_pe).unwrap();
    std::fs::write(dir.join("winmm.dll"), b"old dll without marker").unwrap();
    let report = verify_dll_consistency(&dir);
    assert_eq!(report.winhttp, DllStatus::Matched);
    assert_eq!(report.winmm, DllStatus::Mismatch { found: None });
    assert!(report.has_mismatch());

    // winmm 指纹不一致
    std::fs::write(
        dir.join("winmm.dll"),
        b"xxAPPLECHU_BUILD_ID=2.0.0+deadbeef\0yy",
    )
    .unwrap();
    let report = verify_dll_consistency(&dir);
    assert_eq!(
        report.winmm,
        DllStatus::Mismatch {
            found: Some("2.0.0+deadbeef".to_owned())
        }
    );

    // 全部匹配
    std::fs::write(dir.join("winmm.dll"), &fake_pe).unwrap();
    let report = verify_dll_consistency(&dir);
    assert!(report.is_ok());

    let err_report = applechu_config::DllConsistencyReport {
        expected: BUILD_ID.to_owned(),
        winhttp: DllStatus::ReadError("permission denied".to_owned()),
        winmm: DllStatus::Matched,
    };
    assert!(err_report.has_read_error());
    assert_eq!(
        err_report.read_errors(),
        vec![("winhttp.dll", "permission denied")]
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_id_parsing_comparison_and_embedded_byte_verification() {
    let parsed_new = parse_build_id("2.1.0+1766400000+0123456789abcdef").unwrap();
    assert_eq!(
        parsed_new,
        ParsedBuildId {
            semver: (2, 1, 0),
            timestamp: Some(1_766_400_000),
            hash: "0123456789abcdef".to_owned(),
        }
    );
    let parsed_old = parse_build_id("2.1.0+deadbeef").unwrap();
    assert_eq!(parsed_old.timestamp, None);
    assert_eq!(parsed_old.semver, (2, 1, 0));
    assert!(parse_build_id("invalid").is_none());

    let embedded = "2.1.0+1766400000+aaaaaaaaaaaaaaaa";
    // 无标记视为 Unknown
    assert_eq!(
        compare_build_ids(embedded, None),
        DllVersionRelation::Unknown
    );
    assert_eq!(
        compare_build_ids(embedded, Some("not-a-build-id")),
        DllVersionRelation::Unknown
    );
    // 没带时间戳的旧版 AppleChu 提示更新（Older）
    assert_eq!(
        compare_build_ids(embedded, Some("2.1.0+deadbeef")),
        DllVersionRelation::Older
    );
    // 更小 / 更大 semver
    assert_eq!(
        compare_build_ids(embedded, Some("2.0.9+9999999999+bbbbbbbb")),
        DllVersionRelation::Older
    );
    assert_eq!(
        compare_build_ids(embedded, Some("2.2.0+1000+bbbbbbbb")),
        DllVersionRelation::Newer
    );
    // 同 semver 比较时间戳
    assert_eq!(
        compare_build_ids(embedded, Some("2.1.0+1766399999+bbbbbbbb")),
        DllVersionRelation::Older
    );
    assert_eq!(
        compare_build_ids(embedded, Some("2.1.0+1766400001+bbbbbbbb")),
        DllVersionRelation::Newer
    );
    assert_eq!(
        compare_build_ids(embedded, Some("2.1.0+1766400000+bbbbbbbb")),
        DllVersionRelation::Different
    );

    let dir = std::env::temp_dir().join(format!("applechu-embed-cmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let emb_http = b"MZ-APPLECHU_BUILD_ID=2.1.0+1766400000+1111\0-v1".to_vec();
    let emb_mm = b"MZ-APPLECHU_BUILD_ID=2.1.0+1766400000+1111\0-mm1".to_vec();

    let report_missing = verify_dll_consistency_with_embedded(&dir, Some(&emb_http), Some(&emb_mm));
    assert!(report_missing.both_missing());
    assert_eq!(
        report_missing.missing_names(),
        vec!["winhttp.dll", "winmm.dll"]
    );

    // 相同指纹但字节不同也应识别为 Mismatch(Different)
    let mut disk_http = emb_http.clone();
    disk_http.push(b'!');
    std::fs::write(dir.join("winhttp.dll"), &disk_http).unwrap();
    std::fs::write(dir.join("winmm.dll"), &emb_mm).unwrap();
    let report_diff = verify_dll_consistency_with_embedded(&dir, Some(&emb_http), Some(&emb_mm));
    assert!(!report_diff.is_ok());
    assert_eq!(
        report_diff.overall_mismatch_relation(),
        Some(DllVersionRelation::Different)
    );
    assert_eq!(report_diff.affected_names(), vec!["winhttp.dll"]);

    // 字节完全一致视为 Matched
    std::fs::write(dir.join("winhttp.dll"), &emb_http).unwrap();
    let report_ok = verify_dll_consistency_with_embedded(&dir, Some(&emb_http), Some(&emb_mm));
    assert!(report_ok.is_ok());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn validate_preserves_parse_errors_and_ascii_symbols_and_merges_unknown_sections() {
    let mut cfg =
        LoadedConfig::parse(".", "ConfigVersion = 2\n[Gameplay]\nMaxTracks = \"bad\"\n").unwrap();
    assert!(!cfg.is_valid());
    cfg.validate();
    assert!(!cfg.is_valid());
    assert!(cfg.errors().iter().any(|d| d.message.contains("MaxTracks")));

    assert_eq!(VirtualKey::parse_str(";"), Some(VirtualKey::new(0xBA)));
    assert_eq!(VirtualKey::parse_str(","), Some(VirtualKey::new(0xBC)));
    assert_eq!(VirtualKey::parse_str("-"), Some(VirtualKey::new(0xBD)));
    assert_eq!(VirtualKey::parse_str("."), Some(VirtualKey::new(0xBE)));
    assert_eq!(VirtualKey::parse_str("/"), Some(VirtualKey::new(0xBF)));
    assert_eq!(VirtualKey::parse_str("`"), Some(VirtualKey::new(0xC0)));
    assert_eq!(VirtualKey::parse_str("["), Some(VirtualKey::new(0xDB)));
    assert_eq!(VirtualKey::parse_str("\\"), Some(VirtualKey::new(0xDC)));
    assert_eq!(VirtualKey::parse_str("]"), Some(VirtualKey::new(0xDD)));
    assert_eq!(VirtualKey::parse_str("'"), Some(VirtualKey::new(0xDE)));
    assert_eq!(VirtualKey::new(0xBD).display_name(), "Minus");
    assert_eq!(VirtualKey::parse_str("Minus"), Some(VirtualKey::new(0xBD)));

    let merged = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Legacy]\nNewKey = 1\n#[Legacy]\n#~ OldKey = 2\n",
    )
    .unwrap();
    let rendered = merged.to_toml();
    assert!(rendered.contains("#~ NewKey = 1"));
    assert!(rendered.contains("#~ OldKey = 2"));
}

#[test]
fn immediate_save_defaults_false_and_roundtrips() {
    let default_cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
    )
    .unwrap();
    assert!(!default_cfg.gameplay.immediate_save);

    let enabled_cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Gameplay]\nImmediateSave = true\n",
    )
    .unwrap();
    assert!(enabled_cfg.is_valid());
    assert!(enabled_cfg.gameplay.immediate_save);
    let rendered = enabled_cfg.to_toml();
    assert!(rendered.contains("ImmediateSave = true"));
    let reparsed = LoadedConfig::parse(".", &rendered).unwrap();
    assert!(reparsed.is_valid());
    assert!(reparsed.gameplay.immediate_save);
}

#[test]
fn result_retry_defaults_false_and_roundtrips() {
    let default_cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
    )
    .unwrap();
    assert!(!default_cfg.gameplay.result_retry);

    let enabled_cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Gameplay]\nResultRetry = true\n",
    )
    .unwrap();
    assert!(enabled_cfg.is_valid());
    assert!(enabled_cfg.gameplay.result_retry);
    let rendered = enabled_cfg.to_toml();
    assert!(rendered.contains("ResultRetry = true"));
    let reparsed = LoadedConfig::parse(".", &rendered).unwrap();
    assert!(reparsed.is_valid());
    assert!(reparsed.gameplay.result_retry);
}

#[test]
fn skip_version_check_defaults_true_and_roundtrips() {
    let default_cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
    )
    .unwrap();
    assert!(default_cfg.advanced.skip_version_check);

    let disabled_cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Advanced]\nSkipVersionCheck = false\n",
    )
    .unwrap();
    assert!(disabled_cfg.is_valid());
    assert!(!disabled_cfg.advanced.skip_version_check);
    let rendered = disabled_cfg.to_toml();
    assert!(rendered.contains("SkipVersionCheck = false"));
    let reparsed = LoadedConfig::parse(".", &rendered).unwrap();
    assert!(reparsed.is_valid());
    assert!(!reparsed.advanced.skip_version_check);
}

#[test]
fn font_fallback_defaults_true_and_roundtrips() {
    let default_cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
    )
    .unwrap();
    assert!(default_cfg.advanced.font_fallback);

    let disabled_cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Advanced]\nFontFallback = false\n",
    )
    .unwrap();
    assert!(disabled_cfg.is_valid());
    assert!(!disabled_cfg.advanced.font_fallback);
    let rendered = disabled_cfg.to_toml();
    assert!(rendered.contains("FontFallback = false"));
    let reparsed = LoadedConfig::parse(".", &rendered).unwrap();
    assert!(reparsed.is_valid());
    assert!(!reparsed.advanced.font_fallback);
}

#[test]
fn option_dir_distinguishes_unspecified_empty_and_explicit() {
    // 缺省/注释 -> None，渲染为注释行
    let omitted = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
    )
    .unwrap();
    assert!(omitted.is_valid());
    assert_eq!(omitted.advanced.option, None);
    assert!(!omitted.explicit.has("Advanced.Option"));
    assert!(omitted.to_toml().contains("#Option = \"../option\""));

    // 空字符串或纯空白 -> None，不标 explicit，渲染为注释行而非空字符串
    for raw in [
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Advanced]\nOption = \"\"\n",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Advanced]\nOption = \"   \"\n",
    ] {
        let blank = LoadedConfig::parse(".", raw).unwrap();
        assert!(blank.is_valid());
        assert_eq!(blank.advanced.option, None);
        assert!(!blank.explicit.has("Advanced.Option"));
        let rendered = blank.to_toml();
        assert!(rendered.contains("#Option = \"../option\""));
        assert!(!rendered.contains("\nOption = \"\""));
    }

    // 显式指定（即使等于默认相对路径）-> Some(...)，渲染保持生效行
    let explicit = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Advanced]\nOption = \"../option\"\n",
    )
    .unwrap();
    assert!(explicit.is_valid());
    assert_eq!(explicit.advanced.option.as_deref(), Some("../option"));
    assert!(explicit.explicit.has("Advanced.Option"));
    let rendered = explicit.to_toml();
    assert!(rendered.contains("\nOption = \"../option\""));
    assert!(!rendered.contains("#Option = \"../option\""));
}

#[test]
fn amfs_and_appdata_distinguish_unspecified_empty_and_explicit() {
    let omitted = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
    )
    .unwrap();
    assert!(omitted.is_valid());
    assert_eq!(omitted.advanced.amfs, None);
    assert_eq!(omitted.advanced.appdata, None);
    assert_eq!(omitted.advanced.effective_amfs(), "amfs");
    assert_eq!(omitted.advanced.effective_appdata(), "appdata");
    let rendered = omitted.to_toml();
    assert!(rendered.contains("#Amfs = \"amfs\""));
    assert!(rendered.contains("#Appdata = \"appdata\""));

    let blank = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Advanced]\nAmfs = \"\"\nAppdata = \"  \"\n",
    )
    .unwrap();
    assert!(blank.is_valid());
    assert_eq!(blank.advanced.amfs, None);
    assert_eq!(blank.advanced.appdata, None);
    assert!(!blank.explicit.has("Advanced.Amfs"));
    assert!(!blank.explicit.has("Advanced.Appdata"));
    let blank_toml = blank.to_toml();
    assert!(blank_toml.contains("#Amfs = \"amfs\""));
    assert!(blank_toml.contains("#Appdata = \"appdata\""));
    assert!(!blank_toml.contains("\nAmfs = \"\""));
    assert!(!blank_toml.contains("\nAppdata = \"\""));

    let explicit = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Advanced]\nAmfs = \"amfs\"\nAppdata = \"custom_appdata\"\n",
    )
    .unwrap();
    assert!(explicit.is_valid());
    assert_eq!(explicit.advanced.amfs.as_deref(), Some("amfs"));
    assert_eq!(explicit.advanced.appdata.as_deref(), Some("custom_appdata"));
    assert_eq!(explicit.advanced.effective_amfs(), "amfs");
    assert_eq!(explicit.advanced.effective_appdata(), "custom_appdata");
    let explicit_toml = explicit.to_toml();
    assert!(explicit_toml.contains("\nAmfs = \"amfs\""));
    assert!(explicit_toml.contains("\nAppdata = \"custom_appdata\""));
}

#[test]
fn unlocker_defaults_off_and_compat_with_legacy_enable() {
    let default_cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
    )
    .unwrap();
    assert!(default_cfg.is_valid());
    assert!(!default_cfg.unlocker.any_enabled());
    let default_toml = default_cfg.to_toml();
    assert!(!default_toml.contains("Enable ="));
    assert!(default_toml.contains("#Chara = false"));
    assert!(default_toml.contains("#Music = false"));
    assert!(default_toml.contains("#NamePlate = false"));
    assert!(default_toml.contains("#SystemVoice = false"));
    assert!(default_toml.contains("#Event = false"));
    assert!(default_toml.contains("#MapIcon = false"));
    assert!(default_toml.contains("#Trophy = false"));

    let single = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Unlocker]\nMusic = true\n",
    )
    .unwrap();
    assert!(single.is_valid());
    assert!(single.unlocker.any_enabled());
    assert!(single.unlocker.music);
    assert!(!single.unlocker.chara);
    let single_toml = single.to_toml();
    assert!(single_toml.contains("\nMusic = true"));
    assert!(!single_toml.contains("Enable ="));

    // 旧版 v2 Enable = true：缺省子项展开为旧版默认集合，显式子项保留，静默消化 Enable
    let legacy_on = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Unlocker]\nEnable = true\nChara = false\nEvent = true\n",
    )
    .unwrap();
    assert!(legacy_on.is_valid());
    assert!(
        legacy_on.diagnostics().is_empty(),
        "旧版 Enable 不应产生警告: {:?}",
        legacy_on.diagnostics()
    );
    assert!(!legacy_on.unlocker.chara);
    assert!(legacy_on.unlocker.music);
    assert!(legacy_on.unlocker.nameplate);
    assert!(legacy_on.unlocker.system_voice);
    assert!(legacy_on.unlocker.event);
    assert!(legacy_on.unlocker.map_icon);
    assert!(legacy_on.unlocker.trophy);
    let legacy_on_toml = legacy_on.to_toml();
    assert!(!legacy_on_toml.contains("Enable ="));
    assert!(!legacy_on_toml.contains("#~ Enable"));
    assert!(legacy_on_toml.contains("#Chara = false"));
    assert!(legacy_on_toml.contains("\nMusic = true"));
    assert!(legacy_on_toml.contains("\nEvent = true"));

    // 旧版 v2 Enable = false：忽略遗留子项并全部关闭
    let legacy_off = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Unlocker]\nEnable = false\nMusic = true\nChara = true\n",
    )
    .unwrap();
    assert!(legacy_off.is_valid());
    assert!(legacy_off.diagnostics().is_empty());
    assert!(!legacy_off.unlocker.any_enabled());
    let legacy_off_toml = legacy_off.to_toml();
    assert!(!legacy_off_toml.contains("Enable ="));
    assert!(legacy_off_toml.contains("#Music = false"));
    assert!(legacy_off_toml.contains("#Chara = false"));
}

#[test]
fn force_2ch_audio_defaults_true_and_roundtrips() {
    let default_cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n",
    )
    .unwrap();
    assert!(default_cfg.is_valid());
    assert!(default_cfg.display.force_2ch_audio);
    assert!(default_cfg.to_toml().contains("#Force2chAudio = true"));

    let disabled_cfg = LoadedConfig::parse(
        ".",
        "ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n[Display]\nForce2chAudio = false\n",
    )
    .unwrap();
    assert!(disabled_cfg.is_valid());
    assert!(!disabled_cfg.display.force_2ch_audio);
    let rendered = disabled_cfg.to_toml();
    assert!(rendered.contains("\nForce2chAudio = false"));
    let reparsed = LoadedConfig::parse(".", &rendered).unwrap();
    assert!(reparsed.is_valid());
    assert!(!reparsed.display.force_2ch_audio);
}
