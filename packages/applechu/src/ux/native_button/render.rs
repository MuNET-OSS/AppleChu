//! 原生 SurfRide 按钮视觉 / 文本叠加 / 手台 LED / 触摸轮询操作

use std::ffi::{c_char, CString};

use super::color::{slider_led_units, ButtonColor, ColorVisualProfile, LayoutMode};
use super::discover::ButtonSymbols;
use super::srd::{
    sr_rgba, ANIM_BOX_CHANGE_DEVICE, ANIM_BOX_HIDE, ANIM_CHAT_LAYER_IN, ANIM_CHAT_LAYER_LOOP,
    ANIM_CHAT_NORMAL_LOOP, ANIM_EFF_ACTION_EFFECT, ANIM_EFF_CHANGE_DEVICE, ANIM_LOOP_ACTIVE,
    ANIM_LOOP_CHANGE_DEVICE, ANIM_LOOP_HIDE, BUTTON_BAR_LABEL_Y, BUTTON_SET_CHAT,
    BUTTON_SET_MUSIC_RESULT_NET_BATTLE, CAST_CHAT_BUBBLE_FIRST, CAST_CHAT_BUBBLE_LAST,
    CAST_CHAT_TEXT, CAST_EFF_01, CAST_LOOP_VEC_MIDDLE_00, CAST_LOOP_VEC_MIDDLE_01,
    CAST_LOOP_VEC_SMALL, CHAT_REF_DEFAULT_X, CHAT_REF_DEFAULT_Y, CHAT_TEXT_DEFAULT_POS,
    LAYER_DEVICE_CHAT, LAYER_DEVICE_POS, LED_ANIM_RGBX_OFF, LED_ANIM_XXXA_BLINK_ONCE,
    LED_ANIM_XXXA_INVALID, LED_ANIM_XXXA_OFF, LED_ANIM_XXXA_ON, LED_TRACK_BLINK, LED_TRACK_COLOR,
    LED_TRACK_INVALID, LED_TRACK_ON, OVERLAY_CONTROL_ORIGIN_X, OVERLAY_CONTROL_ORIGIN_Y,
    REF_CHAT_BT, SLOT_COUNT,
};

type SrIsReadyFn = unsafe extern "thiscall" fn(*mut u8) -> u8;
type SrSetLayerVisibleFn = unsafe extern "thiscall" fn(*mut u8, u32, u8);
type SrSetCastVisibleFn = unsafe extern "thiscall" fn(*mut u8, u32, u32, u8);
type SrSetCastColorFn = unsafe extern "thiscall" fn(*mut u8, u32, u32, *const u32);
type SrSetCastCropFn = unsafe extern "thiscall" fn(*mut u8, u32, u32, u32, u32);
type SrSetCastPositionFn = unsafe extern "thiscall" fn(*mut u8, u32, u32, *const [f32; 3]);
type SrGetCastSizeFn = unsafe extern "thiscall" fn(*mut u8, u32, u32) -> *mut [f32; 2];
type SrSetCastTextFn = unsafe extern "thiscall" fn(*mut u8, u32, u32, *const c_char);
type SrSetAnimFrameFn = unsafe extern "thiscall" fn(*mut u8, u32, u32, u32);
type SrPlayAnimFn = unsafe extern "thiscall" fn(*mut u8, u32, u32, f32, f32);
type SrStopAnimFn = unsafe extern "thiscall" fn(*mut u8, u32, u32);
type SrStopAllAnimsFn = unsafe extern "thiscall" fn(*mut u8, u32);
type SrIsAnimPlayingFn = unsafe extern "thiscall" fn(*mut u8, u32, u32) -> u8;
type SrGetAnimFrameFn = unsafe extern "thiscall" fn(*mut u8, u32, u32) -> u32;
type SrSeekAnimFrameFn = unsafe extern "thiscall" fn(*mut u8, u32, u32, u32);
type SrPlayTrackFn = unsafe extern "thiscall" fn(*mut u8, u32, u32, u32);
type SrStopTrackFn = unsafe extern "thiscall" fn(*mut u8, u32, u32);
type SrAccessorCtorFn = unsafe extern "thiscall" fn(*mut u8);
type SrAccessorOpenFn = unsafe extern "thiscall" fn(*mut u8, *mut u8, u32, i32);
type SrAccessorFindCastFn = unsafe extern "thiscall" fn(*mut u8, u32) -> *mut u8;
type SrAccessorDtorFn = unsafe extern "thiscall" fn(*mut u8);
type AnimQueueIsBusyFn = unsafe extern "thiscall" fn(*mut u8) -> u8;
type GetButtonSetSlotCountFn = unsafe extern "thiscall" fn(*const i32) -> u32;
type SliderKeyCheckFn = unsafe extern "thiscall" fn(*mut u8, *const u8, *const u8, u32) -> u8;
type ObjIsReadyFn = unsafe extern "thiscall" fn(*mut u8) -> u8;

