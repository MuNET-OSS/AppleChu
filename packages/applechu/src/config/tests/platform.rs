use super::Config;

#[test]
fn platform_hook_sections_are_public_and_enabled_by_default() {
    // Given: 用户没有覆盖平台 hook 的默认状态。
    let config = Config::parse(".", "ConfigVersion = 1\n").expect("测试配置必须有效");

    // When: 配置被规范化保存。
    let output = config.to_toml();

    // Then: VFS 与 PCBID 公开默认启用，隐藏的 AMVideo 与 Misc 不写入默认配置。
    assert!(output.contains("[PCBID]\nEnable = true\n"));
    assert!(output.contains("[VFS]\nEnable = true\n"));
    assert!(!output.contains("[AMVideo]"));
    assert!(!output.contains("[Misc]"));
}

#[test]
fn platform_hook_modules_follow_explicit_enable_state() {
    // Given: 用户明确关闭 AMVideo、Misc、VFS 与 PCBID hook。
    let config = Config::parse(
        ".",
        concat!(
            "ConfigVersion = 1\n",
            "[AMVideo]\nEnable = false\n",
            "[Misc]\nEnable = false\n",
            "[PCBID]\nEnable = false\n",
            "[VFS]\nEnable = false\n",
        ),
    )
    .expect("测试配置必须有效");
    assert!(config.diagnostics().is_empty());

    // When: 模块注册表计算四个 init 的启用状态。
    let modules = crate::module_registry::registered_modules();
    let amvideo = modules
        .iter()
        .find(|module| module.name.ends_with("platform::amvideo::init"))
        .expect("AMVideo 模块必须完成注册");
    let misc = modules
        .iter()
        .find(|module| module.name.ends_with("platform::misc::init"))
        .expect("Misc 模块必须完成注册");
    let pcbid = modules
        .iter()
        .find(|module| module.name.ends_with("platform::pcbid::init"))
        .expect("PCBID 模块必须完成注册");
    let vfs = modules
        .iter()
        .find(|module| module.name.ends_with("platform::vfs::init"))
        .expect("VFS 模块必须完成注册");

    // Then: 四个 hook 初始化入口都被配置门控阻止。
    assert!(!(amvideo.enabled)(&config));
    assert!(!(misc.enabled)(&config));
    assert!(!(pcbid.enabled)(&config));
    assert!(!(vfs.enabled)(&config));
    let output = config.to_toml();
    assert!(output.contains("[AMVideo]\nEnable = false\n"));
    assert!(output.contains("[Misc]\nEnable = false\n"));
}

#[test]
fn misc_section_parses_explicit_fields_without_warnings() {
    let config = Config::parse(
        ".",
        concat!(
            "ConfigVersion = 1\n",
            "[Misc]\n",
            "AllowReboot = true\n",
            "AllowMasterKeyWrite = true\n",
            "NextProcessFilePath = \"DEVICE\\\\NextProcess.txt\"\n",
        ),
    )
    .expect("测试配置必须有效");

    assert!(config.diagnostics().is_empty());
    let misc = config
        .section::<crate::platform::misc::MiscConfig>()
        .expect("Misc 配置必须加载");
    assert!(misc.enabled);
    assert!(misc.allow_reboot);
    assert!(misc.allow_master_key_write);
    assert_eq!(misc.next_process_file_path, "DEVICE\\NextProcess.txt");
}
