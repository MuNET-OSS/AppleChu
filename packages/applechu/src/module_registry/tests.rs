use crate::config::Config;

use super::planned_steps;

#[test]
fn default_keyboard_config_initializes_all_modules_in_order() {
    let config = Config::parse(".", "ConfigVersion = 2\n").expect("默认 v2 配置必须有效");
    let steps = planned_steps(&config);

    let ordered = [
        "gfx::windowed",
        "gfx::monitor",
        "platform::dvd",
        "iohook::proc_addr",
        "platform::reg_hook",
        "iohook::init_core",
        "iohook::serial",
        "platform::amvideo",
        "platform::clock",
        "platform::misc",
        "platform::pcbid",
        "platform::vfs",
        "platform::system",
        "iohook::init_all",
        "chuniio",
        "io4",
        "slider",
        "vfd",
        "led15093",
        "national_match",
        "ux::font_fallback",
        "d3d9",
        "gameplay",
    ];
    assert_eq!(steps, ordered);
}

#[test]
fn native_controller_skips_emulated_devices_and_respects_overrides() {
    let config = Config::parse(
        ".",
        r#"
ConfigVersion = 2
[Cabinet]
Controller = "native"
[Advanced]
Led15093 = true
"#,
    )
    .expect("配置必须有效");
    let steps = planned_steps(&config);

    assert!(!steps.contains(&"io4"));
    assert!(!steps.contains(&"slider"));
    assert!(!steps.contains(&"vfd"));
    assert!(steps.contains(&"led15093"));
}

#[test]
fn optional_gameplay_and_hook_mode_gates_control_init_steps() {
    let config = Config::parse(
        ".",
        r#"
ConfigVersion = 2
[Display]
DpiAware = true
[Gameplay]
AutoplayKey = "Home"
[Unlocker]
Music = true
[Advanced]
FontFallback = false
[Advanced.Platform]
HookPlatformModules = false
"#,
    )
    .expect("配置必须有效");
    let steps = planned_steps(&config);

    assert!(!steps.contains(&"platform::misc"));
    assert!(!steps.contains(&"ux::font_fallback"));
    assert!(steps.contains(&"unlocker"));
    assert!(steps.contains(&"autoplay"));
    assert!(steps.contains(&"ux::dpi_aware"));
}