#[inline]
const fn remap_layer(layer_base: u32, id: u32) -> u32 {
    layer_base | (id & 0xFFFF)
}

#[inline]
unsafe fn sr_ptr(syms: &ButtonSymbols, impl_ptr: *mut u8) -> *mut u8 {
    impl_ptr.add(syms.sr_player_off)
}

pub unsafe fn is_sr_ready(syms: &ButtonSymbols, impl_ptr: *mut u8) -> bool {
    if impl_ptr.is_null() {
        return false;
    }
    let f: SrIsReadyFn = std::mem::transmute(syms.sr_is_ready);
    f(sr_ptr(syms, impl_ptr)) == 1
}

pub unsafe fn is_anim_queue_busy(syms: &ButtonSymbols, impl_ptr: *mut u8) -> bool {
    if impl_ptr.is_null() {
        return true;
    }
    let f: AnimQueueIsBusyFn = std::mem::transmute(syms.anim_queue_is_busy);
    f(impl_ptr.add(syms.anim_queue_off)) == 1
}

pub unsafe fn current_button_set_id(syms: &ButtonSymbols, impl_ptr: *mut u8) -> i32 {
    if impl_ptr.is_null() {
        return -1;
    }
    *(impl_ptr.add(syms.set_id_off) as *const i32)
}

pub unsafe fn query_layout_mode(syms: &ButtonSymbols, set_id: i32) -> LayoutMode {
    if set_id < 0 {
        return LayoutMode::Eight;
    }
    let f: GetButtonSetSlotCountFn = std::mem::transmute(syms.get_button_set_slot_count);
    let count = f(&set_id) as usize;
    LayoutMode::from_slot_count(count)
}

