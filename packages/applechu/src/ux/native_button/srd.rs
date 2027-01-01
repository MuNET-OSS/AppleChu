//! `CHU_UI_Common_01_v10` 与 `CHU_LED_Slider_00_v10` SurfRide 层/Cast/动画 ID

pub const SLOT_COUNT: usize = 8;
pub const SLIDER_KEY_COUNT: usize = 16;
pub const SLIDER_LED_UNIT_COUNT: usize = 31;

// CHU_UI_Common_01_v10 图层
pub const LAYER_DEVICE_POS: u32 = 0x0101_0000;
pub const LAYER_DEVICE_CHAT: u32 = 0x0102_0000;
pub const LAYER_MATE_GARDEN_ICON: u32 = 0x0103_0000;

// L_Common_device_pos 动画
pub const ANIM_POS_CHANGE: u32 = 0x0101_0800;
pub const ANIM_IN_ALL: u32 = 0x0101_0C00;

// L_Common_device_box 动画
pub const ANIM_BOX_CHANGE_DEVICE: u32 = 0x0104_0800;
pub const ANIM_BOX_HIDE: u32 = 0x0104_0C00;

// L_Common_device_eff_box 动画
pub const ANIM_EFF_CHANGE_DEVICE: u32 = 0x0105_0800;
pub const ANIM_EFF_ACTION_EFFECT: u32 = 0x0105_0C00;

// L_Common_device_eff_active_loop 动画
pub const ANIM_LOOP_CHANGE_DEVICE: u32 = 0x0106_0400;
pub const ANIM_LOOP_ACTIVE: u32 = 0x0106_0800;
pub const ANIM_LOOP_HIDE: u32 = 0x0106_0C00;

// L_Common_device_box Cast 槽位 (CHU_UI_Common_01_v10.h 1-indexed)
pub const CAST_BOX_BG: u32 = 0x0104_0003;
pub const CAST_BOX_W_BG: u32 = 0x0104_0004;
pub const CAST_BOX_Y_BG: u32 = 0x0104_0007;
pub const CAST_BOX_Y_TXT: u32 = 0x0104_0008;
pub const CAST_BOX_B_BG: u32 = 0x0104_0009;
pub const CAST_BOX_R_BG: u32 = 0x0104_000C;
pub const CAST_BOX_R_TXT_0: u32 = 0x0104_000D;
pub const CAST_BOX_R_TXT_1: u32 = 0x0104_000E;
pub const CAST_BOX_G_BG: u32 = 0x0104_0011;
pub const CAST_BOX_G_TXT: u32 = 0x0104_0012;

// L_Common_device_eff_box Cast
pub const CAST_EFF_01: u32 = 0x0105_0004;

// L_Common_device_eff_active_loop Cast
pub const CAST_LOOP_VEC_SMALL: u32 = 0x0106_0003;
pub const CAST_LOOP_VEC_MIDDLE_00: u32 = 0x0106_0005;
pub const CAST_LOOP_VEC_MIDDLE_01: u32 = 0x0106_0007;

// L_Common_device_chat 动画与 Cast (4 个可复用 TXT_Chat 槽位覆盖全部 8 槽)
pub const ANIM_CHAT_LAYER_IN: u32 = 0x0102_0400;
pub const ANIM_CHAT_LAYER_LOOP: u32 = 0x0102_0800;
pub const ANIM_CHAT_LAYER_OUT: u32 = 0x0102_0C00;
pub const ANIM_CHAT_NORMAL_IN: u32 = 0x0201_0400;
pub const ANIM_CHAT_NORMAL_LOOP: u32 = 0x0201_0800;
pub const CAST_CHAT_BUBBLE_FIRST: u32 = 0x0201_0003;
pub const CAST_CHAT_BUBBLE_LAST: u32 = 0x0201_000A;
pub const CAST_CHAT_TEXT: u32 = 0x0201_000B;
pub const REF_CHAT_BT: [u32; 4] = [0x0102_0002, 0x0102_0003, 0x0102_0004, 0x0102_0005];
// Chat_control 原点 (1400, 600) 与 SRD TRS2 中 Chat_Bt_00..03 默认偏移
pub const OVERLAY_CONTROL_ORIGIN_X: f32 = 1400.0;
pub const OVERLAY_CONTROL_ORIGIN_Y: f32 = 600.0;
// 1920x1080 下原生按钮文本顶边对齐 y=1036..1060
pub const BUTTON_BAR_LABEL_Y: f32 = 1036.0;
pub const CHAT_REF_DEFAULT_X: [f32; 4] = [-1000.0, -842.0, -684.0, -526.0];
pub const CHAT_REF_DEFAULT_Y: f32 = 426.0;
pub const CHAT_TEXT_DEFAULT_POS: [f32; 3] = [3.0, -4.0, 0.0];

// CHU_LED_Slider_00_v10 L_Slider_unit 动画
pub const LED_ANIM_RGBX_OFF: u32 = 0x0103_1800;
pub const LED_ANIM_RGBX_RED: u32 = 0x0103_2000;
pub const LED_ANIM_RGBX_GREEN: u32 = 0x0103_2400;
pub const LED_ANIM_RGBX_YELLOW: u32 = 0x0103_2C00;
pub const LED_ANIM_XXXA_ON: u32 = 0x0103_4C00;
pub const LED_ANIM_XXXA_OFF: u32 = 0x0103_5000;
pub const LED_ANIM_XXXA_BLINK_ONCE: u32 = 0x0103_5400;
pub const LED_ANIM_XXXA_INVALID: u32 = 0x0103_5800;

// TouchSliderLedObject::Impl 轨道槽位 (0x00C1B570)
pub const LED_TRACK_COLOR: u32 = 1;
pub const LED_TRACK_ON: u32 = 2;
pub const LED_TRACK_BLINK: u32 = 3;
pub const LED_TRACK_INVALID: u32 = 4;

// 占用 Chat / MateGarden 图层的原生 MenuButtonSet ID
pub const BUTTON_SET_CHAT: i32 = 46;
pub const BUTTON_SET_MUSIC_RESULT: i32 = 47;
pub const BUTTON_SET_MUSIC_RESULT_NET_BATTLE: i32 = 48;
pub const BUTTON_SET_MATE_GARDEN_CHEER: i32 = 65;

/// 打包 SurfRide Cast 颜色 u32 (`0xAARRGGBB` / 小端 `[B, G, R, A]` 对齐 `Color::set`)
#[inline]
pub const fn sr_rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    (b as u32) | ((g as u32) << 8) | ((r as u32) << 16) | ((a as u32) << 24)
}
