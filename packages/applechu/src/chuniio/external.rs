mod debug_output;

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{FreeLibrary, GetLastError, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

const ERROR_BAD_EXE_FORMAT: u32 = 193;

#[derive(Debug)]
pub enum ExternalChuniIoLoadError {
    BadExeFormat { path: String },
    Other(String),
}

impl std::fmt::Display for ExternalChuniIoLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadExeFormat { path } => write!(
                f,
                "无法加载外部 ChuniIO DLL（{path}）：文件位数或格式与当前进程不匹配（Win32 错误 {ERROR_BAD_EXE_FORMAT}）"
            ),
            Self::Other(msg) => f.write_str(msg),
        }
    }
}

fn string_to_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

type GetApiVersionFn = unsafe extern "C" fn() -> u16;
type JvsInitFn = unsafe extern "C" fn() -> i32;
type JvsPollFn = unsafe extern "C" fn(*mut u8, *mut u8);
type JvsReadCoinFn = unsafe extern "C" fn(*mut u16);
type SliderInitFn = unsafe extern "C" fn() -> i32;
type SliderCallbackRaw = unsafe extern "C" fn(*const u8);
type SliderStartFn = unsafe extern "C" fn(SliderCallbackRaw);
type SliderStopFn = unsafe extern "C" fn();
type SliderSetLedsFn = unsafe extern "C" fn(*const u8);
type LedInitFn = unsafe extern "C" fn() -> i32;
type LedSetColorsFn = unsafe extern "C" fn(u8, *mut u8);

pub struct ExternalChuniIo {
    pub api_version: u16,
    jvs_init: JvsInitFn,
    jvs_poll: JvsPollFn,
    jvs_read_coin: JvsReadCoinFn,
    slider_init: SliderInitFn,
    slider_start: SliderStartFn,
    slider_stop: SliderStopFn,
    slider_set_leds: Option<SliderSetLedsFn>,
    led_init: Option<LedInitFn>,
    led_set_colors: Option<LedSetColorsFn>,
}

unsafe impl Send for ExternalChuniIo {}
unsafe impl Sync for ExternalChuniIo {}

/// Raw JVS function pointers extracted from an external IO DLL, used by the
/// chu2to3 shared-memory producer thread so it can poll the DLL directly
/// without contending for the global EXTERNAL mutex.
#[derive(Clone, Copy)]
pub struct JvsRawFns {
    pub api_version: u16,
    jvs_init: JvsInitFn,
    jvs_poll: JvsPollFn,
    jvs_read_coin: JvsReadCoinFn,
}

unsafe impl Send for JvsRawFns {}
unsafe impl Sync for JvsRawFns {}

impl JvsRawFns {
    pub unsafe fn jvs_init(&self) -> i32 {
        let status = (self.jvs_init)();
        debug_output::log_init_status("JVS", status);
        status
    }

    pub unsafe fn jvs_poll(&self, opbtn: &mut u8, beams: &mut u8) {
        (self.jvs_poll)(opbtn, beams);
    }

    pub unsafe fn jvs_read_coin(&self) -> u16 {
        let mut total = 0u16;
        (self.jvs_read_coin)(&mut total);
        total
    }
}

unsafe fn resolve(module: HMODULE, name: &[u8]) -> Option<*const c_void> {
    GetProcAddress(module, name.as_ptr()).map(|proc| proc as *const c_void)
}

unsafe fn resolve_any(module: HMODULE, names: &[&[u8]]) -> Option<*const c_void> {
    names.iter().find_map(|name| resolve(module, name))
}

impl ExternalChuniIo {
    pub unsafe fn load(path: &str) -> Result<Self, ExternalChuniIoLoadError> {
        let wide = string_to_wide(path);
        let module = LoadLibraryW(wide.as_ptr());
        if module.is_null() {
            let err = GetLastError();
            if err == ERROR_BAD_EXE_FORMAT {
                return Err(ExternalChuniIoLoadError::BadExeFormat {
                    path: path.to_owned(),
                });
            }
            return Err(ExternalChuniIoLoadError::Other(format!(
                "LoadLibraryW failed for {path}, Win32 error {err}"
            )));
        }

        #[cfg(target_arch = "x86")]
        crate::proxy::loader::stdio_capture::rebind_loaded_crts();

        let loaded = Self::load_from_module(module).map_err(ExternalChuniIoLoadError::Other);
        if loaded.is_err() {
            debug_output::uninstall(module);
            FreeLibrary(module);
        }
        loaded
    }

