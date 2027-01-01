//! 基于 RTTI 与特征码动态解析 `ButtonObject` `SrPlayer` `TouchSliderLedObject` `SliderInput`

use crate::gameplay::state_machine::{read_u32_le, GameImage};
use crate::util::api::Api;
use crate::util::memory::PatchMemory;
use crate::util::pattern;

use super::srd::{SLIDER_LED_UNIT_COUNT, SLOT_COUNT};

const BUTTON_OBJECT_RTTI: &[u8] = b".?AVButtonObject@projView@@\0";

// ButtonObject::Impl 与 SrPlayer 特征码锚点 (兼容 EBP 帧与 SUN/LMN 的 ESP 帧代码生成)
const SET_BUTTON_SET_ANCHORS: &[(&str, usize)] = &[
    (
        "68 00 0C 01 01 68 00 00 01 01 8B CF 89 ?? ?? E8 ?? ?? ?? ??",
        15,
    ),
    (
        "68 00 0C 01 01 68 00 00 01 01 8B CF 89 ?? 24 ?? E8 ?? ?? ?? ??",
        16,
    ),
];
const GET_TRIGGERED_ANCHORS: &[&str] = &[
    "8D ?? ?? ?? 00 00 E8 ?? ?? ?? ?? 3C 01 0F 84 ?? ?? ?? ?? A1 ?? ?? ?? ?? 8D ?? ?? ?? 00 00 57 33 FF C7 44 24 ?? 1E 00 00 00",
    "8D 8E ?? ?? 00 00 E8 ?? ?? ?? ?? 3C 01 0F 84 ?? ?? ?? ?? A1 ?? ?? ?? ?? 57 8B 80 ?? 00 00 00",
];
const HIDE_ANCHOR: &str =
    "68 00 00 01 01 8B CD E8 ?? ?? ?? ?? 83 EC 08 8B CD C7 44 24 04 00 00 80 3F C7 04 24 00 00 00 00 53 68 00 00 01 01 E8";
const SHOW_MATE_GARDEN_ANCHOR: &str = "68 00 0C 01 03 FF 34 B5 ?? ?? ?? ?? 8B CF E8";
const PLAY_ANIM_IN_SET_PATTERNS: &[(&str, usize)] = &[
    (
        "C7 44 24 04 00 00 80 3F C7 04 24 00 00 00 00 57 68 00 00 01 01 E8",
        21,
    ),
    (
        "C7 44 24 04 00 00 80 3F C7 04 24 00 00 00 00 57 68 00 00 01 01 8B CB E8",
        23,
    ),
];
const SET_LED_AND_ENABLED_PATTERNS: &[(&str, usize, usize)] = &[
    (
        "80 3B 01 75 ?? ?? ?? ?? ?? ?? ?? ?? E8 ?? ?? ?? ?? ?? ?? ?? ?? ?? ?? 6A 01 50 E8",
        12,
        26,
    ),
    (
        "80 3B 01 75 ?? 8B 4C 24 ?? 8D 44 24 ?? 50 E8 ?? ?? ?? ?? 8B 4C 24 ?? 6A 01 8D 44 24 ?? 50 E8",
        14,
        30,
    ),
];
const SR_SET_CAST_VISIBLE_ANCHORS: &[&str] = &[
    "E8 ?? ?? ?? ?? 85 C0 74 09 8A 4D 10 88 88 88 00 00 00",
    "E8 ?? ?? ?? ?? 85 C0 74 0A 8A 4C 24 ?? 88 88 88 00 00 00",
];
const SR_SET_CAST_COLOR_ANCHORS: &[&str] = &[
    "E8 ?? ?? ?? ?? 85 C0 74 0B 8B 4D 10 8B 09 89 88 80 00 00 00",
    "E8 ?? ?? ?? ?? 85 C0 74 0C 8B 4C 24 ?? 8B 09 89 88 80 00 00 00",
];
const SR_SET_CAST_CROP_ANCHORS: &[&str] = &[
    "E8 ?? ?? ?? ?? 85 C0 74 0D FF 75 14 8B 10 8B C8 FF 75 10 FF 52 3C",
    "E8 ?? ?? ?? ?? 85 C0 74 0F FF 74 24 ?? 8B 10 FF 74 24 ?? 8B C8 FF 52 3C",
];
const SR_SET_CAST_POS_ANCHORS: &[&str] = &[
    "E8 ?? ?? ?? ?? 85 C0 74 1A 8B 55 10 8D 48 5C 3B D1 74 10 8B 02 89 01 8B 42 04 89 41 04 8B 42 08 89 41 08",
    "E8 ?? ?? ?? ?? 85 C0 74 1B 8B 54 24 ?? 8D 48 5C 3B D1 74 10 8B 02 89 01 8B 42 04 89 41 04 8B 42 08 89 41 08",
];
const SR_GET_CAST_SIZE_ANCHORS: &[&str] = &[
    "E8 ?? ?? ?? ?? 85 C0 74 0B 8B C8 E8 ?? ?? ?? ?? 8B F0 EB 19 C7 05 ?? ?? ?? ?? 00 00 00 00",
    "E8 ?? ?? ?? ?? 85 C0 74 0B 8B C8 E8 ?? ?? ?? ?? 8B F0 EB 2A A1 ?? ?? ?? ?? A8 01 75 08 83 C8 01",
];
const SR_SET_CAST_TEXT_ANCHORS: &[&str] =
    &["FF 92 9C 00 00 00 83 78 14 10 8B 48 10 72 02 8B 00 51 50 53"];
// SrTextCast::init: lea ebp, [ecx+font_param_off]
const TEXT_FONT_PARAM_ANCHORS: &[&str] = &[
    "8D A9 ?? ?? 00 00 33 FF 8B 40 04 8D 4C 24 ?? 03 C7 50 E8",
    "8D A9 ?? ?? 00 00 33 FF 8B 40 04 03 C7 50 8D 4C 24 ?? E8",
];
// applyFontParam: 相对 cast+0x1F4 的 italic/bold/outline 判定 (FontParamData 位于 +0x100)
const APPLY_FONT_PARAM_ANCHOR: &str =
    "8B 8F ?? ?? 00 00 85 C9 74 09 83 C8 04 89 4C 24 ?? EB 03 83 E0 FB 8B 8F ?? ?? 00 00 85 C9 74 09 83 C8 02";

