//! 显式模块初始化调度，保证初始化顺序清晰可控。

use crate::config::Config;
use crate::util::api::Api;

#[cfg(target_arch = "x86")]
pub fn init_game(api: &Api, config: &Config) {
    let p = &config.advanced.platform;
    let platform = p.hook_platform;
    let platform_modules = p.hook_platform_modules;
    let iohook_enabled = p.hook_iohook;
    let devices = p.hook_devices;

    // Graphics
    crate::gfx::windowed::init(api, &config.display);
    crate::gfx::monitor::init(api, &config.display);

    // PlatformCore
    if platform {
        if config.advanced.dvd {
            crate::platform::dvd::init(api);
        }
        crate::iohook::proc_addr::init(api);
        crate::platform::reg_hook::init(api);
        crate::iohook::init_core(api);
        crate::iohook::serial::init(api);
    }

    // Platform
    if platform && platform_modules {
        if config.advanced.amvideo {
            crate::platform::amvideo::init(api);
        }
        if config.advanced.clock {
            crate::platform::clock::init(api, &config.advanced.platform);
        }
        if config.advanced.misc {
            crate::platform::misc::init(api, &config.advanced.platform);
        }
        if config.advanced.pcbid {
            if let Err(error) = crate::platform::pcbid::init(api, &config.advanced.pcbid_serial) {
                api.log_error(&format!("Module platform::pcbid::init failed: {error}"));
            }
        }
        if config.advanced.vfs {
            crate::platform::vfs::init(api, config);
        }
        crate::platform::system::init(api, config);
    }

    // IoHook
    if platform && iohook_enabled {
        crate::iohook::init_all(api);
        if config.unlocker.any_enabled() {
            crate::unlocker::init(api, &config.unlocker);
        }
    }

    // Device
    if devices {
        crate::chuniio::init(api, config);
        if config.effective_io4() {
            if let Err(error) = crate::io4::init(api, config) {
                api.log_error(&format!("Module io4::init failed: {error}"));
            }
        }
        if config.effective_slider() {
            crate::slider::init();
        }
        if config.effective_vfd() {
            crate::vfd::init(api, config);
        }
        if config.effective_led15093() {
            crate::led::init(config);
        }
    }

    // Late
    crate::national_match::init(api);
    if let Some(hotkey) = config.gameplay.autoplay_key {
        crate::autoplay::init_all(api, hotkey);
    }
    if config.display.dpi_aware {
        crate::ux::dpi_aware::init(api);
    }
    if config.advanced.font_fallback {
        if let Err(error) = crate::ux::font_fallback::init(api) {
            api.log_warn(&format!("Chinese glyph fallback init skipped: {error}"));
        }
    }
    crate::d3d9::init_all(api, config);
    if let Err(error) = crate::gameplay::init(api, config) {
        api.log_error(&format!("Module gameplay::init failed: {error}"));
    }

    log_disabled_diagnostics(api, platform, platform_modules, iohook_enabled, devices);
}

pub fn shutdown_all() {
    #[cfg(target_arch = "x86")]
    crate::gameplay::shutdown_all();
    #[cfg(target_arch = "x86")]
    crate::ux::native_button::shutdown();
    #[cfg(target_arch = "x86")]
    crate::ux::font_fallback::shutdown();
    crate::autoplay::shutdown_all();
}

pub fn log_disabled_diagnostics(
    api: &Api,
    platform: bool,
    platform_modules: bool,
    iohook_enabled: bool,
    devices: bool,
) {
    if !platform {
        api.log_info("Platform compatibility disabled by diagnostics config");
    } else {
        if !platform_modules {
            api.log_info("Platform modules disabled by diagnostics config");
        }
        if !iohook_enabled {
            api.log_info("Device I/O compatibility disabled by diagnostics config");
        }
    }
    if !devices {
        api.log_info("Hardware emulation disabled by diagnostics config");
    }
}

/// 供 AM Daemon 侧显式调用公共初始化模块（失败返回错误供 AM Daemon 终止进程）。
pub fn init_amdaemon_common_platform_core(api: &Api, config: &Config) {
    if !config.advanced.platform.hook_platform {
        return;
    }
    if config.advanced.dvd {
        crate::platform::dvd::init(api);
    }
    crate::iohook::proc_addr::init(api);
    crate::platform::reg_hook::init(api);
    crate::iohook::init_core(api);
    crate::iohook::serial::init(api);
}

pub fn init_amdaemon_common_devices(api: &Api, config: &Config) -> Result<(), String> {
    if !config.advanced.platform.hook_devices {
        return Ok(());
    }
    crate::chuniio::init(api, config);
    if config.effective_io4() {
        crate::io4::init(api, config)?;
    }
    if config.effective_slider() {
        crate::slider::init();
    }
    if config.effective_vfd() {
        crate::vfd::init(api, config);
    }
    if config.effective_led15093() {
        crate::led::init(config);
    }
    #[cfg(target_arch = "x86_64")]
    crate::aime::init(api, config);
    Ok(())
}

/// 生成显式初始化计划摘要，便于验证模块顺序与硬件自动推导门控。
#[cfg(test)]
pub(crate) fn planned_steps(config: &Config) -> Vec<&'static str> {
    let p = &config.advanced.platform;
    let mut steps = vec!["gfx::windowed", "gfx::monitor"];
    if p.hook_platform {
        if config.advanced.dvd {
            steps.push("platform::dvd");
        }
        steps.extend([
            "iohook::proc_addr",
            "platform::reg_hook",
            "iohook::init_core",
            "iohook::serial",
        ]);
    }
    if p.hook_platform && p.hook_platform_modules {
        if config.advanced.amvideo {
            steps.push("platform::amvideo");
        }
        if config.advanced.clock {
            steps.push("platform::clock");
        }
        if config.advanced.misc {
            steps.push("platform::misc");
        }
        if config.advanced.pcbid {
            steps.push("platform::pcbid");
        }
        if config.advanced.vfs {
            steps.push("platform::vfs");
        }
        steps.push("platform::system");
    }
    if p.hook_platform && p.hook_iohook {
        steps.push("iohook::init_all");
        if config.unlocker.any_enabled() {
            steps.push("unlocker");
        }
    }
    if p.hook_devices {
        steps.push("chuniio");
        if config.effective_io4() {
            steps.push("io4");
        }
        if config.effective_slider() {
            steps.push("slider");
        }
        if config.effective_vfd() {
            steps.push("vfd");
        }
        if config.effective_led15093() {
            steps.push("led15093");
        }
    }
    steps.push("national_match");
    if config.gameplay.autoplay_key.is_some() {
        steps.push("autoplay");
    }
    if config.display.dpi_aware {
        steps.push("ux::dpi_aware");
    }
    if config.advanced.font_fallback {
        steps.push("ux::font_fallback");
    }
    steps.push("d3d9");
    steps.push("gameplay");
    steps
}

#[cfg(test)]
mod tests;
