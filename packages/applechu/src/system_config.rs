use crate::config::Config;

pub(crate) fn is_sp_mode(config: &Config) -> bool {
    config.cabinet.mode.is_sp()
}

pub(crate) fn is_crash_handler_enabled(config: &Config) -> bool {
    config.advanced.enable_crash_handler
}

pub(crate) fn dipsw(config: &Config) -> [bool; 3] {
    config.cabinet.mode.dipsw(config.cabinet.lan_slave)
}
