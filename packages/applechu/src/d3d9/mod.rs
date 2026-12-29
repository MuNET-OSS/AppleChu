mod fps_osd;
pub(crate) mod osd;

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::Config;
use crate::util::api::Api;

static FPS_ENABLED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct D3dPresentParameters {
    pub(crate) back_buffer_width: u32,
    pub(crate) back_buffer_height: u32,
    pub(crate) back_buffer_format: u32,
    pub(crate) back_buffer_count: u32,
    multi_sample_type: u32,
    multi_sample_quality: u32,
    pub(crate) swap_effect: u32,
    pub(crate) device_window: usize,
    pub(crate) windowed: i32,
    enable_auto_depth_stencil: i32,
    auto_depth_stencil_format: u32,
    pub(crate) flags: u32,
    pub(crate) full_screen_refresh_rate_in_hz: u32,
    pub(crate) presentation_interval: u32,
}

impl D3dPresentParameters {
    pub(crate) fn force_windowed(&mut self) {
        self.windowed = 1;
        self.full_screen_refresh_rate_in_hz = 0;
    }
}

pub fn init_all(api: &Api, config: &Config) {
    let fps_enabled = config.display.show_fps;
    FPS_ENABLED.store(fps_enabled, Ordering::Relaxed);
    osd::set_fps_visible(fps_enabled);
    if fps_enabled || crate::autoplay::is_config_enabled(config) || config.gameplay.immediate_save {
        if api.register_present_callback(on_present) {
            api.log_info("In-game overlay attached to the D3D9 frame callback");
        } else {
            api.log_warn("In-game overlay could not attach to the D3D9 frame callback");
        }
    }
}

unsafe extern "C" fn on_present(device: *mut c_void) {
    if FPS_ENABLED.load(Ordering::Relaxed) {
        fps_osd::on_present(device);
    }
    osd::render(device);
}

#[cfg(test)]
mod tests {
    use super::D3dPresentParameters;

    #[test]
    fn force_windowed_sets_required_d3d_fields() {
        // Given: 全屏展示参数带有非零刷新率。
        let mut parameters = D3dPresentParameters {
            windowed: 0,
            full_screen_refresh_rate_in_hz: 60,
            ..Default::default()
        };

        // When: 窗口模式在进入 D3D9 前被强制应用。
        parameters.force_windowed();

        // Then: D3D9 同时收到窗口标志与窗口模式要求的刷新率。
        assert_eq!(parameters.windowed, 1);
        assert_eq!(parameters.full_screen_refresh_rate_in_hz, 0);
    }
}
