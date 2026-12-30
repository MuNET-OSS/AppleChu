pub mod chu2to3;
pub mod config;
pub mod external;
mod led_output;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use once_cell::sync::Lazy;

use crate::config::{Config, ConfigDiagnostic, ControllerMode};
use crate::util::api::Api;

use self::config::ChuniIoConfig;
use self::external::{ExternalChuniIo, ExternalChuniIoLoadError};

type SliderCallback = Arc<dyn Fn([u8; 32]) + Send + Sync + 'static>;

pub const OPBTN_TEST: u8 = 0x01;
pub const OPBTN_SERVICE: u8 = 0x02;
pub const OPBTN_COIN: u8 = 0x04;

pub const BUILTIN_API_VERSION: u16 = 0x0102;
const COIN_DEDUP_WINDOW: Duration = Duration::from_millis(100);
const MAX_EXTERNAL_COIN_DELTA: u16 = 16;

static EXTERNAL: Lazy<Mutex<Option<ExternalChuniIo>>> = Lazy::new(|| Mutex::new(None));
static EXTERNAL_SLIDER_CB: Mutex<Option<SliderCallback>> = Mutex::new(None);

struct CoinOverlay {
    coin_held: bool,
    local_offset: u16,
    last_ext_coins: Option<u16>,
    pending_kbd_at: VecDeque<Instant>,
    recent_ext_at: VecDeque<Instant>,
}

impl CoinOverlay {
    fn new() -> Self {
        Self {
            coin_held: false,
            local_offset: 0,
            last_ext_coins: None,
            pending_kbd_at: VecDeque::new(),
            recent_ext_at: VecDeque::new(),
        }
    }

    /// 合并外部 DLL 投币计数与本地键盘边沿，并对 100ms 内的同一次投币做双向一对一抵消。
    fn update(&mut self, ext_coins: u16, key_down: bool, now: Instant) -> u16 {
        while self
            .pending_kbd_at
            .front()
            .is_some_and(|ts| now.saturating_duration_since(*ts) > COIN_DEDUP_WINDOW)
        {
            self.pending_kbd_at.pop_front();
        }
        while self
            .recent_ext_at
            .front()
            .is_some_and(|ts| now.saturating_duration_since(*ts) > COIN_DEDUP_WINDOW)
        {
            self.recent_ext_at.pop_front();
        }

        // 首次读到非零基线或外部计数器复位归零时不视作新增投币，避免误抵消
        let ext_delta = match self.last_ext_coins.replace(ext_coins) {
            None => 0,
            Some(prev) => {
                let raw = ext_coins.wrapping_sub(prev);
                if (1..=MAX_EXTERNAL_COIN_DELTA).contains(&raw) {
                    raw
                } else {
                    0
                }
            }
        };

        for _ in 0..ext_delta {
            if self.pending_kbd_at.pop_front().is_some() {
                // 外部 DLL 追上了刚才先记账的键盘投币，回退本地偏移以保持总计数不变
                self.local_offset = self.local_offset.wrapping_sub(1);
            } else {
                self.recent_ext_at.push_back(now);
            }
        }

        let rising = key_down && !self.coin_held;
        self.coin_held = key_down;
        if rising {
            if self.recent_ext_at.pop_front().is_some() {
                // 外部 DLL 刚先上报过增量，跳过本地累加防止双投
            } else {
                self.local_offset = self.local_offset.wrapping_add(1);
                self.pending_kbd_at.push_back(now);
            }
        }

        ext_coins.wrapping_add(self.local_offset)
    }
}

struct OpBtnOverlay {
    vk_test: i32,
    vk_service: i32,
    vk_coin: i32,
    coin: CoinOverlay,
}

impl OpBtnOverlay {
    fn from_config(config: &ChuniIoConfig) -> Self {
        Self {
            vk_test: config.vk_test,
            vk_service: config.vk_service,
            vk_coin: config.vk_coin,
            coin: CoinOverlay::new(),
        }
    }
}

static OPBTN_OVERLAY: Lazy<Mutex<Option<OpBtnOverlay>>> = Lazy::new(|| Mutex::new(None));