/// 对指定原生槽位应用黄/绿/红按钮本体与常亮/按压特效样式
pub unsafe fn apply_button_visual(
    syms: &ButtonSymbols,
    impl_ptr: *mut u8,
    slot: u8,
    profile: &ColorVisualProfile,
    enabled: bool,
    play_in_anim: bool,
) {
    let idx = slot as usize;
    if idx >= SLOT_COUNT || !is_sr_ready(syms, impl_ptr) {
        return;
    }

    let sr = sr_ptr(syms, impl_ptr);
    let box_ref = syms.box_ref_ids[idx];
    let eff_ref = syms.eff_ref_ids[idx];
    let loop_ref = syms.loop_ref_ids[idx];

    let set_layer_vis: SrSetLayerVisibleFn = std::mem::transmute(syms.sr_set_layer_visible);
    let set_cast_vis: SrSetCastVisibleFn = std::mem::transmute(syms.sr_set_cast_visible);
    let set_cast_color: SrSetCastColorFn = std::mem::transmute(syms.sr_set_cast_color);
    let set_cast_crop: SrSetCastCropFn = std::mem::transmute(syms.sr_set_cast_crop);
    let get_cast_size: SrGetCastSizeFn = std::mem::transmute(syms.sr_get_cast_size);
    let set_frame: SrSetAnimFrameFn = std::mem::transmute(syms.sr_set_anim_frame);
    let play_anim: SrPlayAnimFn = std::mem::transmute(syms.sr_play_anim);
    let play_loop: SrPlayAnimFn = std::mem::transmute(syms.sr_play_loop_anim);
    let stop_anim: SrStopAnimFn = std::mem::transmute(syms.sr_stop_anim);
    let seek_frame: SrSeekAnimFrameFn = std::mem::transmute(syms.sr_seek_anim_frame);

    set_layer_vis(sr, box_ref, 1);
    set_frame(
        sr,
        box_ref,
        remap_layer(syms.box_layer_base, ANIM_BOX_CHANGE_DEVICE),
        profile.box_frame,
    );
    set_frame(
        sr,
        eff_ref,
        remap_layer(syms.eff_layer_base, ANIM_EFF_CHANGE_DEVICE),
        profile.eff_frame,
    );
    set_frame(
        sr,
        loop_ref,
        remap_layer(syms.loop_layer_base, ANIM_LOOP_CHANGE_DEVICE),
        profile.loop_frame,
    );

    if let Some(width_px) = profile.override_bg_width {
        if profile.show_bg_cast != 0 {
            let bg_cast = remap_layer(syms.box_layer_base, profile.show_bg_cast);
            set_cast_vis(sr, box_ref, bg_cast, 1);
            let sz = get_cast_size(sr, box_ref, bg_cast);
            if !sz.is_null() {
                (*sz)[0] = width_px;
            }
        }
    }

    for cast_id in profile.hide_box_casts {
        if cast_id != 0 {
            set_cast_vis(sr, box_ref, remap_layer(syms.box_layer_base, cast_id), 0);
        }
    }

    let white = sr_rgba(255, 255, 255, 255);
    let eff_cast = remap_layer(syms.eff_layer_base, CAST_EFF_01);
    if let Some((crop_idx, tint_rgba)) = profile.eff_override {
        set_cast_crop(sr, eff_ref, eff_cast, crop_idx, 0);
        set_cast_color(sr, eff_ref, eff_cast, &tint_rgba);
    } else {
        set_cast_color(sr, eff_ref, eff_cast, &white);
    }

    // 切换颜色前重置全部循环特效 Cast 颜色 避免残留上一次染色覆盖
    for loop_cast in [
        CAST_LOOP_VEC_SMALL,
        CAST_LOOP_VEC_MIDDLE_00,
        CAST_LOOP_VEC_MIDDLE_01,
    ] {
        set_cast_color(
            sr,
            loop_ref,
            remap_layer(syms.loop_layer_base, loop_cast),
            &white,
        );
    }
    if let Some((loop_cast_id, loop_rgba)) = profile.loop_color_override {
        set_cast_color(
            sr,
            loop_ref,
            remap_layer(syms.loop_layer_base, loop_cast_id),
            &loop_rgba,
        );
    }

    set_frame(
        sr,
        box_ref,
        remap_layer(syms.box_layer_base, ANIM_BOX_HIDE),
        if enabled { 0 } else { 1 },
    );

    let loop_active = remap_layer(syms.loop_layer_base, ANIM_LOOP_ACTIVE);
    let loop_hide = remap_layer(syms.loop_layer_base, ANIM_LOOP_HIDE);
    if enabled {
        let sync_frame = find_active_loop_sync_frame(syms, sr, idx);
        stop_anim(sr, loop_ref, loop_hide);
        play_loop(sr, loop_ref, loop_active, 0.0, 1.0);
        if sync_frame > 0 {
            seek_frame(sr, loop_ref, loop_active, sync_frame);
        }
    } else {
        stop_anim(sr, loop_ref, loop_active);
        play_anim(sr, loop_ref, loop_hide, 0.0, 1.0);
    }

    if play_in_anim {
        stop_anim(sr, LAYER_DEVICE_POS, syms.out_anim_ids[idx]);
        play_anim(sr, LAYER_DEVICE_POS, syms.in_anim_ids[idx], 0.0, 1.0);
    }
}

pub unsafe fn hide_button_visual(
    syms: &ButtonSymbols,
    impl_ptr: *mut u8,
    slot: u8,
    play_out_anim: bool,
) {
    let idx = slot as usize;
    if idx >= SLOT_COUNT || !is_sr_ready(syms, impl_ptr) {
        return;
    }
    let sr = sr_ptr(syms, impl_ptr);
    let set_layer_vis: SrSetLayerVisibleFn = std::mem::transmute(syms.sr_set_layer_visible);
    let play_anim: SrPlayAnimFn = std::mem::transmute(syms.sr_play_anim);
    let stop_anim: SrStopAnimFn = std::mem::transmute(syms.sr_stop_anim);

    if play_out_anim {
        stop_anim(sr, LAYER_DEVICE_POS, syms.in_anim_ids[idx]);
        play_anim(sr, LAYER_DEVICE_POS, syms.out_anim_ids[idx], 0.0, 1.0);
    } else {
        set_layer_vis(sr, syms.box_ref_ids[idx], 0);
        stop_anim(
            sr,
            syms.loop_ref_ids[idx],
            remap_layer(syms.loop_layer_base, ANIM_LOOP_ACTIVE),
        );
    }
}