    unsafe fn load_from_module(module: HMODULE) -> Result<Self, String> {
        // 提前安装调试输出捕获，兼容在 chuni_io_get_api_version 内就打印日志的 DLL（如 StavonaIO）
        debug_output::install(module);

        let api_version = resolve_any(
            module,
            &[
                b"chuni_io_get_api_version\0",
                b"chu2to3_io_get_api_version\0",
            ],
        )
        .map(|proc| {
            let func: GetApiVersionFn = std::mem::transmute(proc);
            func()
        })
        .unwrap_or(0x0100);

        if api_version >= 0x0200 {
            return Err(format!(
                "unsupported chuniio API version {api_version:#06x}"
            ));
        }

        let jvs_init: JvsInitFn = std::mem::transmute(
            resolve_any(module, &[b"chuni_io_jvs_init\0", b"chu2to3_io_jvs_init\0"])
                .ok_or("missing chuni_io_jvs_init/chu2to3_io_jvs_init")?,
        );
        let jvs_poll: JvsPollFn = std::mem::transmute(
            resolve_any(module, &[b"chuni_io_jvs_poll\0", b"chu2to3_io_jvs_poll\0"])
                .ok_or("missing chuni_io_jvs_poll/chu2to3_io_jvs_poll")?,
        );
        let jvs_read_coin: JvsReadCoinFn = std::mem::transmute(
            resolve_any(
                module,
                &[
                    b"chuni_io_jvs_read_coin_counter\0",
                    b"chu2to3_io_jvs_read_coin_counter\0",
                ],
            )
            .ok_or("missing chuni_io_jvs_read_coin_counter/chu2to3_io_jvs_read_coin_counter")?,
        );
        let slider_init: SliderInitFn = std::mem::transmute(
            resolve_any(
                module,
                &[b"chuni_io_slider_init\0", b"chu2to3_io_slider_init\0"],
            )
            .ok_or("missing chuni_io_slider_init/chu2to3_io_slider_init")?,
        );
        let slider_start: SliderStartFn = std::mem::transmute(
            resolve_any(
                module,
                &[b"chuni_io_slider_start\0", b"chu2to3_io_slider_start\0"],
            )
            .ok_or("missing chuni_io_slider_start/chu2to3_io_slider_start")?,
        );
        let slider_stop: SliderStopFn = std::mem::transmute(
            resolve_any(
                module,
                &[b"chuni_io_slider_stop\0", b"chu2to3_io_slider_stop\0"],
            )
            .ok_or("missing chuni_io_slider_stop/chu2to3_io_slider_stop")?,
        );
        let slider_set_leds = resolve_any(
            module,
            &[
                b"chuni_io_slider_set_leds\0",
                b"chu2to3_io_slider_set_leds\0",
            ],
        )
        .map(|proc| std::mem::transmute(proc));

        // 部分控制器 DLL（如 yubideck/tasoller/StavonaIO/mux）为保持 v1 IR 顺序仅上报 0x0100/0x0101，
        // 但真实实现了侧灯/塔灯导出；只要导出存在即解析，api_version 仅用于 IR 映射兼容
        let led_init = resolve_any(module, &[b"chuni_io_led_init\0", b"chu2to3_io_led_init\0"])
            .map(|proc| std::mem::transmute(proc));
        let led_set_colors = resolve_any(
            module,
            &[b"chuni_io_led_set_colors\0", b"chu2to3_io_led_set_colors\0"],
        )
        .map(|proc| std::mem::transmute(proc));

        Ok(Self {
            api_version,
            jvs_init,
            jvs_poll,
            jvs_read_coin,
            slider_init,
            slider_start,
            slider_stop,
            slider_set_leds,
            led_init,
            led_set_colors,
        })
    }

    pub unsafe fn jvs_init(&self) -> i32 {
        let status = (self.jvs_init)();
        debug_output::log_init_status("JVS", status);
        status
    }

    pub unsafe fn slider_init(&self) -> i32 {
        let status = (self.slider_init)();
        debug_output::log_init_status("slider", status);
        status
    }

    pub unsafe fn led_init(&self) -> i32 {
        let status = self.led_init.map_or(0, |func| func());
        debug_output::log_init_status("LED", status);
        status
    }

    pub unsafe fn jvs_poll(&self, opbtn: &mut u8, beams: &mut u8) {
        (self.jvs_poll)(opbtn, beams);
    }

    /// 获取原始 JVS 函数指针供 chu2to3 发布线程使用
    /// 发布线程直接轮询外部 DLL
    pub fn jvs_raw_fns(&self) -> JvsRawFns {
        JvsRawFns {
            api_version: self.api_version,
            jvs_init: self.jvs_init,
            jvs_poll: self.jvs_poll,
            jvs_read_coin: self.jvs_read_coin,
        }
    }

    pub unsafe fn jvs_read_coin(&self) -> u16 {
        let mut total = 0u16;
        (self.jvs_read_coin)(&mut total);
        total
    }

    pub unsafe fn slider_start(&self, callback: SliderCallbackRaw) {
        (self.slider_start)(callback);
    }

    pub unsafe fn slider_stop(&self) {
        (self.slider_stop)();
    }

    pub unsafe fn slider_set_leds(&self, rgb: *const u8) {
        if let Some(func) = self.slider_set_leds {
            func(rgb);
        }
    }

    pub unsafe fn led_set_colors(&self, board: u8, rgb: *mut u8) {
        if let Some(func) = self.led_set_colors {
            func(board, rgb);
        }
    }
}