struct ChuniIoBackend {
    config: ChuniIoConfig,
    hand_pos: u8,
    slider_stop: Arc<AtomicBool>,
    slider_thread: Option<JoinHandle<()>>,
}

static BACKEND: Lazy<Mutex<Option<ChuniIoBackend>>> = Lazy::new(|| Mutex::new(None));

pub fn init(api: &Api, config: &Config) {
    if config.effective_led_output() {
        led_output::init(config.advanced.hardware.clone());
    }
    let (path, single_dll) = chuniio_path(config);
    if !path.is_empty() {
        #[cfg(all(windows, target_pointer_width = "64"))]
        if single_dll {
            match chu2to3::connect() {
                Ok(version) => api.log_info(&format!(
                    "ChuniIO connected to chu2to3 shared memory, API {version:#06x}"
                )),
                Err(error) => api.log_warn(&format!(
                    "ChuniIO failed to connect to chu2to3 shared memory: {error}"
                )),
            }
            return;
        }

        match applechu_config::ensure_compat_segatools_ini_if_missing(config.base_dir(), &config.0)
        {
            Ok(true) => api.log_info("Generated compatibility segatools.ini for nicochuniio"),
            Ok(false) => {}
            Err(err) => api.log_warn(&format!(
                "Failed to generate compatibility segatools.ini: {err}"
            )),
        }

        let resolved = applechu_config::resolve_io_dll_path(config.base_dir(), &path);
        let load_path = if resolved.exists() {
            resolved.to_string_lossy().into_owned()
        } else {
            path.clone()
        };

        match unsafe { ExternalChuniIo::load(&load_path) } {
            Ok(external) => {
                let version = external.api_version;
                // 单 DLL 模式由 32 位游戏侧发布 JVS 状态供 64 位 AM Daemon 读取
                if single_dll {
                    let fns = external.jvs_raw_fns();
                    chu2to3::start(api, fns);
                }
                if let Ok(mut guard) = EXTERNAL.lock() {
                    *guard = Some(external);
                }
                api.log_info(&format!(
                    "External ChuniIO loaded: {load_path}, API {version:#06x}"
                ));
                return;
            }
            Err(err @ ExternalChuniIoLoadError::BadExeFormat { .. }) => {
                let msg = err.to_string();
                api.log_error(&msg);
                let title = if cfg!(target_pointer_width = "64") {
                    "AppleChu AM Daemon - 配置错误"
                } else {
                    "AppleChu - 配置错误"
                };
                crate::util::fatal::show_config_error_and_exit(
                    title,
                    &config.config_path(),
                    &[ConfigDiagnostic::error(msg)],
                );
            }
            Err(err) => {
                api.log_warn(&format!(
                    "External ChuniIO failed to load; using keyboard input: {err}"
                ));
            }
        }
    }

    api.log_info("Keyboard input backend enabled");
}

fn external_active() -> bool {
    EXTERNAL
        .lock()
        .map(|guard| guard.is_some())
        .unwrap_or(false)
}