pub unsafe fn play_action_effect(syms: &ButtonSymbols, impl_ptr: *mut u8, slot: u8) {
    let idx = slot as usize;
    if idx >= SLOT_COUNT || !is_sr_ready(syms, impl_ptr) {
        return;
    }
    let sr = sr_ptr(syms, impl_ptr);
    let play_anim: SrPlayAnimFn = std::mem::transmute(syms.sr_play_anim);
    play_anim(
        sr,
        syms.eff_ref_ids[idx],
        remap_layer(syms.eff_layer_base, ANIM_EFF_ACTION_EFFECT),
        0.0,
        1.0,
    );
}

unsafe fn find_active_loop_sync_frame(
    syms: &ButtonSymbols,
    sr: *mut u8,
    exclude_slot: usize,
) -> u32 {
    let is_playing: SrIsAnimPlayingFn = std::mem::transmute(syms.sr_is_anim_playing);
    let get_frame: SrGetAnimFrameFn = std::mem::transmute(syms.sr_get_anim_frame);
    let loop_active = remap_layer(syms.loop_layer_base, ANIM_LOOP_ACTIVE);
    for (idx, &loop_ref) in syms.loop_ref_ids.iter().enumerate() {
        if idx == exclude_slot {
            continue;
        }
        if is_playing(sr, loop_ref, loop_active) == 1 {
            return get_frame(sr, loop_ref, loop_active);
        }
    }
    0
}

/// 原生 `SrTextCast` 槽位文本载荷
pub struct SlotLabel<'a> {
    pub text: &'a CString,
    pub color_rgba: u32,
}

/// 当前由自定义按钮占用的原生 SurfRide 文本图层
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveLabelLayer {
    None,
    Chat,
}

unsafe fn find_sr_cast(syms: &ButtonSymbols, sr: *mut u8, layer_id: u32, cast_id: u32) -> *mut u8 {
    let ctor: SrAccessorCtorFn = std::mem::transmute(syms.sr_accessor_ctor);
    let open: SrAccessorOpenFn = std::mem::transmute(syms.sr_accessor_open);
    let find_cast: SrAccessorFindCastFn = std::mem::transmute(syms.sr_accessor_find_cast);
    let dtor: SrAccessorDtorFn = std::mem::transmute(syms.sr_accessor_dtor);
    let mut accessor = [0u8; 0x30];
    ctor(accessor.as_mut_ptr());
    open(accessor.as_mut_ptr(), sr, layer_id, -1);
    let cast = find_cast(accessor.as_mut_ptr(), cast_id);
    dtor(accessor.as_mut_ptr());
    cast
}

unsafe fn set_cast_scale(
    syms: &ButtonSymbols,
    sr: *mut u8,
    layer_id: u32,
    cast_id: u32,
    scale: [f32; 3],
) {
    let cast = find_sr_cast(syms, sr, layer_id, cast_id);
    if !cast.is_null() {
        let ptr = cast.add(syms.cast_scale_off) as *mut [f32; 3];
        *ptr = scale;
    }
}

unsafe fn set_text_shadow(
    syms: &ButtonSymbols,
    sr: *mut u8,
    layer_id: u32,
    cast_id: u32,
    shadow_x: i32,
    shadow_y: i32,
    shadow_color: u32,
) {
    let Some(fp) = syms.text_font_param else {
        return;
    };
    let cast = find_sr_cast(syms, sr, layer_id, cast_id);
    if cast.is_null() {
        return;
    }
    let base = cast.add(fp.font_param_off);
    *(base.add(fp.shadow_x_off) as *mut i32) = shadow_x;
    *(base.add(fp.shadow_y_off) as *mut i32) = shadow_y;
    *(base.add(fp.shadow_color_off) as *mut u32) = shadow_color;
}