/// `SrTextCast` 内动态提取的 `FontParamData` 阴影字段偏移
/// `RFO` 位图字体忽略 `pointX`/`bold`/`outline` 仅通过 `shadowX`/`shadowY`/`shadowColor` 绘制阴影
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextFontParamOffsets {
    pub font_param_off: usize,
    pub shadow_x_off: usize,
    pub shadow_y_off: usize,
    pub shadow_color_off: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct ButtonSymbols {
    // ButtonObject::Impl 挂钩目标
    pub impl_update: usize,
    pub impl_reset: usize,
    pub impl_set_button_set: usize,
    pub impl_hide: usize,
    pub impl_hide_has_arg: bool,
    pub impl_get_triggered_button: usize,

    // ButtonObject::Impl 字段偏移
    pub sr_player_off: usize,
    pub anim_queue_off: usize,
    pub set_id_off: usize,

    // SurfRide 8 槽位静态 RefCast / 动画 ID 表与动态图层基址 (有 MateGarden 时 box/eff/loop 为 0x0104..0x0106 否则为 0x0103..0x0105)
    pub box_layer_base: u32,
    pub eff_layer_base: u32,
    pub loop_layer_base: u32,
    pub box_ref_ids: [u32; SLOT_COUNT],
    pub eff_ref_ids: [u32; SLOT_COUNT],
    pub loop_ref_ids: [u32; SLOT_COUNT],
    pub in_anim_ids: [u32; SLOT_COUNT],
    pub out_anim_ids: [u32; SLOT_COUNT],
    pub mate_garden_ref_ids: Option<[u32; SLOT_COUNT]>,

    // MenuButtonSet / AnimQueue 辅助函数
    pub get_button_set_slot_count: usize,
    pub anim_queue_is_busy: usize,

    // SrPlayer 方法
    pub sr_is_ready: usize,
    pub sr_set_layer_visible: usize,
    pub sr_set_cast_visible: usize,
    pub sr_set_cast_color: usize,
    pub sr_set_cast_crop: usize,
    pub sr_set_cast_position: usize,
    pub sr_get_cast_size: usize,
    pub sr_set_cast_text: usize,
    pub sr_set_anim_frame: usize,
    pub sr_play_anim: usize,
    pub sr_play_loop_anim: usize,
    pub sr_stop_anim: usize,
    pub sr_reset_anim: usize,
    pub sr_stop_all_anims: usize,
    pub sr_is_anim_playing: usize,
    pub sr_get_anim_frame: usize,
    pub sr_seek_anim_frame: usize,
    pub sr_play_track: usize,
    pub sr_stop_track: usize,

    // SrLayerAccessor 与 SrCast / SrTextCast 样式偏移
    pub sr_accessor_ctor: usize,
    pub sr_accessor_open: usize,
    pub sr_accessor_find_cast: usize,
    pub sr_accessor_dtor: usize,
    pub cast_scale_off: usize,
    pub text_font_param: Option<TextFontParamOffsets>,

    // 手台输入管理器与轮询函数
    pub input_mgr_ptr_va: usize,
    pub slider_ctrl_off: usize,
    pub slider_is_triggered: usize,
    pub slider_is_held: usize,

    // 通过 LedManager 单例访问 TouchSliderLedObject
    pub led_mgr_ptr_va: usize,
    pub slider_led_obj_off: usize,
    pub slider_led_impl_off: usize,
    pub slider_led_sr_off: usize,
    pub slider_led_ref_ids: [u32; SLIDER_LED_UNIT_COUNT],
}

pub fn discover(api: &Api) -> Result<ButtonSymbols, String> {
    let image = GameImage::read(api)?;
    discover_in_memory(api, &image)
}

pub(crate) fn discover_in_memory<M: PatchMemory>(
    mem: &M,
    image: &GameImage,
) -> Result<ButtonSymbols, String> {
    let vtable_va = image
        .find_rtti_vtable_exact(BUTTON_OBJECT_RTTI)
        .ok_or_else(|| "ButtonObject RTTI vtable not found".to_owned())?;

    // vtable[4] = ButtonObject::update -> 尾跳转 Impl::update
    let update_wrapper = resolve_vtable_fn(image, vtable_va, 4)?;
    let impl_update = find_tail_jmp(image, update_wrapper, 0x30)
        .ok_or_else(|| "ButtonObject::Impl::update tail jmp not found".to_owned())?;

    // vtable[7] = ButtonObject::reset -> 尾跳转 Impl::reset
    let reset_wrapper = resolve_vtable_fn(image, vtable_va, 7)?;
    let impl_reset = find_tail_jmp(image, reset_wrapper, 0x30)
        .ok_or_else(|| "ButtonObject::Impl::reset tail jmp not found".to_owned())?;

    let (sr_player_off, sr_is_ready) = extract_update_fields(image, impl_update)?;

    // Impl::setButtonSet
    let (set_anchor, reset_call_off) = SET_BUTTON_SET_ANCHORS
        .iter()
        .find_map(|&(pat, call_off)| {
            let addr = pattern::scan(mem, pat);
            (addr != 0).then_some((addr, call_off))
        })
        .ok_or_else(|| "Impl::setButtonSet pattern not found".to_owned())?;
    let impl_set_button_set = find_func_start_frame(image, set_anchor, 0x160)
        .ok_or_else(|| "Impl::setButtonSet prologue not found".to_owned())?;

    let set_body = slice_exact(image, impl_set_button_set, 0x860)?;
    let set_id_off = extract_set_id_off(set_body)
        .ok_or_else(|| "Impl::setButtonSet set_id_off not found".to_owned())?;
    let led_mgr_ptr_va = extract_led_mgr_ptr(set_body)
        .ok_or_else(|| "Impl::setButtonSet LedManager pointer not found".to_owned())?;
    let anim_queue_off = extract_anim_queue_off(image, impl_update)
        .ok_or_else(|| "Impl::update anim_queue_off not found".to_owned())?;
    let get_button_set_slot_count =
        extract_slot_count_call(image, impl_set_button_set, set_body)
            .ok_or_else(|| "MenuButtonSet::getSlotCount call not found".to_owned())?;

    let box_ref_ids = extract_table_after_imm32(image, set_body, 0x0101_0004, "box_ref_table")?;
    let eff_ref_ids = extract_table_after_imm32(image, set_body, 0x0101_0015, "eff_ref_table")?;
    let loop_ref_ids = extract_table_after_imm32(image, set_body, 0x0101_0026, "loop_ref_table")?;
    let in_anim_ids = extract_table_after_imm32(image, set_body, 0x0101_1400, "in_anim_table")?;
    let out_anim_ids = extract_table_after_imm32(image, set_body, 0x0101_1800, "out_anim_table")?;

    let sr_reset_anim = extract_call_after_anchor(image, set_anchor, reset_call_off)
        .ok_or_else(|| "SrPlayer::resetAnim call not found".to_owned())?;
    let sr_play_anim = extract_play_anim_call(mem, image, impl_set_button_set)
        .ok_or_else(|| "SrPlayer::playAnim call not found".to_owned())?;
    let sr_set_anim_frame = extract_set_anim_frame_call(image, impl_set_button_set, set_body)
        .ok_or_else(|| "SrPlayer::setAnimFrame call not found".to_owned())?;

    // 从 Impl::setButtonSet 提取 Impl::setButtonEnabled 与 LedManager::setButtonLed
    let (led_mgr_set_button, impl_set_button_enabled) =
        extract_set_button_set_led_and_enabled(mem, image, impl_set_button_set)?;

    // TouchSliderLedObject 布局与 SrPlayer 轨道方法
    let (
        slider_led_obj_off,
        slider_led_impl_off,
        slider_led_sr_off,
        slider_led_ref_ids,
        sr_play_track,
        sr_stop_track,
    ) = extract_slider_led_symbols(image, led_mgr_set_button)?;

    // 从 Impl::setButtonEnabled 提取动态图层基址与循环/查询/停止方法
    let (
        box_layer_base,
        eff_layer_base,
        loop_layer_base,
        sr_is_anim_playing,
        sr_get_anim_frame,
        sr_stop_anim,
        sr_play_loop_anim,
        sr_seek_anim_frame,
    ) = extract_enabled_sr_methods(image, impl_set_button_enabled)?;

    // 从 Impl::getTriggeredButton 提取 AnimQueue::isBusy 与 SliderInput
    let trig_anchor = scan_any_required(mem, GET_TRIGGERED_ANCHORS, "Impl::getTriggeredButton")?;
    let impl_get_triggered_button = find_func_start_sub_esp(image, trig_anchor, 0xA0)
        .ok_or_else(|| "Impl::getTriggeredButton prologue not found".to_owned())?;
    let anim_queue_is_busy = extract_call_after_anchor(image, trig_anchor, 6)
        .ok_or_else(|| "AnimQueue::isBusy call not found".to_owned())?;
    let (input_mgr_ptr_va, slider_ctrl_off, slider_is_triggered, slider_is_held) =
        extract_slider_input_symbols(image, trig_anchor)?;

    // Impl::hide (SUN/LMN 为无参 ret 0 / VERSE+ 为单 bool 参数 ret 4)
    let hide_anchor = scan_required(mem, HIDE_ANCHOR, "Impl::hide")?;
    let (impl_hide, impl_hide_has_arg) = find_func_start_hide(image, hide_anchor, 0xC0)
        .ok_or_else(|| "Impl::hide prologue not found".to_owned())?;

    // MateGarden 8 槽 RefCast 表与 SrPlayer::stopAllAnims / setLayerVisible
    let (mate_garden_ref_ids, sr_stop_all_anims, sr_set_layer_visible) =
        extract_mate_garden_and_layer_vis(mem, image, impl_set_button_set)?;

    // SrPlayer Cast 控制 API
    let sr_set_cast_visible = scan_seh_func(
        mem,
        image,
        SR_SET_CAST_VISIBLE_ANCHORS,
        "SrPlayer::setCastVisible",
    )?;
    let sr_set_cast_color = scan_seh_func(
        mem,
        image,
        SR_SET_CAST_COLOR_ANCHORS,
        "SrPlayer::setCastColor",
    )?;
    let sr_set_cast_crop = scan_seh_func(
        mem,
        image,
        SR_SET_CAST_CROP_ANCHORS,
        "SrPlayer::setCastCrop",
    )?;
    let sr_set_cast_position = scan_seh_func(
        mem,
        image,
        SR_SET_CAST_POS_ANCHORS,
        "SrPlayer::setCastPosition",
    )?;
    let sr_get_cast_size = scan_seh_func(
        mem,
        image,
        SR_GET_CAST_SIZE_ANCHORS,
        "SrPlayer::getCastSize",
    )?;
    let sr_set_cast_text = scan_seh_func(
        mem,
        image,
        SR_SET_CAST_TEXT_ANCHORS,
        "SrPlayer::setCastText",
    )?;

    let (sr_accessor_ctor, sr_accessor_open, sr_accessor_find_cast, sr_accessor_dtor) =
        extract_sr_accessor_helpers(image, sr_set_cast_visible)?;
    let cast_scale_off = extract_cast_scale_off(image, sr_set_cast_position, sr_set_cast_color)?;
    let text_font_param = extract_text_font_param_offsets(mem, image);

    Ok(ButtonSymbols {
        impl_update,
        impl_reset,
        impl_set_button_set,
        impl_hide,
        impl_hide_has_arg,
        impl_get_triggered_button,
        sr_player_off,
        anim_queue_off,
        set_id_off,
        box_layer_base,
        eff_layer_base,
        loop_layer_base,
        box_ref_ids,
        eff_ref_ids,
        loop_ref_ids,
        in_anim_ids,
        out_anim_ids,
        mate_garden_ref_ids,
        get_button_set_slot_count,
        anim_queue_is_busy,
        sr_is_ready,
        sr_set_layer_visible,
        sr_set_cast_visible,
        sr_set_cast_color,
        sr_set_cast_crop,
        sr_set_cast_position,
        sr_get_cast_size,
        sr_set_cast_text,
        sr_set_anim_frame,
        sr_play_anim,
        sr_play_loop_anim,
        sr_stop_anim,
        sr_reset_anim,
        sr_stop_all_anims,
        sr_is_anim_playing,
        sr_get_anim_frame,
        sr_seek_anim_frame,
        sr_play_track,
        sr_stop_track,
        sr_accessor_ctor,
        sr_accessor_open,
        sr_accessor_find_cast,
        sr_accessor_dtor,
        cast_scale_off,
        text_font_param,
        input_mgr_ptr_va,
        slider_ctrl_off,
        slider_is_triggered,
        slider_is_held,
        led_mgr_ptr_va,
        slider_led_obj_off,
        slider_led_impl_off,
        slider_led_sr_off,
        slider_led_ref_ids,
    })
}

fn scan_required<M: PatchMemory>(mem: &M, pat: &str, label: &str) -> Result<usize, String> {
    let addr = pattern::scan(mem, pat);
    if addr == 0 {
        return Err(format!("{label} pattern not found"));
    }
    Ok(addr)
}

fn scan_any_required<M: PatchMemory>(mem: &M, pats: &[&str], label: &str) -> Result<usize, String> {
    for &pat in pats {
        let addr = pattern::scan(mem, pat);
        if addr != 0 {
            return Ok(addr);
        }
    }
    Err(format!("{label} pattern not found"))
}

fn scan_seh_func<M: PatchMemory>(
    mem: &M,
    image: &GameImage,
    pats: &[&str],
    label: &str,
) -> Result<usize, String> {
    let anchor = scan_any_required(mem, pats, label)?;
    find_func_start_seh(image, anchor, 0x90).ok_or_else(|| format!("{label} prologue not found"))
}

fn resolve_vtable_fn(image: &GameImage, vtable_va: usize, slot: usize) -> Result<usize, String> {
    let off = (vtable_va + slot * 4)
        .checked_sub(image.game_base())
        .ok_or_else(|| "vtable VA out of image".to_owned())?;
    let entry = read_u32_le(image.image(), off)
        .ok_or_else(|| format!("vtable[{slot}] unreadable"))? as usize;
    if !image.contains_text(entry) {
        return Err(format!("vtable[{slot}] outside .text"));
    }
    Ok(image.resolve_thunk(entry))
}

fn find_tail_jmp(image: &GameImage, fn_va: usize, max_len: usize) -> Option<usize> {
    let body = image.func_slice(fn_va, max_len)?;
    for i in (0..body.len().saturating_sub(4)).rev() {
        if body[i] == 0xE9 {
            if let Some(dst) = image.resolve_rel32_call_in(fn_va, body, i + 1) {
                return Some(dst);
            }
        }
    }
    None
}

fn slice_exact(image: &GameImage, va: usize, max_len: usize) -> Result<&[u8], String> {
    let off = va
        .checked_sub(image.text_base())
        .ok_or_else(|| "VA below text_base".to_owned())?;
    let text = image.text();
    let end = off.saturating_add(max_len).min(text.len());
    if off >= end {
        return Err("empty text slice".to_owned());
    }
    Ok(&text[off..end])
}

fn find_func_start_seh(image: &GameImage, anchor: usize, back: usize) -> Option<usize> {
    let start = anchor.saturating_sub(back).max(image.text_base());
    let off_start = start - image.text_base();
    let off_end = anchor.checked_sub(image.text_base())?;
    let text = image.text();
    for i in (off_start..=off_end.saturating_sub(13)).rev() {
        // 兼容 `55 8B EC 6A FF 68 <seh> 64 A1 00 00 00 00` 与 FPO `6A FF 68 <seh> 64 A1 00 00 00 00`
        if text[i] == 0x6A
            && text[i + 1] == 0xFF
            && text[i + 2] == 0x68
            && text[i + 7] == 0x64
            && text[i + 8] == 0xA1
            && text[i + 9] == 0x00
            && text[i + 10] == 0x00
            && text[i + 11] == 0x00
            && text[i + 12] == 0x00
        {
            if i >= 3 && text[i - 3] == 0x55 && text[i - 2] == 0x8B && text[i - 1] == 0xEC {
                return Some(image.text_base() + i - 3);
            }
            return Some(image.text_base() + i);
        }
    }
    None
}

fn find_func_start_frame(image: &GameImage, anchor: usize, back: usize) -> Option<usize> {
    let start = anchor.saturating_sub(back).max(image.text_base());
    let off_start = start - image.text_base();
    let off_end = anchor.checked_sub(image.text_base())?;
    let text = image.text();
    for i in (off_start..=off_end.saturating_sub(4)).rev() {
        if text[i] == 0x55
            && ((text[i + 1] == 0x8D && text[i + 2] == 0xAC && text[i + 3] == 0x24)
                || (text[i + 1] == 0x8B && text[i + 2] == 0xEC))
        {
            return Some(image.text_base() + i);
        }
    }
    None
}

fn find_func_start_sub_esp(image: &GameImage, anchor: usize, back: usize) -> Option<usize> {
    let start = anchor.saturating_sub(back).max(image.text_base());
    let off_start = start - image.text_base();
    let off_end = anchor.checked_sub(image.text_base())?;
    let text = image.text();
    for i in (off_start..=off_end.saturating_sub(5)).rev() {
        // 83 EC <imm8> 53 55 (前驱为 CC 对齐或上一函数 C2 04 00 / C3 返回)
        if text[i] == 0x83 && text[i + 1] == 0xEC && text[i + 3] == 0x53 && text[i + 4] == 0x55 {
            let preceded_by_boundary = (i >= 1 && (text[i - 1] == 0xCC || text[i - 1] == 0xC3))
                || (i >= 3 && text[i - 3] == 0xC2 && text[i - 1] == 0x00);
            if preceded_by_boundary {
                return Some(image.text_base() + i);
            }
        }
    }
    None
}

fn find_func_start_hide(image: &GameImage, anchor: usize, back: usize) -> Option<(usize, bool)> {
    let start = anchor.saturating_sub(back).max(image.text_base());
    let off_start = start - image.text_base();
    let off_end = anchor.checked_sub(image.text_base())?;
    let text = image.text();
    for i in (off_start..=off_end.saturating_sub(6)).rev() {
        if i == 0 || text[i - 1] != 0xCC {
            continue;
        }
        // 单 bool 参数版 (ret 4): 51 80 7C 24 08 00
        if text[i] == 0x51 && text[i + 1] == 0x80 && text[i + 2] == 0x7C {
            return Some((image.text_base() + i, true));
        }
        // 无参版 (ret 0): 83 EC 08 55 8B E9
        if text[i] == 0x83
            && text[i + 1] == 0xEC
            && text[i + 2] == 0x08
            && text[i + 3] == 0x55
            && text[i + 4] == 0x8B
            && text[i + 5] == 0xE9
        {
            return Some((image.text_base() + i, false));
        }
    }
    None
}

fn extract_call_after_anchor(image: &GameImage, anchor: usize, call_off: usize) -> Option<usize> {
    let slice = slice_exact(image, anchor, call_off + 8).ok()?;
    if slice.get(call_off) != Some(&0xE8) {
        return None;
    }
    image.resolve_rel32_call_in(anchor, slice, call_off + 1)
}

fn extract_update_fields(image: &GameImage, impl_update: usize) -> Result<(usize, usize), String> {
    // 56 8B F1 8D 4E <sr_off> E8 <sr_is_ready>
    let body = image
        .func_slice(impl_update, 0x40)
        .ok_or_else(|| "Impl::update unreadable".to_owned())?;
    for i in 0..body.len().saturating_sub(8) {
        if body[i] == 0x8D && body[i + 1] == 0x4E && body[i + 3] == 0xE8 {
            let sr_off = body[i + 2] as usize;
            if let Some(is_ready) = image.resolve_rel32_call_in(impl_update, body, i + 4) {
                return Ok((sr_off, is_ready));
            }
        }
    }
    Err("SrPlayer offset / isReady call not found in Impl::update".to_owned())
}

fn extract_anim_queue_off(image: &GameImage, impl_update: usize) -> Option<usize> {
    // sr_is_ready 判定之后: 8D 8E <disp32> E8 <anim_queue::update>
    let body = image.func_slice(impl_update, 0x40)?;
    for i in 0..body.len().saturating_sub(11) {
        if body[i] == 0x8D && body[i + 1] == 0x8E && body[i + 6] == 0xE8 {
            let disp = read_u32_le(body, i + 2)? as usize;
            if (0x100..0x300).contains(&disp) {
                return Some(disp);
            }
        }
    }
    None
}

fn extract_set_id_off(set_body: &[u8]) -> Option<usize> {
    // EBP 帧: 3B BE <disp32> (cmp edi, [esi+off]) / ESP 帧: 3B B7 <disp32> (cmp esi, [edi+off])
    for i in 0..set_body.len().saturating_sub(6) {
        if set_body[i] == 0x3B && (set_body[i + 1] == 0xBE || set_body[i + 1] == 0xB7) {
            let disp = read_u32_le(set_body, i + 2)? as usize;
            if (0x100..0x300).contains(&disp) {
                return Some(disp);
            }
        }
    }
    None
}

fn extract_led_mgr_ptr(set_body: &[u8]) -> Option<usize> {
    // EBP 帧: A1 <va> 89 45 ?? 83 39 02 / ESP 帧: A1 <va> 83 39 02 89 44 24 ??
    for i in 0..set_body.len().saturating_sub(11) {
        if set_body[i] != 0xA1 {
            continue;
        }
        let ebp_match = set_body[i + 5] == 0x89
            && set_body[i + 8] == 0x83
            && set_body[i + 9] == 0x39
            && set_body[i + 10] == 0x02;
        let esp_match = set_body[i + 5] == 0x83
            && set_body[i + 6] == 0x39
            && set_body[i + 7] == 0x02
            && set_body[i + 8] == 0x89;
        if ebp_match || esp_match {
            return Some(read_u32_le(set_body, i + 1)? as usize);
        }
    }
    None
}

fn extract_slot_count_call(image: &GameImage, fn_va: usize, set_body: &[u8]) -> Option<usize> {
    // E8 <rel32> 83 F8 07 (call getSlotCount; cmp eax, 7)
    for i in 0..set_body.len().saturating_sub(8) {
        if set_body[i] == 0xE8
            && set_body[i + 5] == 0x83
            && set_body[i + 6] == 0xF8
            && set_body[i + 7] == 0x07
        {
            return image.resolve_rel32_call_in(fn_va, set_body, i + 1);
        }
    }
    None
}

fn extract_table_after_imm32(
    image: &GameImage,
    body: &[u8],
    fallback_imm: u32,
    label: &str,
) -> Result<[u32; SLOT_COUNT], String> {
    let needle = fallback_imm.to_le_bytes();
    for i in 0..body.len().saturating_sub(36) {
        if body[i..i + 4] == needle {
            // 向后查找 `8B <modrm> <sib> <disp32>` 读取 `[reg*4 + table_va]`
            let limit = (i + 36).min(body.len());
            for j in (i + 4)..limit.saturating_sub(7) {
                if body[j] == 0x8B && (body[j + 1] & 0xC7) == 0x04 && (body[j + 2] & 0xC7) == 0x85 {
                    let table_va = read_u32_le(body, j + 3)
                        .ok_or_else(|| format!("{label} disp32 unreadable"))?
                        as usize;
                    if let Some(arr) = read_u32_array::<SLOT_COUNT>(image, table_va) {
                        if arr[0] == fallback_imm {
                            return Ok(arr);
                        }
                    }
                }
            }
        }
    }
    Err(format!("{label} not found"))
}

fn extract_play_anim_call<M: PatchMemory>(
    mem: &M,
    image: &GameImage,
    fn_va: usize,
) -> Option<usize> {
    for &(pat, call_off) in PLAY_ANIM_IN_SET_PATTERNS {
        let hit = pattern::scan_range(mem, fn_va, 0x860, pat);
        if hit != 0 {
            return extract_call_after_anchor(image, hit, call_off);
        }
    }
    None
}

fn extract_set_anim_frame_call(image: &GameImage, fn_va: usize, set_body: &[u8]) -> Option<usize> {
    // 68 00 08 01 01 68 00 00 01 01 85 FF 75 0A 8B 4D ?? E8 <setAnimFrame>
    for i in 0..set_body.len().saturating_sub(24) {
        if set_body[i] == 0x68
            && read_u32_le(set_body, i + 1) == Some(0x0101_0800)
            && set_body[i + 5] == 0x68
            && read_u32_le(set_body, i + 6) == Some(0x0101_0000)
        {
            let limit = (i + 24).min(set_body.len());
            for j in (i + 10)..limit.saturating_sub(5) {
                if set_body[j] == 0xE8 {
                    return image.resolve_rel32_call_in(fn_va, set_body, j + 1);
                }
            }
        }
    }
    None
}

fn extract_set_button_set_led_and_enabled<M: PatchMemory>(
    mem: &M,
    image: &GameImage,
    fn_va: usize,
) -> Result<(usize, usize), String> {
    for &(pat, led_off, enabled_off) in SET_LED_AND_ENABLED_PATTERNS {
        let hit = pattern::scan_range(mem, fn_va, 0x860, pat);
        if hit != 0 {
            let led_fn = extract_call_after_anchor(image, hit, led_off)
                .ok_or_else(|| "LedManager::setButtonLed call invalid".to_owned())?;
            let enabled_fn = extract_call_after_anchor(image, hit, enabled_off)
                .ok_or_else(|| "Impl::setButtonEnabled call invalid".to_owned())?;
            return Ok((led_fn, enabled_fn));
        }
    }
    Err("LedManager::setButtonLed / Impl::setButtonEnabled calls not found".to_owned())
}

#[allow(clippy::type_complexity)]
fn extract_slider_led_symbols(
    image: &GameImage,
    led_mgr_set_button: usize,
) -> Result<
    (
        usize,
        usize,
        usize,
        [u32; SLIDER_LED_UNIT_COUNT],
        usize,
        usize,
    ),
    String,
> {
    // LedManager::setButtonLed: ... 8B 4E <obj_off> E8 <TouchSliderLedObject::setButtonLed>
    let mgr_body = image
        .func_slice(led_mgr_set_button, 0x50)
        .ok_or_else(|| "LedManager::setButtonLed unreadable".to_owned())?;
    let mut obj_off = None;
    let mut slider_set_fn = None;
    for i in (0..mgr_body.len().saturating_sub(8)).rev() {
        if mgr_body[i] == 0x8B && mgr_body[i + 1] == 0x4E && mgr_body[i + 3] == 0xE8 {
            if let Some(dst) = image.resolve_rel32_call_in(led_mgr_set_button, mgr_body, i + 4) {
                obj_off = Some(mgr_body[i + 2] as usize);
                slider_set_fn = Some(dst);
                break;
            }
        }
    }
    let slider_led_obj_off =
        obj_off.ok_or_else(|| "LedManager slider_led_obj_off not found".to_owned())?;
    let slider_set_fn =
        slider_set_fn.ok_or_else(|| "TouchSliderLedObject::setButtonLed not found".to_owned())?;

    // TouchSliderLedObject::setButtonLed: 53 8B 59 <impl_off> ... E8 <Impl::setButtonLed>
    let obj_body = image
        .func_slice(slider_set_fn, 0x40)
        .ok_or_else(|| "TouchSliderLedObject::setButtonLed unreadable".to_owned())?;
    let mut impl_off = None;
    let mut impl_set_fn = None;
    for i in 0..obj_body.len().saturating_sub(3) {
        if obj_body[i] == 0x8B && obj_body[i + 1] == 0x59 {
            impl_off = Some(obj_body[i + 2] as usize);
            break;
        }
    }
    for i in (0..obj_body.len().saturating_sub(5)).rev() {
        if obj_body[i] == 0xE8 {
            if let Some(dst) = image.resolve_rel32_call_in(slider_set_fn, obj_body, i + 1) {
                impl_set_fn = Some(dst);
                break;
            }
        }
    }
    let slider_led_impl_off =
        impl_off.ok_or_else(|| "TouchSliderLedObject impl_off not found".to_owned())?;
    let impl_set_fn = impl_set_fn
        .ok_or_else(|| "TouchSliderLedObject::Impl::setButtonLed not found".to_owned())?;

    // TouchSliderLedObject::Impl::setButtonLed 内部:
    // ref 表: 8B <modrm> <sib> <table_va> (首项 0x01010005)
    // stopTrack: EBP 帧 `50 FF 75 ??` / ESP 帧 `50 55` + `8D 4B <sr_off> E8`
    // playTrack: EBP 帧 `50 57 FF 75 ??` / ESP 帧 `50 57 55` + `8D 4B <sr_off> E8`
    let impl_body = slice_exact(image, impl_set_fn, 0x220)?;
    let mut ref_table = None;
    for i in 0..impl_body.len().saturating_sub(7) {
        if impl_body[i] == 0x8B
            && (impl_body[i + 1] & 0xC7) == 0x04
            && (impl_body[i + 2] & 0xC7) == 0x85
        {
            let va = read_u32_le(impl_body, i + 3).unwrap_or(0) as usize;
            if let Some(arr) = read_u32_array::<SLIDER_LED_UNIT_COUNT>(image, va) {
                if arr[0] == 0x0101_0005 {
                    ref_table = Some(arr);
                    break;
                }
            }
        }
    }
    let slider_led_ref_ids =
        ref_table.ok_or_else(|| "TouchSliderLedObject ref table not found".to_owned())?;

    let mut sr_off = None;
    let mut sr_stop_track = None;
    let mut sr_play_track = None;
    for i in 0..impl_body.len().saturating_sub(14) {
        if impl_body[i] == 0x8D && impl_body[i + 1] == 0x4B && impl_body[i + 3] == 0xE8 {
            let off = impl_body[i + 2] as usize;
            if let Some(dst) = image.resolve_rel32_call_in(impl_set_fn, impl_body, i + 4) {
                let is_play_ebp = i >= 5
                    && impl_body[i - 5] == 0x50
                    && impl_body[i - 4] == 0x57
                    && impl_body[i - 3] == 0xFF;
                let is_play_esp = i >= 3
                    && impl_body[i - 3] == 0x50
                    && impl_body[i - 2] == 0x57
                    && impl_body[i - 1] == 0x55;
                let is_stop_ebp = i >= 4 && impl_body[i - 4] == 0x50 && impl_body[i - 3] == 0xFF;
                let is_stop_esp = i >= 2 && impl_body[i - 2] == 0x50 && impl_body[i - 1] == 0x55;

                if is_play_ebp || is_play_esp {
                    sr_off = Some(off);
                    sr_play_track = Some(dst);
                } else if (is_stop_ebp || is_stop_esp) && sr_stop_track.is_none() {
                    sr_off = Some(off);
                    sr_stop_track = Some(dst);
                }
            }
        }
    }

    Ok((
        slider_led_obj_off,
        slider_led_impl_off,
        sr_off.ok_or_else(|| "TouchSliderLedObject sr_off not found".to_owned())?,
        slider_led_ref_ids,
        sr_play_track.ok_or_else(|| "SrPlayer::playTrack not found".to_owned())?,
        sr_stop_track.ok_or_else(|| "SrPlayer::stopTrack not found".to_owned())?,
    ))
}

#[allow(clippy::type_complexity)]
fn extract_enabled_sr_methods(
    image: &GameImage,
    impl_set_button_enabled: usize,
) -> Result<(u32, u32, u32, usize, usize, usize, usize, usize), String> {
    let body = slice_exact(image, impl_set_button_enabled, 0x260)?;
    // 动态识别 L_Common_device_eff_active_loop 图层基址 (有 MateGarden 为 0x01060000 否则为 0x01050000)
    let mut loop_layer_base = None;
    for i in 0..body.len().saturating_sub(10) {
        if body[i] == 0x68 && body[i + 5] == 0x55 && body[i + 6] == 0x8D && body[i + 9] == 0xE8 {
            if let Some(imm) = read_u32_le(body, i + 1) {
                if (imm & 0xFF00_FFFF) == 0x0100_0800 {
                    let layer = imm & 0xFFFF_0000;
                    if (0x0105_0000..=0x0108_0000).contains(&layer) {
                        loop_layer_base = Some(layer);
                        break;
                    }
                }
            }
        }
    }
    let loop_layer_base =
        loop_layer_base.ok_or_else(|| "active_loop layer base not found".to_owned())?;
    let eff_layer_base = loop_layer_base - 0x0001_0000;
    let box_layer_base = loop_layer_base - 0x0002_0000;
    let loop_active_id = loop_layer_base | 0x0800;
    let loop_hide_id = loop_layer_base | 0x0C00;

    let mut is_playing = None;
    let mut get_frame = None;
    let mut stop_anim = None;
    let mut play_loop = None;
    let mut seek_frame = None;

    for i in 0..body.len().saturating_sub(14) {
        if body[i] == 0x68
            && read_u32_le(body, i + 1) == Some(loop_active_id)
            && body[i + 5] == 0x55
        {
            // push <loop_active_id>; push ebp; lea ecx, [ebx+8]; call is_playing / get_frame
            if body[i + 6] == 0x8D && body[i + 9] == 0xE8 {
                let dst = image.resolve_rel32_call_in(impl_set_button_enabled, body, i + 10);
                if body.get(i + 14) == Some(&0x3C) && is_playing.is_none() {
                    is_playing = dst;
                } else if get_frame.is_none() {
                    get_frame = dst;
                }
            }
        }
        // 68 <loop_hide_id> 57 C7 44 24 ?? 00 00 00 00 E8 <stop_anim>
        if body[i] == 0x68
            && read_u32_le(body, i + 1) == Some(loop_hide_id)
            && body[i + 5] == 0x57
            && body[i + 6] == 0xC7
            && body.get(i + 14) == Some(&0xE8)
            && stop_anim.is_none()
        {
            stop_anim = image.resolve_rel32_call_in(impl_set_button_enabled, body, i + 15);
        }
        // 68 <loop_active_id> 57 E8 <play_loop> ... 68 <loop_active_id> 57 E8 <seek_frame>
        if body[i] == 0x68
            && read_u32_le(body, i + 1) == Some(loop_active_id)
            && body[i + 5] == 0x57
            && body[i + 6] == 0xE8
        {
            let dst = image.resolve_rel32_call_in(impl_set_button_enabled, body, i + 7);
            if play_loop.is_none() {
                play_loop = dst;
            } else if seek_frame.is_none() {
                seek_frame = dst;
            }
        }
    }

    Ok((
        box_layer_base,
        eff_layer_base,
        loop_layer_base,
        is_playing.ok_or_else(|| "SrPlayer::isAnimPlaying not found".to_owned())?,
        get_frame.ok_or_else(|| "SrPlayer::getAnimFrame not found".to_owned())?,
        stop_anim.ok_or_else(|| "SrPlayer::stopAnim not found".to_owned())?,
        play_loop.ok_or_else(|| "SrPlayer::playLoopAnim not found".to_owned())?,
        seek_frame.ok_or_else(|| "SrPlayer::seekAnimFrame not found".to_owned())?,
    ))
}

fn extract_slider_input_symbols(
    image: &GameImage,
    trig_anchor: usize,
) -> Result<(usize, usize, usize, usize), String> {
    let slice = slice_exact(image, trig_anchor, 0x120)?;
    // 锚点偏移 +19 为 `A1 <input_mgr_ptr_va>`
    if slice.get(19) != Some(&0xA1) {
        return Err("input_mgr mov eax, [disp32] mismatch".to_owned());
    }
    let input_mgr_ptr_va =
        read_u32_le(slice, 20).ok_or_else(|| "input_mgr_ptr_va unreadable".to_owned())? as usize;

    // 紧随指令 `8B 80 <slider_ctrl_off>` (mov eax, [eax+0x90])
    let mut slider_ctrl_off = None;
    for i in 24..60.min(slice.len().saturating_sub(6)) {
        if slice[i] == 0x8B && slice[i + 1] == 0x80 {
            slider_ctrl_off = Some(read_u32_le(slice, i + 2).unwrap_or(0) as usize);
            break;
        }
    }
    let slider_ctrl_off = slider_ctrl_off.ok_or_else(|| "slider_ctrl_off not found".to_owned())?;

    // 两次 `8B 4C 24 ?? 50 E8 <fn> 3C 01`: 第一次 is_triggered 第二次 is_held
    let mut calls = Vec::new();
    for i in 0x60..slice.len().saturating_sub(12) {
        if slice[i] == 0x8B
            && slice[i + 1] == 0x4C
            && slice[i + 2] == 0x24
            && slice[i + 4] == 0x50
            && slice[i + 5] == 0xE8
            && slice[i + 10] == 0x3C
            && slice[i + 11] == 0x01
        {
            if let Some(dst) = image.resolve_rel32_call_in(trig_anchor, slice, i + 6) {
                calls.push(dst);
            }
        }
    }
    if calls.len() < 2 {
        return Err("SliderInput is_triggered / is_held calls not found".to_owned());
    }

    Ok((input_mgr_ptr_va, slider_ctrl_off, calls[0], calls[1]))
}

fn extract_mate_garden_and_layer_vis<M: PatchMemory>(
    mem: &M,
    image: &GameImage,
    _impl_set_button_set: usize,
) -> Result<(Option<[u32; SLOT_COUNT]>, usize, usize), String> {
    let mg_anchor = pattern::scan(mem, SHOW_MATE_GARDEN_ANCHOR);
    if mg_anchor != 0 {
        let slice = slice_exact(image, mg_anchor - 0x10, 0x80)?;
        let base_va = mg_anchor - 0x10;
        // mg_anchor + 8: 4 字节 mate_garden_ref_table 地址
        let table_va = read_u32_le(slice, 0x10 + 8).unwrap_or(0) as usize;
        let refs = read_u32_array::<SLOT_COUNT>(image, table_va);

        // mg_anchor - 6: E8 <stop_all_anims> (后跟 1 字节 `push esi`)
        let stop_all = image
            .resolve_rel32_call_in(base_va, slice, 0x10 - 5)
            .ok_or_else(|| "SrPlayer::stopAllAnims not found".to_owned())?;

        // 同函数后续: 6A 01 68 00 00 03 01 8B CF E8 <set_layer_visible>
        let mut set_layer_vis = None;
        for i in 0x20..slice.len().saturating_sub(14) {
            if slice[i] == 0x6A
                && slice[i + 1] == 0x01
                && slice[i + 2] == 0x68
                && read_u32_le(slice, i + 3) == Some(0x0103_0000)
                && slice[i + 9] == 0xE8
            {
                set_layer_vis = image.resolve_rel32_call_in(base_va, slice, i + 10);
                break;
            }
        }
        let set_layer_vis =
            set_layer_vis.ok_or_else(|| "SrPlayer::setLayerVisible not found".to_owned())?;
        return Ok((refs, stop_all, set_layer_vis));
    }

    // 无 MateGarden 版本回退扫描 Chat 图层显示 (6A 01 68 00 00 02 01 8B CE E8)
    let chat_vis = pattern::scan(
        mem,
        "6A 01 68 00 00 02 01 8B CE E8 ?? ?? ?? ?? 68 00 00 02 01 8B CE E8",
    );
    if chat_vis != 0 {
        let set_layer_vis = extract_call_after_anchor(image, chat_vis, 9)
            .ok_or_else(|| "SrPlayer::setLayerVisible fallback failed".to_owned())?;
        let stop_all = extract_call_after_anchor(image, chat_vis, 21)
            .ok_or_else(|| "SrPlayer::stopAllAnims fallback failed".to_owned())?;
        return Ok((None, stop_all, set_layer_vis));
    }

    Err("SrPlayer::setLayerVisible / stopAllAnims not found".to_owned())
}

fn extract_sr_accessor_helpers(
    image: &GameImage,
    sr_set_cast_visible: usize,
) -> Result<(usize, usize, usize, usize), String> {
    // SrPlayer::setCastVisible 内连续 4 次 E8 调用 (ctor/open/findCast/dtor)
    let body = slice_exact(image, sr_set_cast_visible, 0x80)?;
    let mut calls = Vec::with_capacity(4);
    for i in 0..body.len().saturating_sub(5) {
        if body[i] == 0xE8 {
            if let Some(dst) = image.resolve_rel32_call_in(sr_set_cast_visible, body, i + 1) {
                calls.push(dst);
                if calls.len() == 4 {
                    return Ok((calls[0], calls[1], calls[2], calls[3]));
                }
            }
        }
    }
    Err("SrLayerAccessor helpers not found in SrPlayer::setCastVisible".to_owned())
}

fn extract_cast_scale_off(
    image: &GameImage,
    sr_set_cast_position: usize,
    sr_set_cast_color: usize,
) -> Result<usize, String> {
    let pos_body = slice_exact(image, sr_set_cast_position, 0x80)?;
    let mut pos_off = None;
    for i in 0..pos_body.len().saturating_sub(4) {
        if pos_body[i] == 0x8D && pos_body[i + 1] == 0x48 && pos_body[i + 3] == 0x3B {
            pos_off = Some(pos_body[i + 2] as usize);
            break;
        }
    }
    let pos_off = pos_off.ok_or_else(|| "SrCast pos_off not found".to_owned())?;

    let col_body = slice_exact(image, sr_set_cast_color, 0x80)?;
    let mut color_off = None;
    for i in 0..col_body.len().saturating_sub(6) {
        if col_body[i] == 0x89 && col_body[i + 1] == 0x88 {
            color_off = Some(read_u32_le(col_body, i + 2).unwrap_or(0) as usize);
            break;
        }
    }
    let color_off = color_off.ok_or_else(|| "SrCast color_off not found".to_owned())?;

    // SrTransform 布局: pos (+0x00 12B) rot (+0x0C 12B) scale (+0x18 12B) matColor (+0x24)
    if color_off != pos_off + 0x24 {
        return Err(format!(
            "unexpected SrTransform layout (pos=0x{pos_off:X}, color=0x{color_off:X})"
        ));
    }
    Ok(pos_off + 0x18)
}

fn extract_text_font_param_offsets<M: PatchMemory>(
    mem: &M,
    image: &GameImage,
) -> Option<TextFontParamOffsets> {
    let fp_anchor = TEXT_FONT_PARAM_ANCHORS
        .iter()
        .find_map(|&pat| {
            let addr = pattern::scan(mem, pat);
            (addr != 0).then_some(addr)
        })
        .unwrap_or(0);
    let apply_anchor = pattern::scan(mem, APPLY_FONT_PARAM_ANCHOR);
    if fp_anchor == 0 || apply_anchor == 0 {
        return None;
    }

    let fp_slice = slice_exact(image, fp_anchor, 8).ok()?;
    let font_param_off = read_u32_le(fp_slice, 2)? as usize;

    // applyFontParam 以 cast+0x1F4 为基址寻址 FontParamData (+0x100)
    let apply_slice = slice_exact(image, apply_anchor, 0x48).ok()?;
    // +44: 8B 8F <outline_disp> +50: 8D B7 <outline_color_disp>
    if apply_slice.get(44) != Some(&0x8B)
        || apply_slice.get(45) != Some(&0x8F)
        || apply_slice.get(50) != Some(&0x8D)
        || apply_slice.get(51) != Some(&0xB7)
    {
        return None;
    }
    let outline_disp = read_u32_le(apply_slice, 46)? as usize;
    let outline_color_disp = read_u32_le(apply_slice, 52)? as usize;

    // 在 apply_anchor 前 0x100 字节内提取 shadowColor (`8D B7 <disp>`) 与 shadowY/shadowX (`66 0F 6E 87 <disp>`)
    let back_start = apply_anchor.checked_sub(0x100)?;
    let back_slice = slice_exact(image, back_start, 0x100).ok()?;
    let mut shadow_color_disp = None;
    let mut shadow_xy_disps = Vec::with_capacity(2);
    for i in 0..back_slice.len().saturating_sub(8) {
        if back_slice[i] == 0x66
            && back_slice[i + 1] == 0x0F
            && back_slice[i + 2] == 0x6E
            && back_slice[i + 3] == 0x87
        {
            shadow_xy_disps.push(read_u32_le(back_slice, i + 4)? as usize);
        }
        if back_slice[i] == 0x8D && back_slice[i + 1] == 0xB7 {
            let d = read_u32_le(back_slice, i + 2)? as usize;
            if d < outline_color_disp && outline_color_disp - d <= 0x10 {
                shadow_color_disp = Some(d);
            }
        }
    }
    if shadow_xy_disps.len() < 2 {
        return None;
    }
    let shadow_color_disp = shadow_color_disp?;
    let fp_base_disp = outline_disp.checked_sub(0x1C)?;

    // 首条 `movd xmm0, [edi+disp]` 读 shadowY (+0x10) 次条读 shadowX (+0x0C)
    Some(TextFontParamOffsets {
        font_param_off,
        shadow_y_off: shadow_xy_disps[0].checked_sub(fp_base_disp)?,
        shadow_x_off: shadow_xy_disps[1].checked_sub(fp_base_disp)?,
        shadow_color_off: shadow_color_disp.checked_sub(fp_base_disp)?,
    })
}

fn read_u32_array<const N: usize>(image: &GameImage, va: usize) -> Option<[u32; N]> {
    let off = va.checked_sub(image.game_base())?;
    let mut out = [0u32; N];
    for (idx, slot) in out.iter_mut().enumerate() {
        *slot = read_u32_le(image.image(), off + idx * 4)?;
    }
    Some(out)
}
