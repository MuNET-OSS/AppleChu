use crate::config::value::ConfigValue;
use crate::config::Config;

#[derive(Clone, Debug)]
pub(crate) enum CabinetMode {
    Sp,
    Cvt,
}

impl ConfigValue for CabinetMode {
    fn parse(value: &toml::Value) -> Option<Self> {
        match value.as_str()?.trim().to_ascii_lowercase().as_str() {
            "sp" => Some(Self::Sp),
            "cvt" => Some(Self::Cvt),
            _ => None,
        }
    }

    fn to_toml(&self) -> toml::Value {
        toml::Value::String(
            match self {
                Self::Sp => "SP",
                Self::Cvt => "CVT",
            }
            .to_owned(),
        )
    }
}

crate::config_section! {
    pub(crate) struct SystemConfig => SYSTEM_CONFIG_SECTION {
        section: "System",
        order: 10,
        default_on: true,
        always_enabled: false,
        hidden: false,
        comment: "系统设置",
        fields: {
            pub enable_console: bool = true,
            advanced: true,
            comment: "启用日志显示控制台";
            pub enable_crash_handler: bool = true,
            advanced: true,
            comment: "启用崩溃处理器";
            pub lan_slave: bool = false,
            comment: "店内联机从机模式";
            pub mode: CabinetMode = CabinetMode::Sp,
            schema_type: "string",
            schema_default: "SP",
            options: ["SP", "CVT"],
            comment: "机台模式：SP（120Hz）或 CVT（60Hz）";
        }
    }
}

impl SystemConfig {
    pub fn is_sp_mode(&self) -> bool {
        matches!(self.mode, CabinetMode::Sp)
    }

    pub fn dipsw(&self) -> [bool; 3] {
        let is_cvt = matches!(self.mode, CabinetMode::Cvt);
        [
            !self.lan_slave,
            is_cvt,
            // CVT 同时要求 60Hz 与机台模式拨码，避免生成硬件不存在的组合
            is_cvt,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn advanced_entry_is_omitted_until_explicitly_configured() {
        // Given: 高级项未填写，以及显式填写同一高级项的两份配置。
        let absent = Config::parse(".", "ConfigVersion = 1\n").expect("测试配置必须有效");
        let explicit = Config::parse(".", "ConfigVersion = 1\n[System]\nenable_console = false\n")
            .expect("测试配置必须有效");

        // When: 配置被规范化保存。
        let absent_output = absent.to_toml();
        let explicit_output = explicit.to_toml();

        // Then: 默认配置隐藏高级项，显式值则使用规范键名保留。
        assert!(!absent_output.contains("EnableConsole"));
        assert!(!absent_output.contains("EnableCrashHandler"));
        assert!(!absent_output.contains("是否创建新的控制台窗口"));
        assert!(explicit_output.contains("EnableConsole = false"));
        assert!(!explicit_output.contains("enable_console"));
    }

    #[test]
    fn crash_handler_is_enabled_by_default_and_can_be_disabled() {
        let default_cfg = Config::parse(".", "ConfigVersion = 1\n").expect("测试配置必须有效");
        assert!(is_crash_handler_enabled(&default_cfg));
        assert!(!default_cfg.to_toml().contains("EnableCrashHandler"));

        let disabled_cfg = Config::parse(
            ".",
            "ConfigVersion = 1\n[System]\nenable_crash_handler = false\n",
        )
        .expect("测试配置必须有效");
        assert!(disabled_cfg.diagnostics().is_empty());
        assert!(!is_crash_handler_enabled(&disabled_cfg));
        assert!(disabled_cfg
            .to_toml()
            .contains("EnableCrashHandler = false"));
    }

    #[test]
    fn cabinet_mode_selects_its_fixed_refresh_rate() {
        // Given: SP 与 CVT 两种机台模式。
        let sp = SystemConfig::default();
        let cvt = SystemConfig {
            lan_slave: true,
            mode: CabinetMode::Cvt,
            ..SystemConfig::default()
        };

        // When: 系统生成机台拨码开关。
        let sp_dipsw = sp.dipsw();
        let cvt_dipsw = cvt.dipsw();

        // Then: SP 固定 120Hz，CVT 固定 60Hz。
        assert_eq!(sp_dipsw, [true, false, false]);
        assert_eq!(cvt_dipsw, [false, true, true]);
    }
}

pub(crate) fn is_sp_mode(config: &Config) -> bool {
    config
        .section::<SystemConfig>()
        .filter(|config| config.enabled)
        .is_none_or(|config| config.is_sp_mode())
}

pub(crate) fn is_crash_handler_enabled(config: &Config) -> bool {
    config
        .section::<SystemConfig>()
        .filter(|config| config.enabled)
        .is_none_or(|config| config.enable_crash_handler)
}

crate::config_section! {
    pub(crate) struct HookModeConfig => HOOK_MODE_CONFIG_SECTION {
        section: "HookMode",
        order: 900,
        default_on: true,
        always_enabled: false,
        hidden: true,
        comment: "内部 Hook 诊断开关",
        fields: {
            pub platform: bool = true,
            comment: "启用平台 Hook";
            pub devices: bool = true,
            comment: "启用设备模拟";
            pub platform_modules: bool = true,
            comment: "启用平台模块";
            pub iohook: bool = true,
            comment: "启用 IO Hook";
        }
    }
}