unsafe fn apply_cast_text(
    set_cast_text: SrSetCastTextFn,
    sr: *mut u8,
    ref_id: u32,
    cast_id: u32,
    text: &CString,
) {
    // SrPlayer::setCastText 内部使用 strncmp(new, cur, cur_len) 若新串以旧串为前缀会跳过更新
    if text.as_bytes() != b" " {
        set_cast_text(sr, ref_id, cast_id, c" ".as_ptr());
    }
    set_cast_text(sr, ref_id, cast_id, text.as_ptr());
}

pub unsafe fn apply_label_overlay(
    syms: &ButtonSymbols,
    impl_ptr: *mut u8,
    current_set_id: i32,
    layout: LayoutMode,
    labels: &[Option<SlotLabel<'_>>; SLOT_COUNT],
) -> ActiveLabelLayer {
    if !is_sr_ready(syms, impl_ptr) || labels.iter().all(Option::is_none) {
        return ActiveLabelLayer::None;
    }

    // L_Common_device_chat 提供 4 个启用渲染的 TXT_Chat (0x0201000B 节点标志 0x00080701) 可定位到任意 0..7 槽位
    if current_set_id == BUTTON_SET_CHAT || current_set_id == BUTTON_SET_MUSIC_RESULT_NET_BATTLE {
        return ActiveLabelLayer::None;
    }

    let sr = sr_ptr(syms, impl_ptr);
    let set_layer_vis: SrSetLayerVisibleFn = std::mem::transmute(syms.sr_set_layer_visible);
    let set_cast_vis: SrSetCastVisibleFn = std::mem::transmute(syms.sr_set_cast_visible);
    let set_cast_color: SrSetCastColorFn = std::mem::transmute(syms.sr_set_cast_color);
    let set_cast_pos: SrSetCastPositionFn = std::mem::transmute(syms.sr_set_cast_position);
    let set_cast_text: SrSetCastTextFn = std::mem::transmute(syms.sr_set_cast_text);
    let set_frame: SrSetAnimFrameFn = std::mem::transmute(syms.sr_set_anim_frame);
    let play_anim: SrPlayAnimFn = std::mem::transmute(syms.sr_play_anim);
    let stop_all: SrStopAllAnimsFn = std::mem::transmute(syms.sr_stop_all_anims);
    let transparent: u32 = 0;
    let zero_pos: [f32; 3] = [0.0, 0.0, 0.0];
    let bar_rel_y = BUTTON_BAR_LABEL_Y - OVERLAY_CONTROL_ORIGIN_Y;

    set_layer_vis(sr, LAYER_DEVICE_CHAT, 1);
    stop_all(sr, LAYER_DEVICE_CHAT);
    play_anim(sr, LAYER_DEVICE_CHAT, ANIM_CHAT_LAYER_IN, 0.0, 1.0);
    play_anim(sr, LAYER_DEVICE_CHAT, ANIM_CHAT_LAYER_LOOP, 0.0, 1.0);

    // 复用 SEGA 原生 4 向阴影描边方式 (同 CHU_UI_Common_00_v10 CREDIT 文本)
    let label_count = labels.iter().filter(|l| l.is_some()).count();
    let shadow_passes: &[(i32, i32)] = match label_count {
        1 => &[(-1, -1), (1, 1), (1, -1), (-1, 1)],
        2 => &[(-1, -1), (1, 1)],
        _ => &[(1, 2)],
    };
    let outline_shadow_color = sr_rgba(32, 32, 32, 235);
    // RFO_SEGAKAKUGOTHIC_DB_18pt 在 1.0x 下字高 16px 缩放 1.45x 对齐原生 24-26px 按钮文字
    let button_label_scale = [1.45_f32, 1.45_f32, 1.0_f32];

    let mut chat_idx = 0usize;
    for (slot, maybe_label) in labels.iter().enumerate() {
        let Some(label) = maybe_label else {
            continue;
        };
        for &(sx, sy) in shadow_passes {
            if chat_idx >= REF_CHAT_BT.len() {
                break;
            }
            let ref_id = REF_CHAT_BT[chat_idx];
            chat_idx += 1;

            if let Some(center_x) = layout.slot_center_x(slot as u8) {
                let ref_pos = [center_x - OVERLAY_CONTROL_ORIGIN_X, bar_rel_y, 0.0];
                set_cast_pos(sr, LAYER_DEVICE_CHAT, ref_id, &ref_pos);
            }
            set_cast_scale(syms, sr, LAYER_DEVICE_CHAT, ref_id, button_label_scale);
            set_layer_vis(sr, ref_id, 1);
            stop_all(sr, ref_id);
            // 静态定位第 0 帧使 Chat_base 处于满缩放满透明 同时避免动画每帧重开气泡 HideFlag
            set_frame(sr, ref_id, ANIM_CHAT_NORMAL_LOOP, 0);
            for bubble in CAST_CHAT_BUBBLE_FIRST..=CAST_CHAT_BUBBLE_LAST {
                set_cast_vis(sr, ref_id, bubble, 0);
                set_cast_color(sr, ref_id, bubble, &transparent);
            }
            set_cast_pos(sr, ref_id, CAST_CHAT_TEXT, &zero_pos);
            set_cast_vis(sr, ref_id, CAST_CHAT_TEXT, 1);
            set_text_shadow(
                syms,
                sr,
                ref_id,
                CAST_CHAT_TEXT,
                sx,
                sy,
                outline_shadow_color,
            );
            apply_cast_text(set_cast_text, sr, ref_id, CAST_CHAT_TEXT, label.text);
            set_cast_color(sr, ref_id, CAST_CHAT_TEXT, &label.color_rgba);
        }
    }

    for &unused_ref in &REF_CHAT_BT[chat_idx..] {
        set_layer_vis(sr, unused_ref, 0);
    }

    if chat_idx > 0 {
        ActiveLabelLayer::Chat
    } else {
        set_layer_vis(sr, LAYER_DEVICE_CHAT, 0);
        ActiveLabelLayer::None
    }
}

pub unsafe fn hide_label_overlay(
    syms: &ButtonSymbols,
    impl_ptr: *mut u8,
    current_set_id: i32,
    owned_layer: ActiveLabelLayer,
) {
    if !is_sr_ready(syms, impl_ptr) {
        return;
    }
    let sr = sr_ptr(syms, impl_ptr);
    let set_layer_vis: SrSetLayerVisibleFn = std::mem::transmute(syms.sr_set_layer_visible);
    let set_cast_color: SrSetCastColorFn = std::mem::transmute(syms.sr_set_cast_color);
    let set_cast_pos: SrSetCastPositionFn = std::mem::transmute(syms.sr_set_cast_position);
    let stop_all: SrStopAllAnimsFn = std::mem::transmute(syms.sr_stop_all_anims);
    let white = sr_rgba(255, 255, 255, 255);

    if owned_layer == ActiveLabelLayer::Chat
        && current_set_id != BUTTON_SET_CHAT
        && current_set_id != BUTTON_SET_MUSIC_RESULT_NET_BATTLE
    {
        for (idx, ref_id) in REF_CHAT_BT.iter().copied().enumerate() {
            let def_pos = [CHAT_REF_DEFAULT_X[idx], CHAT_REF_DEFAULT_Y, 0.0];
            set_cast_pos(sr, LAYER_DEVICE_CHAT, ref_id, &def_pos);
            set_cast_scale(syms, sr, LAYER_DEVICE_CHAT, ref_id, [0.7, 0.7, 1.0]);
            for bubble in CAST_CHAT_BUBBLE_FIRST..=CAST_CHAT_BUBBLE_LAST {
                set_cast_color(sr, ref_id, bubble, &white);
            }
            set_cast_pos(sr, ref_id, CAST_CHAT_TEXT, &CHAT_TEXT_DEFAULT_POS);
            set_text_shadow(
                syms,
                sr,
                ref_id,
                CAST_CHAT_TEXT,
                0,
                2,
                sr_rgba(255, 255, 255, 255),
            );
        }
        stop_all(sr, LAYER_DEVICE_CHAT);
        set_layer_vis(sr, LAYER_DEVICE_CHAT, 0);
    }
}

unsafe fn slider_led_sr(syms: &ButtonSymbols) -> Option<*mut u8> {
    let led_mgr = *(syms.led_mgr_ptr_va as *const *mut u8);
    if led_mgr.is_null() {
        return None;
    }
    let slider_led_obj = *(led_mgr.add(syms.slider_led_obj_off) as *const *mut u8);
    if slider_led_obj.is_null() {
        return None;
    }
    let vtable = *(slider_led_obj as *const *const usize);
    if vtable.is_null() {
        return None;
    }
    // vtable[2] = GameObjectBase::isReady()
    let is_ready: ObjIsReadyFn = std::mem::transmute(*vtable.add(2));
    if is_ready(slider_led_obj) != 1 {
        return None;
    }
    let impl_ptr = *(slider_led_obj.add(syms.slider_led_impl_off) as *const *mut u8);
    if impl_ptr.is_null() {
        return None;
    }
    Some(impl_ptr.add(syms.slider_led_sr_off))
}

pub unsafe fn apply_slider_led(
    syms: &ButtonSymbols,
    start_key: u8,
    end_key: u8,
    color: ButtonColor,
    enabled: bool,
) {
    let Some(led_sr) = slider_led_sr(syms) else {
        return;
    };
    let play_track: SrPlayTrackFn = std::mem::transmute(syms.sr_play_track);
    let stop_track: SrStopTrackFn = std::mem::transmute(syms.sr_stop_track);
    let color_anim = color.led_color_anim();

    for unit in slider_led_units(start_key, end_key) {
        let ref_id = syms.slider_led_ref_ids[unit];
        play_track(led_sr, ref_id, color_anim, LED_TRACK_COLOR);
        stop_track(led_sr, ref_id, LED_TRACK_ON);
        stop_track(led_sr, ref_id, LED_TRACK_INVALID);
        if enabled {
            play_track(led_sr, ref_id, LED_ANIM_XXXA_ON, LED_TRACK_ON);
        } else {
            play_track(led_sr, ref_id, LED_ANIM_XXXA_INVALID, LED_TRACK_INVALID);
        }
    }
}

pub unsafe fn blink_slider_led(syms: &ButtonSymbols, start_key: u8, end_key: u8) {
    let Some(led_sr) = slider_led_sr(syms) else {
        return;
    };
    let play_track: SrPlayTrackFn = std::mem::transmute(syms.sr_play_track);
    for unit in slider_led_units(start_key, end_key) {
        let ref_id = syms.slider_led_ref_ids[unit];
        play_track(led_sr, ref_id, LED_ANIM_XXXA_BLINK_ONCE, LED_TRACK_BLINK);
    }
}

pub unsafe fn clear_slider_led(syms: &ButtonSymbols, start_key: u8, end_key: u8) {
    let Some(led_sr) = slider_led_sr(syms) else {
        return;
    };
    let play_track: SrPlayTrackFn = std::mem::transmute(syms.sr_play_track);
    let stop_track: SrStopTrackFn = std::mem::transmute(syms.sr_stop_track);
    for unit in slider_led_units(start_key, end_key) {
        let ref_id = syms.slider_led_ref_ids[unit];
        stop_track(led_sr, ref_id, LED_TRACK_ON);
        stop_track(led_sr, ref_id, LED_TRACK_INVALID);
        play_track(led_sr, ref_id, LED_ANIM_RGBX_OFF, LED_TRACK_COLOR);
        play_track(led_sr, ref_id, LED_ANIM_XXXA_OFF, LED_TRACK_ON);
    }
}

unsafe fn slider_ctrl_ptr(syms: &ButtonSymbols) -> Option<*mut u8> {
    let input_mgr = *(syms.input_mgr_ptr_va as *const *mut u8);
    if input_mgr.is_null() {
        return None;
    }
    let ctrl = *(input_mgr.add(syms.slider_ctrl_off) as *const *mut u8);
    (!ctrl.is_null()).then_some(ctrl)
}

pub unsafe fn poll_slider_triggered(syms: &ButtonSymbols, start_key: u8, end_key: u8) -> bool {
    let Some(ctrl) = slider_ctrl_ptr(syms) else {
        return false;
    };
    let f: SliderKeyCheckFn = std::mem::transmute(syms.slider_is_triggered);
    f(ctrl, &start_key, &end_key, 0) == 1
}

pub unsafe fn poll_slider_held(syms: &ButtonSymbols, start_key: u8, end_key: u8) -> bool {
    let Some(ctrl) = slider_ctrl_ptr(syms) else {
        return false;
    };
    let f: SliderKeyCheckFn = std::mem::transmute(syms.slider_is_held);
    f(ctrl, &start_key, &end_key, 0) == 1
}