pub fn jvs_init(config: &Config) -> Result<(), i32> {
    let io_config = ChuniIoConfig::load(config);

    #[cfg(all(windows, target_pointer_width = "32"))]
    if chu2to3::producer_active() {
        hresult(chu2to3::producer_jvs_init())?;
        set_opbtn_overlay(&io_config)?;
        return Ok(());
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    if chu2to3::active() {
        set_opbtn_overlay(&io_config)?;
        return Ok(());
    }

    if let Ok(guard) = EXTERNAL.lock() {
        if let Some(external) = guard.as_ref() {
            let status = unsafe { external.jvs_init() };
            hresult(status)?;
            drop(guard);
            set_opbtn_overlay(&io_config)?;
            return Ok(());
        }
    }

    let backend = ChuniIoBackend {
        config: io_config.clone(),
        hand_pos: 0,
        slider_stop: Arc::new(AtomicBool::new(false)),
        slider_thread: None,
    };

    BACKEND.lock().map_err(|_| -1)?.replace(backend);
    set_opbtn_overlay(&io_config)?;
    Ok(())
}

fn set_opbtn_overlay(config: &ChuniIoConfig) -> Result<(), i32> {
    OPBTN_OVERLAY
        .lock()
        .map_err(|_| -1)?
        .replace(OpBtnOverlay::from_config(config));
    Ok(())
}

pub fn jvs_poll(opbtn: &mut u8, beams: &mut u8) {
    let mut handled_externally = false;

    #[cfg(all(windows, target_pointer_width = "64"))]
    if let Some(state) = chu2to3::read() {
        *opbtn = state.opbtn;
        *beams = state.beams;
        handled_externally = true;
    }

    // 单 DLL 模式下由 chu2to3 发布线程独占轮询外部 DLL 的 JVS，避免与 io4 采样线程无锁并发调用
    #[cfg(all(windows, target_pointer_width = "32"))]
    if !handled_externally {
        if let Some(state) = chu2to3::producer_read() {
            *opbtn = state.opbtn;
            *beams = state.beams;
            handled_externally = true;
        }
    }

    if !handled_externally {
        if let Ok(guard) = EXTERNAL.lock() {
            if let Some(external) = guard.as_ref() {
                unsafe { external.jvs_poll(opbtn, beams) };
                handled_externally = true;
            }
        }
    }

    if !handled_externally {
        if let Ok(mut guard) = BACKEND.lock() {
            if let Some(backend) = guard.as_mut() {
                if backend.config.vk_ir_emu != 0 {
                    if is_key_down(backend.config.vk_ir_emu) {
                        backend.hand_pos = (backend.hand_pos + 1).min(6);
                    } else {
                        backend.hand_pos = backend.hand_pos.saturating_sub(1);
                    }

                    for idx in 0..6 {
                        if backend.hand_pos > idx {
                            *beams |= 1 << idx;
                        }
                    }
                } else {
                    for (idx, key) in backend.config.vk_ir.iter().enumerate() {
                        if is_key_down(*key) {
                            *beams |= 1 << idx;
                        } else {
                            *beams &= !(1 << idx);
                        }
                    }
                }
            }
        }
    }

    // 统一在末尾叠加 Test/Service，使 DLL 与 Split 模式也响应 AppleChu.toml 按键
    if let Ok(guard) = OPBTN_OVERLAY.lock() {
        if let Some(overlay) = guard.as_ref() {
            if is_key_down(overlay.vk_test) {
                *opbtn |= OPBTN_TEST;
            }
            if is_key_down(overlay.vk_service) {
                *opbtn |= OPBTN_SERVICE;
            }
        }
    }
}

pub fn jvs_read_coin_counter() -> u16 {
    let mut ext_coins = None;

    #[cfg(all(windows, target_pointer_width = "64"))]
    if let Some(state) = chu2to3::read() {
        ext_coins = Some(state.coin_counter);
    }

    // 与 jvs_poll 一致，单 DLL 模式下直接复用发布线程快照，避免并发触发外部 DLL 投币计数竞态
    #[cfg(all(windows, target_pointer_width = "32"))]
    if ext_coins.is_none() {
        if let Some(state) = chu2to3::producer_read() {
            ext_coins = Some(state.coin_counter);
        }
    }

    if ext_coins.is_none() {
        if let Ok(guard) = EXTERNAL.lock() {
            if let Some(external) = guard.as_ref() {
                ext_coins = Some(unsafe { external.jvs_read_coin() });
            }
        }
    }

    let base_coins = ext_coins.unwrap_or(0);
    let Ok(mut guard) = OPBTN_OVERLAY.lock() else {
        return base_coins;
    };
    let Some(overlay) = guard.as_mut() else {
        return base_coins;
    };
    let pressed = is_key_down(overlay.vk_coin);
    overlay.coin.update(base_coins, pressed, Instant::now())
}

pub fn effective_api_version() -> u16 {
    #[cfg(all(windows, target_pointer_width = "64"))]
    if let Some(version) = chu2to3::api_version() {
        return version;
    }

    if let Ok(guard) = EXTERNAL.lock() {
        if let Some(external) = guard.as_ref() {
            return external.api_version;
        }
    }
    BUILTIN_API_VERSION
}

pub fn slider_init() -> Result<(), i32> {
    #[cfg(all(windows, target_pointer_width = "64"))]
    if chu2to3::active() {
        return Ok(());
    }

    if let Ok(guard) = EXTERNAL.lock() {
        if let Some(external) = guard.as_ref() {
            return hresult(unsafe { external.slider_init() });
        }
    }
    Ok(())
}

pub fn led_init() -> Result<(), i32> {
    #[cfg(all(windows, target_pointer_width = "64"))]
    if chu2to3::active() {
        return Ok(());
    }

    if let Ok(guard) = EXTERNAL.lock() {
        if let Some(external) = guard.as_ref() {
            return hresult(unsafe { external.led_init() });
        }
    }
    Ok(())
}

pub fn slider_start(callback: SliderCallback) {
    #[cfg(all(windows, target_pointer_width = "64"))]
    if chu2to3::active() {
        return;
    }

    if external_active() {
        if let Ok(mut cb) = EXTERNAL_SLIDER_CB.lock() {
            *cb = Some(callback);
        }
        if let Ok(guard) = EXTERNAL.lock() {
            if let Some(external) = guard.as_ref() {
                unsafe { external.slider_start(external_slider_trampoline) };
            }
        }
        return;
    }

    let Ok(mut guard) = BACKEND.lock() else {
        return;
    };
    let Some(backend) = guard.as_mut() else {
        return;
    };
    if backend.slider_thread.is_some() {
        return;
    }

    let keys = backend.config.vk_cell;
    let stop = Arc::new(AtomicBool::new(false));
    backend.slider_stop = stop.clone();
    backend.slider_thread = Some(thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            let mut pressure = [0u8; 32];
            for (idx, key) in keys.iter().enumerate() {
                if is_key_down(*key) {
                    pressure[idx] = 128;
                }
            }
            callback(pressure);
            thread::sleep(Duration::from_millis(1));
        }
    }));
}

