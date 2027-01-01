//! 游戏原生底部按钮共享层 (`projView::ButtonObject`)
//!
//! 统一封装黄 / 绿 / 红原生 SurfRide 按钮渲染、手台 LED 联动、触摸轮询与自定义文本叠加

pub mod color;
pub mod discover;
mod render;
pub mod srd;
#[cfg(test)]
mod tests;

use std::ffi::CString;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::util::api::Api;

#[allow(unused_imports)]
pub use color::{
    normalize_key_range, resolve_width, slider_led_units, ButtonColor, ButtonSlotWidth,
    ColorVisualProfile, LayoutMode, ResolvedSlotWidth,
};
#[allow(unused_imports)]
pub use discover::ButtonSymbols;
#[allow(unused_imports)]
pub use srd::{
    sr_rgba, BUTTON_SET_CHAT, BUTTON_SET_MATE_GARDEN_CHEER, BUTTON_SET_MUSIC_RESULT,
    BUTTON_SET_MUSIC_RESULT_NET_BATTLE, SLIDER_KEY_COUNT, SLOT_COUNT,
};

use render::{
    apply_button_visual, apply_label_overlay, apply_slider_led, blink_slider_led, clear_slider_led,
    current_button_set_id, hide_button_visual, hide_label_overlay, is_anim_queue_busy, is_sr_ready,
    play_action_effect, poll_slider_triggered, query_layout_mode, ActiveLabelLayer, SlotLabel,
};

type ImplUpdateFn = unsafe extern "thiscall" fn(*mut u8);
type ImplResetFn = unsafe extern "thiscall" fn(*mut u8);
type ImplSetButtonSetFn = unsafe extern "thiscall" fn(*mut u8, *const i32, *const u32);
type ImplHideFn = unsafe extern "thiscall" fn(*mut u8, u8);
type ImplHideNoArgFn = unsafe extern "thiscall" fn(*mut u8);
type ImplGetTriggeredFn = unsafe extern "thiscall" fn(*mut u8, *mut i32) -> *mut i32;

/// [`register_button`] 返回的按钮句柄
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ButtonHandle(u32);

/// 投递给 [`CustomButtonSpec`] 回调的触摸触发事件
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonTriggerEvent {
    pub handle: ButtonHandle,
    pub button_set_id: i32,
    pub slot: u8,
    pub color: ButtonColor,
}

pub type ButtonTriggerCallback = fn(ButtonTriggerEvent);
pub type ButtonConditionFn = fn() -> bool;

/// 在指定 `MenuButtonSet` 注入原生底部按钮的配置描述
#[derive(Clone, Debug)]
pub struct CustomButtonSpec {
    pub button_set_id: i32,
    pub slot: u8,
    pub key_range: Option<(u8, u8)>,
    pub color: ButtonColor,
    pub width: ButtonSlotWidth,
    pub label: Option<String>,
    pub label_color: Option<u32>,
    pub enabled: bool,
    pub cooldown_frames: u32,
    pub condition: Option<ButtonConditionFn>,
    pub on_trigger: Option<ButtonTriggerCallback>,
}

