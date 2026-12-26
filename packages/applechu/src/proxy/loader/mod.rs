pub mod console;
pub mod crash_dump;
pub mod crash_ui;
pub mod crash_zip;
pub mod dependency;
pub mod exit_trace;
mod external;
pub mod frame_hook;
pub mod hot_reload;
pub mod log;
pub mod metadata;
pub mod pe;
pub mod scanner;
pub mod seh;
pub mod state;
pub mod stdio_capture;

use std::ffi::c_char;
use std::fs::File;

use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;

use chu_abi::{ChuModInfo, CHUMOD_API_VERSION};

use crate::config::Config;
use crate::proxy::api_impl;

use self::log::{log_error, log_info, write_log_inner};
use self::pe::{get_self_base_dir, parse_game_info};
use self::seh::{call_mod_on_ready, call_mod_shutdown};
use self::state::STATE;

extern "system" {
    fn FreeLibrary(module: *mut std::ffi::c_void) -> i32;
}

pub unsafe fn load_mods() {
    let mut state = STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.loaded {
        return;
    }
    state.loaded = true;

    let base_dir = match get_self_base_dir() {
        Some(d) => d,
        None => return,
    };
    let config = Config::global(&base_dir);
    let enable_console = config.advanced.enable_console;
    console::init(&mut state, enable_console);

    state.base_dir = base_dir.clone();
    // 日志更名后清理旧文件，避免用户把上一次运行的内容当成当前日志
    let _ = std::fs::remove_file(format!("{}\\chumod_loader.log", base_dir));
    let _ = std::fs::remove_file(format!("{}\\hijack_diag.log", base_dir));
    let _ = std::fs::remove_file(format!("{}\\bootstrap_diag.log", base_dir));
    state.log_file = File::create(format!("{}\\applechu.log", base_dir)).ok();
    write_log_inner(
        &mut state,
        &format!("Game-side initialization: directory={base_dir}"),
    );
    drop(state);

    // 必须在释放 STATE 锁后启动管道捕获，避免读线程回写日志时死锁
    stdio_capture::install();

    api_impl::init();

    let game = GetModuleHandleA(b"chusanApp.exe\0".as_ptr());
    let (game_size, text_base, text_size, rdata_base, rdata_size) = if !game.is_null() {
        parse_game_info(game)
    } else {
        (0, 0, 0, 0, 0)
    };
    api_impl::set_rtti_info(rdata_base, rdata_size as usize, text_base);

    let game_module_str: *const c_char = if !game.is_null() {
        b"chusanApp.exe\0".as_ptr().cast()
    } else {
        std::ptr::null()
    };
    let loader_ver = applechu_config::SEMVER_CSTR.as_ptr().cast();
    let info = ChuModInfo {
        api_version: CHUMOD_API_VERSION,
        loader_version: loader_ver,
        game_module: game_module_str,
        game_base: if !game.is_null() { game as usize } else { 0 },
        game_size,
        text_base,
        text_size,
        rdata_base,
        rdata_size,
    };
    let api = api_impl::get_api();
    let builtin_loaded = crate::chumod_init(&info, api) == 0;
    if let Ok(mut state) = STATE.lock() {
        state.builtin_loaded = builtin_loaded;
    }
    if builtin_loaded {
        log_info("AppleChu game module loaded");
    } else {
        log_error("AppleChu game module initialization failed");
    }

    external::load(&base_dir, &info, api);

    let mut state = STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let count = state.mods.len();
    write_log_inner(&mut state, &format!("External modules loaded: {count}"));
    let ready_mods: Vec<_> = state
        .mods
        .iter()
        .filter_map(|m| m.on_ready.map(|on_ready| (m.name.clone(), on_ready)))
        .collect();
    drop(state);

    for (name, on_ready) in ready_mods {
        call_mod_on_ready(&name, on_ready);
    }

    frame_hook::start_if_needed();
    hot_reload::start_monitor();
}

pub unsafe fn unload_mods() {
    hot_reload::stop_monitor();
    frame_hook::stop();
    let (mods, builtin_loaded) = {
        let mut state = STATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mods: Vec<_> = state.mods.drain(..).rev().collect();
        state.loaded = false;
        let builtin_loaded = state.builtin_loaded;
        state.builtin_loaded = false;
        (mods, builtin_loaded)
    };

    // 释放 STATE 锁后再执行模块卸载回调，避免 shutdown 中调用日志或 OutputDebugString 死锁
    for m in mods {
        log_info(&format!("Unloading external module: {}", m.name));
        if let Some(shutdown) = m.shutdown {
            call_mod_shutdown(&m.name, shutdown);
        }
        if !m.handle.is_null() {
            crate::util::debug_output::uninstall(m.handle);
            FreeLibrary(m.handle);
        }
    }

    if builtin_loaded {
        crate::chumod_shutdown();
    }

    api_impl::shutdown();

    let mut state = STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    write_log_inner(&mut state, "Game side stopped");
    state.log_file = None;
}