pub fn slider_stop() {
    #[cfg(all(windows, target_pointer_width = "64"))]
    if chu2to3::active() {
        return;
    }

    if external_active() {
        if let Ok(guard) = EXTERNAL.lock() {
            if let Some(external) = guard.as_ref() {
                unsafe { external.slider_stop() };
            }
        }
        if let Ok(mut cb) = EXTERNAL_SLIDER_CB.lock() {
            *cb = None;
        }
        return;
    }

    let Ok(mut guard) = BACKEND.lock() else {
        return;
    };
    let Some(backend) = guard.as_mut() else {
        return;
    };
    backend.slider_stop.store(true, Ordering::Relaxed);
    if let Some(thread) = backend.slider_thread.take() {
        let _ = thread.join();
    }
}

unsafe extern "C" fn external_slider_trampoline(state: *const u8) {
    if state.is_null() {
        return;
    }
    let mut pressure = [0u8; 32];
    std::ptr::copy_nonoverlapping(state, pressure.as_mut_ptr(), 32);
    if let Ok(guard) = EXTERNAL_SLIDER_CB.lock() {
        if let Some(callback) = guard.as_ref() {
            callback(pressure);
        }
    }
}

pub fn slider_set_leds(rgb: &[u8]) {
    #[cfg(all(windows, target_pointer_width = "64"))]
    if chu2to3::active() {
        return;
    }

    if let Ok(guard) = EXTERNAL.lock() {
        if let Some(external) = guard.as_ref() {
            unsafe { external.slider_set_leds(rgb.as_ptr()) };
            return;
        }
    }
    led_output::update(2, rgb);
}

pub fn led_set_colors(board: u8, rgb: &mut [u8]) {
    #[cfg(all(windows, target_pointer_width = "64"))]
    if chu2to3::active() {
        return;
    }

    if let Ok(guard) = EXTERNAL.lock() {
        if let Some(external) = guard.as_ref() {
            unsafe { external.led_set_colors(board, rgb.as_mut_ptr()) };
            return;
        }
    }
    led_output::update(board, rgb);
}

/// 返回外部 ChuniIO 路径以及是否需要 chu2to3 单 DLL 桥接
fn chuniio_path(config: &Config) -> (String, bool) {
    match &config.cabinet.controller {
        ControllerMode::Dll(path) => (path.clone(), true),
        ControllerMode::Split => {
            let split = if cfg!(target_pointer_width = "64") {
                config.cabinet.chuniio64.as_deref()
            } else {
                config.cabinet.chuniio32.as_deref()
            };
            (split.unwrap_or("").to_owned(), false)
        }
        ControllerMode::Keyboard | ControllerMode::Native => (String::new(), false),
    }
}

