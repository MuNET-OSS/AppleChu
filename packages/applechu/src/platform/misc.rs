use applechu_config::AdvancedPlatformConfig;

use crate::platform::reg_hook::{self, RegValue, HKEY_LOCAL_MACHINE};
use crate::platform::winapi::{self, ExitWindowsExFn};
use crate::util::api::Api;

pub fn init(api: &Api, config: &AdvancedPlatformConfig) {
    register_platform_keys(config);
    if !config.misc_allow_reboot {
        // SAFETY: detour 与 ExitWindowsEx 使用相同的 system ABI 和参数布局
        unsafe {
            let _ = winapi::hook_import::<ExitWindowsExFn>(
                api,
                "user32.dll",
                "ExitWindowsEx",
                hooked_exit_windows_ex as *const (),
            );
        }
    }

    api.log_info("Platform control protection ready");
}

fn register_platform_keys(config: &AdvancedPlatformConfig) {
    reg_hook::push_key(
        HKEY_LOCAL_MACHINE,
        "SYSTEM\\SEGA\\SystemProperty",
        vec![RegValue::string("OSVersion", "0_0_0")],
    );
    reg_hook::push_key(
        HKEY_LOCAL_MACHINE,
        "SYSTEM\\SEGA\\SystemProperty\\static",
        vec![
            RegValue::dword("CpuTempError", 100),
            RegValue::dword("CpuTempWarning", 95),
            RegValue::string("PlatformId", "ACA1"),
            RegValue::string("PlatformName", "ALLS MX2.1"),
        ],
    );
    if !config.misc_allow_master_key_write {
        reg_hook::push_key(
            HKEY_LOCAL_MACHINE,
            "SYSTEM\\SEGA\\SystemProperty\\Master",
            vec![
                RegValue::dword("AppLoaderCount", 1),
                RegValue::string("NextProcess", &config.misc_next_process),
                RegValue::string("SystemError", ""),
            ],
        );
    }
}

unsafe extern "system" fn hooked_exit_windows_ex(_flags: u32, _reason: u32) -> i32 {
    1
}