impl CustomButtonSpec {
    pub fn new(button_set_id: i32, slot: u8, color: ButtonColor) -> Self {
        Self {
            button_set_id,
            slot,
            key_range: None,
            color,
            width: ButtonSlotWidth::Auto,
            label: None,
            label_color: None,
            enabled: true,
            cooldown_frames: 15,
            condition: None,
            on_trigger: None,
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn with_label_color(mut self, sr_rgba_color: u32) -> Self {
        self.label_color = Some(sr_rgba_color);
        self
    }

    pub fn with_width(mut self, width: ButtonSlotWidth) -> Self {
        self.width = width;
        self
    }

    pub fn with_key_range(mut self, start_key: u8, end_key: u8) -> Self {
        self.key_range = Some((start_key, end_key));
        self
    }

    pub fn with_condition(mut self, condition: ButtonConditionFn) -> Self {
        self.condition = Some(condition);
        self
    }

    pub fn with_on_trigger(mut self, on_trigger: ButtonTriggerCallback) -> Self {
        self.on_trigger = Some(on_trigger);
        self
    }
}

struct RegisteredButton {
    handle: ButtonHandle,
    spec: CustomButtonSpec,
    label_cstr: Option<CString>,
    cooldown_left: u32,
    triggered_latched: bool,
    shown_in_current_set: bool,
    last_enabled: bool,
    last_color: ButtonColor,
    last_key_range: (u8, u8),
}

struct RuntimeState {
    buttons: Vec<RegisteredButton>,
    dirty: bool,
    wait_for_queue: bool,
    owned_label_layer: ActiveLabelLayer,
    active_set_id: i32,
}

impl RuntimeState {
    const fn new() -> Self {
        Self {
            buttons: Vec::new(),
            dirty: false,
            wait_for_queue: false,
            owned_label_layer: ActiveLabelLayer::None,
            active_set_id: -1,
        }
    }
}

static SYMBOLS: OnceLock<ButtonSymbols> = OnceLock::new();
static API_HANDLE: OnceLock<Api> = OnceLock::new();
static INIT_LOCK: Mutex<()> = Mutex::new(());
static STATE: Mutex<RuntimeState> = Mutex::new(RuntimeState::new());
static NEXT_HANDLE: AtomicU32 = AtomicU32::new(1);
static HOOKS_INSTALLED: AtomicU32 = AtomicU32::new(0);
static LIVE_IMPL_PTR: AtomicUsize = AtomicUsize::new(0);
static CURRENT_SET_ID: AtomicI32 = AtomicI32::new(-1);

static ORIG_UPDATE: AtomicUsize = AtomicUsize::new(0);
static ORIG_RESET: AtomicUsize = AtomicUsize::new(0);
static ORIG_SET_BUTTON_SET: AtomicUsize = AtomicUsize::new(0);
static ORIG_HIDE: AtomicUsize = AtomicUsize::new(0);
static ORIG_GET_TRIGGERED: AtomicUsize = AtomicUsize::new(0);

/// 解析符号并安装 `ButtonObject::Impl` 共享 Hook (幂等)
pub fn ensure_initialized(api: &Api) -> Result<(), String> {
    let _guard = INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if HOOKS_INSTALLED.load(Ordering::Acquire) != 0 {
        return Ok(());
    }

    let syms = match SYMBOLS.get() {
        Some(existing) => *existing,
        None => {
            let discovered = discover::discover(api)?;
            let _ = SYMBOLS.set(discovered);
            discovered
        }
    };
    let _ = API_HANDLE.set(*api);

    let hide_detour = if syms.impl_hide_has_arg {
        hook_hide as *const () as usize
    } else {
        hook_hide_no_arg as *const () as usize
    };
    let hooks = [
        (
            syms.impl_set_button_set,
            hook_set_button_set as *const () as usize,
            &ORIG_SET_BUTTON_SET,
            "Impl::setButtonSet",
        ),
        (syms.impl_hide, hide_detour, &ORIG_HIDE, "Impl::hide"),
        (
            syms.impl_update,
            hook_update as *const () as usize,
            &ORIG_UPDATE,
            "Impl::update",
        ),
        (
            syms.impl_reset,
            hook_reset as *const () as usize,
            &ORIG_RESET,
            "Impl::reset",
        ),
        (
            syms.impl_get_triggered_button,
            hook_get_triggered as *const () as usize,
            &ORIG_GET_TRIGGERED,
            "Impl::getTriggeredButton",
        ),
    ];
    let mut installed: Vec<(usize, &AtomicUsize)> = Vec::with_capacity(hooks.len());
    for (target, detour, orig_slot, label) in hooks {
        if let Err(err) = install_hook(api, target, detour, orig_slot, label) {
            for (prev_target, prev_slot) in installed.into_iter().rev() {
                let _ = api.hook_disable(prev_target);
                let _ = api.hook_remove(prev_target);
                prev_slot.store(0, Ordering::Release);
            }
            return Err(err);
        }
        installed.push((target, orig_slot));
    }

    HOOKS_INSTALLED.store(1, Ordering::Release);
    api.log_info(&format!(
        "Native button layer ready (setButtonSet=0x{:08X}, update=0x{:08X}, mateGarden={})",
        syms.impl_set_button_set,
        syms.impl_update,
        syms.mate_garden_ref_ids.is_some()
    ));
    Ok(())
}

pub fn shutdown() {
    let _guard = INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let impl_ptr = LIVE_IMPL_PTR.swap(0, Ordering::AcqRel) as *mut u8;
    if let Ok(mut state) = STATE.lock() {
        if let Some(syms) = SYMBOLS.get() {
            if !impl_ptr.is_null() {
                let prev_set_id = unsafe { current_button_set_id(syms, impl_ptr) };
                for btn in &state.buttons {
                    if btn.shown_in_current_set {
                        unsafe {
                            hide_button_visual(syms, impl_ptr, btn.spec.slot, false);
                            clear_slider_led(syms, btn.last_key_range.0, btn.last_key_range.1);
                        }
                    }
                }
                if state.owned_label_layer != ActiveLabelLayer::None {
                    unsafe {
                        hide_label_overlay(syms, impl_ptr, prev_set_id, state.owned_label_layer);
                    }
                }
            }
        }
        state.buttons.clear();
        state.dirty = false;
        state.wait_for_queue = false;
        state.owned_label_layer = ActiveLabelLayer::None;
        state.active_set_id = -1;
    }
    CURRENT_SET_ID.store(-1, Ordering::Release);
    if HOOKS_INSTALLED.swap(0, Ordering::AcqRel) != 0 {
        if let (Some(api), Some(syms)) = (API_HANDLE.get(), SYMBOLS.get()) {
            for target in [
                syms.impl_get_triggered_button,
                syms.impl_reset,
                syms.impl_update,
                syms.impl_hide,
                syms.impl_set_button_set,
            ] {
                let _ = api.hook_disable(target);
                let _ = api.hook_remove(target);
            }
        }
    }
    ORIG_UPDATE.store(0, Ordering::Release);
    ORIG_RESET.store(0, Ordering::Release);
    ORIG_SET_BUTTON_SET.store(0, Ordering::Release);
    ORIG_HIDE.store(0, Ordering::Release);
    ORIG_GET_TRIGGERED.store(0, Ordering::Release);
}

pub fn is_available() -> bool {
    HOOKS_INSTALLED.load(Ordering::Acquire) != 0 && SYMBOLS.get().is_some()
}

pub fn current_button_set() -> Option<i32> {
    let id = CURRENT_SET_ID.load(Ordering::Acquire);
    (id >= 0).then_some(id)
}

pub fn register_button(api: &Api, spec: CustomButtonSpec) -> Result<ButtonHandle, String> {
    if (spec.slot as usize) >= SLOT_COUNT {
        return Err(format!("invalid button slot {} (must be 0..7)", spec.slot));
    }
    if let Some(range) = spec.key_range {
        if normalize_key_range(range).is_none() {
            return Err(format!("invalid slider key range {:?}", range));
        }
    }

    ensure_initialized(api)?;

    let handle = ButtonHandle(NEXT_HANDLE.fetch_add(1, Ordering::Relaxed));
    let label_cstr = spec.label.as_deref().and_then(|s| CString::new(s).ok());
    let enabled = spec.enabled;
    let color = spec.color;

    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.buttons.push(RegisteredButton {
        handle,
        spec,
        label_cstr,
        cooldown_left: 0,
        triggered_latched: false,
        shown_in_current_set: false,
        last_enabled: enabled,
        last_color: color,
        last_key_range: (0, 1),
    });
    state.dirty = true;
    Ok(handle)
}

pub fn unregister_button(handle: ButtonHandle) {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pos) = state.buttons.iter().position(|b| b.handle == handle) {
        let removed = state.buttons.remove(pos);
        if removed.shown_in_current_set {
            if let Some(syms) = SYMBOLS.get() {
                let impl_ptr = LIVE_IMPL_PTR.load(Ordering::Acquire) as *mut u8;
                if !impl_ptr.is_null() {
                    unsafe {
                        hide_button_visual(syms, impl_ptr, removed.spec.slot, true);
                        clear_slider_led(syms, removed.last_key_range.0, removed.last_key_range.1);
                    }
                }
            }
        }
        state.dirty = true;
    }
}

pub fn set_button_enabled(handle: ButtonHandle, enabled: bool) {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(btn) = state.buttons.iter_mut().find(|b| b.handle == handle) {
        if btn.spec.enabled != enabled {
            btn.spec.enabled = enabled;
            state.dirty = true;
        }
    }
}

pub fn set_button_color(handle: ButtonHandle, color: ButtonColor) {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(btn) = state.buttons.iter_mut().find(|b| b.handle == handle) {
        if btn.spec.color != color {
            btn.spec.color = color;
            state.dirty = true;
        }
    }
}

pub fn set_button_label(handle: ButtonHandle, label: Option<String>) {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(btn) = state.buttons.iter_mut().find(|b| b.handle == handle) {
        btn.label_cstr = label.as_deref().and_then(|s| CString::new(s).ok());
        btn.spec.label = label;
        state.dirty = true;
    }
}

pub fn take_triggered(handle: ButtonHandle) -> bool {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(btn) = state.buttons.iter_mut().find(|b| b.handle == handle) {
        let was = btn.triggered_latched;
        btn.triggered_latched = false;
        return was;
    }
    false
}

pub fn trigger_effect(handle: ButtonHandle) {
    let state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(btn) = state
        .buttons
        .iter()
        .find(|b| b.handle == handle && b.shown_in_current_set)
    else {
        return;
    };
    let Some(syms) = SYMBOLS.get() else {
        return;
    };
    let impl_ptr = LIVE_IMPL_PTR.load(Ordering::Acquire) as *mut u8;
    if impl_ptr.is_null() {
        return;
    }
    let slot = btn.spec.slot;
    let (k0, k1) = btn.last_key_range;
    drop(state);
    unsafe {
        play_action_effect(syms, impl_ptr, slot);
        blink_slider_led(syms, k0, k1);
    }
}

fn install_hook(
    api: &Api,
    target: usize,
    detour: usize,
    orig_slot: &AtomicUsize,
    label: &str,
) -> Result<(), String> {
    let Some(orig) = api.hook_create(target, detour) else {
        return Err(format!("failed to create hook {label} @ 0x{target:08X}"));
    };
    orig_slot.store(orig, Ordering::Release);
    if !api.hook_enable(target) {
        let _ = api.hook_remove(target);
        orig_slot.store(0, Ordering::Release);
        return Err(format!("failed to enable hook {label} @ 0x{target:08X}"));
    }
    Ok(())
}

unsafe extern "thiscall" fn hook_set_button_set(
    this: *mut u8,
    set_id_ptr: *const i32,
    mode_ptr: *const u32,
) {
    LIVE_IMPL_PTR.store(this as usize, Ordering::Release);
    let syms = SYMBOLS.get();
    let new_set_id = if !set_id_ptr.is_null() {
        *set_id_ptr
    } else {
        -1
    };

    // 在原生切换执行前为上一个按钮集上的自定义按钮播放退场动画并清理手台 LED
    if let Some(syms) = syms {
        let prev_set_id = current_button_set_id(syms, this);
        if prev_set_id != new_set_id {
            if let Ok(mut state) = STATE.lock() {
                for btn in &mut state.buttons {
                    if btn.shown_in_current_set {
                        hide_button_visual(syms, this, btn.spec.slot, true);
                        clear_slider_led(syms, btn.last_key_range.0, btn.last_key_range.1);
                        btn.shown_in_current_set = false;
                        btn.triggered_latched = false;
                    }
                }
                if state.owned_label_layer != ActiveLabelLayer::None {
                    hide_label_overlay(syms, this, prev_set_id, state.owned_label_layer);
                    state.owned_label_layer = ActiveLabelLayer::None;
                }
            }
        }
    }

    let orig_addr = ORIG_SET_BUTTON_SET.load(Ordering::Acquire);
    if orig_addr != 0 {
        let orig: ImplSetButtonSetFn = std::mem::transmute(orig_addr);
        orig(this, set_id_ptr, mode_ptr);
    }

    if let Some(syms) = syms {
        let active_id = current_button_set_id(syms, this);
        CURRENT_SET_ID.store(active_id, Ordering::Release);
        let queue_busy = is_anim_queue_busy(syms, this);
        let cond_results = if !queue_busy && active_id >= 0 {
            evaluate_conditions_for_set(active_id)
        } else {
            Vec::new()
        };
        if let Ok(mut state) = STATE.lock() {
            state.active_set_id = active_id;
            state.dirty = true;
            state.wait_for_queue = queue_busy;
            if !state.wait_for_queue {
                sync_buttons_locked(syms, this, &mut state, true, &cond_results);
            }
        }
    }
}

unsafe fn cleanup_before_hide(this: *mut u8, immediate: bool) {
    LIVE_IMPL_PTR.store(this as usize, Ordering::Release);
    if let Some(syms) = SYMBOLS.get() {
        let prev_set_id = current_button_set_id(syms, this);
        if let Ok(mut state) = STATE.lock() {
            for btn in &mut state.buttons {
                if btn.shown_in_current_set {
                    hide_button_visual(syms, this, btn.spec.slot, !immediate);
                    clear_slider_led(syms, btn.last_key_range.0, btn.last_key_range.1);
                    btn.shown_in_current_set = false;
                    btn.triggered_latched = false;
                }
            }
            if state.owned_label_layer != ActiveLabelLayer::None {
                hide_label_overlay(syms, this, prev_set_id, state.owned_label_layer);
                state.owned_label_layer = ActiveLabelLayer::None;
            }
            state.active_set_id = -1;
            state.wait_for_queue = false;
            state.dirty = false;
        }
    }
    CURRENT_SET_ID.store(-1, Ordering::Release);
}

unsafe extern "thiscall" fn hook_hide(this: *mut u8, immediate: u8) {
    cleanup_before_hide(this, immediate != 0);
    let orig_addr = ORIG_HIDE.load(Ordering::Acquire);
    if orig_addr != 0 {
        let orig: ImplHideFn = std::mem::transmute(orig_addr);
        orig(this, immediate);
    }
}

unsafe extern "thiscall" fn hook_hide_no_arg(this: *mut u8) {
    cleanup_before_hide(this, false);
    let orig_addr = ORIG_HIDE.load(Ordering::Acquire);
    if orig_addr != 0 {
        let orig: ImplHideNoArgFn = std::mem::transmute(orig_addr);
        orig(this);
    }
}

unsafe extern "thiscall" fn hook_reset(this: *mut u8) {
    LIVE_IMPL_PTR.store(this as usize, Ordering::Release);
    CURRENT_SET_ID.store(-1, Ordering::Release);
    if let Ok(mut state) = STATE.lock() {
        for btn in &mut state.buttons {
            btn.shown_in_current_set = false;
            btn.triggered_latched = false;
            btn.cooldown_left = 0;
        }
        state.owned_label_layer = ActiveLabelLayer::None;
        state.active_set_id = -1;
        state.wait_for_queue = false;
        state.dirty = false;
    }

    let orig_addr = ORIG_RESET.load(Ordering::Acquire);
    if orig_addr != 0 {
        let orig: ImplResetFn = std::mem::transmute(orig_addr);
        orig(this);
    }
}

unsafe extern "thiscall" fn hook_update(this: *mut u8) {
    LIVE_IMPL_PTR.store(this as usize, Ordering::Release);

    let orig_addr = ORIG_UPDATE.load(Ordering::Acquire);
    if orig_addr != 0 {
        let orig: ImplUpdateFn = std::mem::transmute(orig_addr);
        orig(this);
    }

    let Some(syms) = SYMBOLS.get() else {
        return;
    };
    if !is_sr_ready(syms, this) {
        return;
    }

    let active_id = current_button_set_id(syms, this);
    CURRENT_SET_ID.store(active_id, Ordering::Release);
    if active_id < 0 {
        return;
    }

    let queue_busy = is_anim_queue_busy(syms, this);
    // 在 STATE 锁外评估动态显示条件 避免条件回调重入按钮 API 导致死锁
    let cond_results = if !queue_busy {
        evaluate_conditions_for_set(active_id)
    } else {
        Vec::new()
    };
    let mut fired_events: Vec<(Option<ButtonTriggerCallback>, ButtonTriggerEvent)> = Vec::new();

    if let Ok(mut state) = STATE.lock() {
        if state.buttons.is_empty() {
            return;
        }

        if state.active_set_id != active_id {
            state.active_set_id = active_id;
            state.dirty = true;
            state.wait_for_queue = queue_busy;
        }

        if queue_busy {
            state.wait_for_queue = true;
            return;
        }

        let play_in = state.wait_for_queue;
        if state.wait_for_queue || state.dirty {
            state.wait_for_queue = false;
            sync_buttons_locked(syms, this, &mut state, play_in, &cond_results);
        } else {
            let condition_changed = state.buttons.iter().any(|btn| {
                btn.spec.button_set_id == active_id && {
                    let should_show = cond_results
                        .iter()
                        .find(|&&(h, _)| h == btn.handle)
                        .map(|&(_, ok)| ok)
                        .unwrap_or(false);
                    should_show != btn.shown_in_current_set
                }
            });
            if condition_changed {
                sync_buttons_locked(syms, this, &mut state, true, &cond_results);
            }
        }

        // 轮询当前按钮集上已启用自定义按钮的手台触摸输入
        for btn in &mut state.buttons {
            if btn.cooldown_left > 0 {
                btn.cooldown_left -= 1;
            }
            if !btn.shown_in_current_set || !btn.spec.enabled || btn.cooldown_left > 0 {
                continue;
            }
            let (k0, k1) = btn.last_key_range;
            if poll_slider_triggered(syms, k0, k1) {
                btn.cooldown_left = btn.spec.cooldown_frames;
                btn.triggered_latched = true;
                play_action_effect(syms, this, btn.spec.slot);
                blink_slider_led(syms, k0, k1);
                fired_events.push((
                    btn.spec.on_trigger,
                    ButtonTriggerEvent {
                        handle: btn.handle,
                        button_set_id: active_id,
                        slot: btn.spec.slot,
                        color: btn.spec.color,
                    },
                ));
            }
        }
    }

    // 在 STATE 锁外调用回调避免回调内修改按钮状态导致死锁
    for (cb, ev) in fired_events {
        if let Some(callback) = cb {
            callback(ev);
        }
    }
}

unsafe extern "thiscall" fn hook_get_triggered(this: *mut u8, out_id: *mut i32) -> *mut i32 {
    LIVE_IMPL_PTR.store(this as usize, Ordering::Release);
    let orig_addr = ORIG_GET_TRIGGERED.load(Ordering::Acquire);
    if orig_addr != 0 {
        let orig: ImplGetTriggeredFn = std::mem::transmute(orig_addr);
        orig(this, out_id)
    } else {
        if !out_id.is_null() {
            *out_id = -1;
        }
        out_id
    }
}

fn evaluate_conditions_for_set(active_id: i32) -> Vec<(ButtonHandle, bool)> {
    let candidates: Vec<(ButtonHandle, Option<ButtonConditionFn>)> = {
        let Ok(state) = STATE.lock() else {
            return Vec::new();
        };
        state
            .buttons
            .iter()
            .filter(|btn| btn.spec.button_set_id == active_id)
            .map(|btn| (btn.handle, btn.spec.condition))
            .collect()
    };
    candidates
        .into_iter()
        .map(|(handle, cond)| (handle, cond.is_none_or(|f| f())))
        .collect()
}

unsafe fn sync_buttons_locked(
    syms: &ButtonSymbols,
    impl_ptr: *mut u8,
    state: &mut RuntimeState,
    play_in_anim: bool,
    cond_results: &[(ButtonHandle, bool)],
) {
    let active_id = state.active_set_id;
    state.dirty = false;
    if active_id < 0 || !is_sr_ready(syms, impl_ptr) {
        return;
    }

    let layout = query_layout_mode(syms, active_id);
    let mut active_slot_labels: [Option<usize>; SLOT_COUNT] = [None; SLOT_COUNT];

    for (idx, btn) in state.buttons.iter_mut().enumerate() {
        let matches_set = btn.spec.button_set_id == active_id;
        let cond_ok = matches_set
            && cond_results
                .iter()
                .find(|&&(h, _)| h == btn.handle)
                .map(|&(_, ok)| ok)
                .unwrap_or(false);

        if !cond_ok {
            if btn.shown_in_current_set {
                hide_button_visual(syms, impl_ptr, btn.spec.slot, true);
                clear_slider_led(syms, btn.last_key_range.0, btn.last_key_range.1);
                btn.shown_in_current_set = false;
                btn.triggered_latched = false;
            }
            continue;
        }

        let Some(key_range) = btn
            .spec
            .key_range
            .and_then(normalize_key_range)
            .or_else(|| layout.default_key_range(btn.spec.slot))
        else {
            continue;
        };

        let width = resolve_width(btn.spec.width, layout, btn.spec.slot);
        let profile = btn.spec.color.visual_profile(width);
        let newly_shown = !btn.shown_in_current_set;

        if btn.shown_in_current_set && btn.last_key_range != key_range {
            clear_slider_led(syms, btn.last_key_range.0, btn.last_key_range.1);
        }

        apply_button_visual(
            syms,
            impl_ptr,
            btn.spec.slot,
            &profile,
            btn.spec.enabled,
            newly_shown && play_in_anim,
        );
        apply_slider_led(
            syms,
            key_range.0,
            key_range.1,
            btn.spec.color,
            btn.spec.enabled,
        );

        btn.shown_in_current_set = true;
        btn.last_enabled = btn.spec.enabled;
        btn.last_color = btn.spec.color;
        btn.last_key_range = key_range;

        if btn.label_cstr.is_some() {
            active_slot_labels[btn.spec.slot as usize] = Some(idx);
        }
    }

    let mut labels: [Option<SlotLabel<'_>>; SLOT_COUNT] = [const { None }; SLOT_COUNT];
    for (slot, maybe_idx) in active_slot_labels.iter().enumerate() {
        if let Some(btn_idx) = maybe_idx {
            let btn = &state.buttons[*btn_idx];
            if let Some(cstr) = btn.label_cstr.as_ref() {
                let color_rgba = btn
                    .spec
                    .label_color
                    .unwrap_or_else(|| btn.spec.color.default_label_color());
                labels[slot] = Some(SlotLabel {
                    text: cstr,
                    color_rgba,
                });
            }
        }
    }

    if labels.iter().any(Option::is_some) {
        let new_layer = apply_label_overlay(syms, impl_ptr, active_id, layout, &labels);
        if state.owned_label_layer != ActiveLabelLayer::None && state.owned_label_layer != new_layer
        {
            hide_label_overlay(syms, impl_ptr, active_id, state.owned_label_layer);
        }
        state.owned_label_layer = new_layer;
    } else if state.owned_label_layer != ActiveLabelLayer::None {
        hide_label_overlay(syms, impl_ptr, active_id, state.owned_label_layer);
        state.owned_label_layer = ActiveLabelLayer::None;
    }
}