fn hresult(status: i32) -> Result<(), i32> {
    if status < 0 {
        Err(status)
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn is_key_down(vk: i32) -> bool {
    if vk == 0 {
        return false;
    }
    unsafe {
        windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk) & 0x8000u16 as i16
            != 0
    }
}

#[cfg(not(windows))]
fn is_key_down(_vk: i32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_first_then_external_dedups_to_one() {
        let t0 = Instant::now();
        let mut overlay = CoinOverlay::new();
        assert_eq!(overlay.update(0, false, t0), 0);
        assert_eq!(overlay.update(0, true, t0 + Duration::from_millis(10)), 1);
        assert_eq!(overlay.update(1, true, t0 + Duration::from_millis(30)), 1);
        assert_eq!(overlay.update(1, false, t0 + Duration::from_millis(50)), 1);
    }

    #[test]
    fn external_first_then_keyboard_dedups_to_one() {
        let t0 = Instant::now();
        let mut overlay = CoinOverlay::new();
        assert_eq!(overlay.update(0, false, t0), 0);
        assert_eq!(overlay.update(1, false, t0 + Duration::from_millis(10)), 1);
        assert_eq!(overlay.update(1, true, t0 + Duration::from_millis(30)), 1);
        assert_eq!(overlay.update(1, false, t0 + Duration::from_millis(50)), 1);
    }

    #[test]
    fn simultaneous_external_and_keyboard_counts_once() {
        let t0 = Instant::now();
        let mut overlay = CoinOverlay::new();
        assert_eq!(overlay.update(0, false, t0), 0);
        assert_eq!(overlay.update(1, true, t0 + Duration::from_millis(10)), 1);
    }

    #[test]
    fn keyboard_only_increments_immediately_and_again_after_window() {
        let t0 = Instant::now();
        let mut overlay = CoinOverlay::new();
        assert_eq!(overlay.update(0, false, t0), 0);
        assert_eq!(overlay.update(0, true, t0 + Duration::from_millis(10)), 1);
        assert_eq!(overlay.update(0, false, t0 + Duration::from_millis(20)), 1);
        assert_eq!(overlay.update(0, true, t0 + Duration::from_millis(150)), 2);
    }

    #[test]
    fn external_only_increments_normally() {
        let t0 = Instant::now();
        let mut overlay = CoinOverlay::new();
        assert_eq!(overlay.update(0, false, t0), 0);
        assert_eq!(overlay.update(1, false, t0 + Duration::from_millis(10)), 1);
        assert_eq!(overlay.update(2, false, t0 + Duration::from_millis(200)), 2);
    }

    #[test]
    fn double_press_and_double_external_pairs_one_to_one() {
        let t0 = Instant::now();
        let mut overlay = CoinOverlay::new();
        assert_eq!(overlay.update(0, false, t0), 0);
        assert_eq!(overlay.update(0, true, t0 + Duration::from_millis(10)), 1);
        assert_eq!(overlay.update(0, false, t0 + Duration::from_millis(20)), 1);
        assert_eq!(overlay.update(0, true, t0 + Duration::from_millis(30)), 2);
        assert_eq!(overlay.update(1, false, t0 + Duration::from_millis(40)), 2);
        assert_eq!(overlay.update(2, false, t0 + Duration::from_millis(50)), 2);
    }

    #[test]
    fn initial_nonzero_baseline_does_not_suppress_first_keypress() {
        let t0 = Instant::now();
        let mut overlay = CoinOverlay::new();
        assert_eq!(overlay.update(5, false, t0), 5);
        assert_eq!(overlay.update(5, true, t0 + Duration::from_millis(10)), 6);
    }

    #[test]
    fn external_reset_to_zero_does_not_cancel_pending_keypress() {
        let t0 = Instant::now();
        let mut overlay = CoinOverlay::new();
        assert_eq!(overlay.update(5, false, t0), 5);
        assert_eq!(overlay.update(5, true, t0 + Duration::from_millis(10)), 6);
        assert_eq!(overlay.update(0, false, t0 + Duration::from_millis(20)), 1);
    }
}
