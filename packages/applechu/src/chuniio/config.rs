use crate::config::Config;

#[derive(Clone)]
pub struct ChuniIoConfig {
    pub vk_test: i32,
    pub vk_service: i32,
    pub vk_coin: i32,
    pub vk_ir_emu: i32,
    pub vk_ir: [i32; 6],
    pub vk_cell: [i32; 32],
}

impl ChuniIoConfig {
    pub fn load(config: &Config) -> Self {
        let cab = &config.cabinet;
        let keys = &config.advanced.keys;

        Self {
            vk_test: cab.test_key.code(),
            vk_service: cab.service_key.code(),
            vk_coin: cab.coin_key.code(),
            vk_ir_emu: keys.ir.code(),
            vk_ir: keys.air.map(|k| k.code()),
            vk_cell: keys.cells.map(|k| k.code()),
        }
    }
}
