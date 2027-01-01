//! 黄 / 绿 / 红原生按钮配色配置与槽位布局解析

use super::srd::{
    sr_rgba, CAST_BOX_B_BG, CAST_BOX_G_BG, CAST_BOX_G_TXT, CAST_BOX_R_BG, CAST_BOX_R_TXT_0,
    CAST_BOX_R_TXT_1, CAST_BOX_Y_BG, CAST_BOX_Y_TXT, CAST_LOOP_VEC_MIDDLE_00,
    CAST_LOOP_VEC_MIDDLE_01, CAST_LOOP_VEC_SMALL, LED_ANIM_RGBX_GREEN, LED_ANIM_RGBX_RED,
    LED_ANIM_RGBX_YELLOW, SLIDER_KEY_COUNT, SLOT_COUNT,
};

/// 支持的原生底部按钮颜色
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ButtonColor {
    Yellow,
    Green,
    Red,
}

/// 对应 `CHU_UI_Common_01_v10` 的按钮键宽档位
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ButtonSlotWidth {
    #[default]
    Auto,
    TwoKey,
    ThreeKey,
    FourKey,
}

/// 解析后的具体按钮键宽
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResolvedSlotWidth {
    Two,
    Three,
    Four,
}

impl ResolvedSlotWidth {
    /// `CHU_UI_Common_01_v10` 内部彩色底板 Cast 宽度 (1920x1080 坐标系)
    pub const fn bg_width_px(self) -> f32 {
        match self {
            Self::Two => 158.0,
            Self::Three => 238.0,
            Self::Four => 318.0,
        }
    }

    /// `CHU_UI_Common_01_v10` 外层 `C_device_BG` 基准宽度
    pub const fn frame_width_px(self) -> f32 {
        match self {
            Self::Two => 160.0,
            Self::Three => 240.0,
            Self::Four => 320.0,
        }
    }

    /// 匹配对应外框宽度的空白 `A_change_device` 帧号
    pub const fn blank_box_frame(self) -> u32 {
        match self {
            Self::Two => 0,
            Self::Three => 1,
            Self::Four => 2,
        }
    }

    /// 匹配对应宽度的中性 `eff_box` / `active_loop` 帧号
    pub const fn neutral_effect_frame(self) -> u32 {
        match self {
            Self::Two => 8,
            Self::Three => 6,
            Self::Four => 25,
        }
    }

    /// 匹配对应宽度的常亮光效矢量 Cast ID
    pub const fn active_loop_cast_id(self) -> u32 {
        match self {
            Self::Two => CAST_LOOP_VEC_SMALL,
            Self::Three => CAST_LOOP_VEC_MIDDLE_00,
            Self::Four => CAST_LOOP_VEC_MIDDLE_01,
        }
    }
}

/// 原生 `A_pos_change` 底部栏槽位布局模式
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LayoutMode {
    Six,
    Seven,
    Eight,
}

impl LayoutMode {
    pub const fn from_slot_count(count: usize) -> Self {
        match count {
            7 => Self::Seven,
            8 => Self::Eight,
            _ => Self::Six,
        }
    }

    pub const fn active_slots(self) -> usize {
        match self {
            Self::Six => 6,
            Self::Seven => 7,
            Self::Eight => 8,
        }
    }

    /// 槽位默认手台键范围 `(start_key, end_key)` 闭区间
    pub const fn default_key_range(self, slot: u8) -> Option<(u8, u8)> {
        match self {
            Self::Six => match slot {
                0 => Some((0, 2)),
                1 => Some((3, 5)),
                2 => Some((6, 9)),
                3 => Some((10, 11)),
                4 => Some((12, 13)),
                5 => Some((14, 15)),
                _ => None,
            },
            Self::Seven => match slot {
                0 => Some((0, 2)),
                1 => Some((3, 5)),
                2 => Some((6, 7)),
                3 => Some((8, 9)),
                4 => Some((10, 11)),
                5 => Some((12, 13)),
                6 => Some((14, 15)),
                _ => None,
            },
            Self::Eight => {
                if (slot as usize) < SLOT_COUNT {
                    let start = slot * 2;
                    Some((start, start + 1))
                } else {
                    None
                }
            }
        }
    }

    /// 槽位默认视觉宽度档位
    pub const fn default_width(self, slot: u8) -> Option<ResolvedSlotWidth> {
        let Some((start, end)) = self.default_key_range(slot) else {
            return None;
        };
        match end - start + 1 {
            2 => Some(ResolvedSlotWidth::Two),
            3 => Some(ResolvedSlotWidth::Three),
            4 => Some(ResolvedSlotWidth::Four),
            _ => Some(ResolvedSlotWidth::Two),
        }
    }

    /// 槽位中心 X 坐标 (基于 `A_pos_change` 中相对 `C_device_control` 的偏移)
    pub const fn slot_center_x(self, slot: u8) -> Option<f32> {
        let rel = match self {
            Self::Six => match slot {
                0 => -516.0,
                1 => -278.0,
                2 => 0.0,
                3 => 239.0,
                4 => 398.0,
                5 => 557.0,
                _ => return None,
            },
            Self::Seven => match slot {
                0 => -516.0,
                1 => -278.0,
                2 => -79.0,
                3 => 80.0,
                4 => 239.0,
                5 => 398.0,
                6 => 557.0,
                _ => return None,
            },
            Self::Eight => match slot {
                0 => -557.0,
                1 => -398.0,
                2 => -239.0,
                3 => -80.0,
                4 => 80.0,
                5 => 239.0,
                6 => 398.0,
                7 => 557.0,
                _ => return None,
            },
        };
        Some(958.0 + rel)
    }
}

/// `(ButtonColor, ResolvedSlotWidth)` 对应的完整原生视觉与 LED 参数
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorVisualProfile {
    pub color: ButtonColor,
    pub width: ResolvedSlotWidth,
    /// `L_Common_device_box` 的 `A_change_device` 帧号
    pub box_frame: u32,
    /// `L_Common_device_eff_box` 的 `A_change_device` 帧号
    pub eff_frame: u32,
    /// `L_Common_device_eff_active_loop` 的 `A_change_device` 帧号
    pub loop_frame: u32,
    /// 需要保持可见的彩色底板 Cast (空白帧或自定义宽度时非 0)
    pub show_bg_cast: u32,
    /// 原生帧宽度不匹配时覆盖 `show_bg_cast` 宽度
    pub override_bg_width: Option<f32>,
    /// 应用 `box_frame` 后需隐藏的烘焙日文贴图或底层底板 Cast
    pub hide_box_casts: [u32; 3],
    /// 可选覆盖 `L_Common_device_eff_box/C_effect_01` 的 `(crop_index, sr_rgba_tint)`
    pub eff_override: Option<(u32, u32)>,
    /// 可选覆盖 `L_Common_device_eff_active_loop` 的 `(cast_id, sr_rgba_color)`
    pub loop_color_override: Option<(u32, u32)>,
    /// `CHU_LED_Slider_00_v10` 原生 RGB 颜色动画 ID
    pub led_color_anim: u32,
    /// SurfRide 字节序下的默认按钮文字颜色
    pub default_label_color: u32,
}

impl ButtonColor {
    /// `TouchSliderLedObject` 原生 RGB 颜色动画 ID
    pub const fn led_color_anim(self) -> u32 {
        match self {
            Self::Yellow => LED_ANIM_RGBX_YELLOW,
            Self::Green => LED_ANIM_RGBX_GREEN,
            Self::Red => LED_ANIM_RGBX_RED,
        }
    }

    /// `L_Common_device_eff_active_loop` 原生常亮光效颜色
    pub const fn active_loop_rgba(self) -> u32 {
        match self {
            Self::Yellow => sr_rgba(255, 255, 0, 255),
            Self::Green => sr_rgba(0, 255, 0, 255),
            Self::Red => sr_rgba(255, 0, 0, 255),
        }
    }

    /// `L_Common_device_eff_box/C_effect_01` 原生 `(crop_index, tint_rgba)`
    pub const fn eff_box_style(self) -> (u32, u32) {
        match self {
            Self::Yellow => (3, sr_rgba(255, 255, 255, 255)),
            // SRD 第 6/7 帧绿色按压特效色值字节 [A=FF, R=9A, G=FF, B=FF]
            Self::Green => (1, sr_rgba(0x9A, 0xFF, 0xFF, 0xFF)),
            Self::Red => (2, sr_rgba(255, 255, 255, 255)),
        }
    }

    /// 原生按钮文字颜色 (CHU_UI_Common_00_v10.dds 所有底色均使用纯白字配深色描边)
    pub const fn default_label_color(self) -> u32 {
        match self {
            Self::Yellow | Self::Green | Self::Red => sr_rgba(255, 255, 255, 255),
        }
    }

    /// 解析颜色与键宽对应的原生视觉配置
    pub const fn visual_profile(self, width: ResolvedSlotWidth) -> ColorVisualProfile {
        match (self, width) {
            // 帧 46 为原生 2 键空白黄底 (C_device_Y_BG 可见 C_device_Y_txt 隐藏)
            (Self::Yellow, ResolvedSlotWidth::Two) => ColorVisualProfile {
                color: self,
                width,
                box_frame: 46,
                eff_frame: 46,
                loop_frame: 46,
                show_bg_cast: CAST_BOX_Y_BG,
                override_bg_width: None,
                hide_box_casts: [CAST_BOX_Y_TXT, 0, 0],
                eff_override: None,
                loop_color_override: None,
                led_color_anim: self.led_color_anim(),
                default_label_color: self.default_label_color(),
            },
            // 帧 59 为原生 4 键黄底 (318px) 隐藏烘焙文字 C_device_Y_txt
            (Self::Yellow, ResolvedSlotWidth::Four) => ColorVisualProfile {
                color: self,
                width,
                box_frame: 59,
                eff_frame: 59,
                loop_frame: 59,
                show_bg_cast: CAST_BOX_Y_BG,
                override_bg_width: None,
                hide_box_casts: [CAST_BOX_Y_TXT, 0, 0],
                eff_override: None,
                loop_color_override: None,
                led_color_anim: self.led_color_anim(),
                default_label_color: self.default_label_color(),
            },
            // 3 键黄底无内置帧 使用 3 键空白帧并缩放 C_device_Y_BG 与染色特效
            (Self::Yellow, ResolvedSlotWidth::Three) => ColorVisualProfile {
                color: self,
                width,
                box_frame: width.blank_box_frame(),
                eff_frame: width.neutral_effect_frame(),
                loop_frame: width.neutral_effect_frame(),
                show_bg_cast: CAST_BOX_Y_BG,
                override_bg_width: Some(width.bg_width_px()),
                hide_box_casts: [CAST_BOX_Y_TXT, 0, 0],
                eff_override: Some(self.eff_box_style()),
                loop_color_override: Some((width.active_loop_cast_id(), self.active_loop_rgba())),
                led_color_anim: self.led_color_anim(),
                default_label_color: self.default_label_color(),
            },
            // 帧 6 为原生 3 键绿底 (MoveLeft) 隐藏底层蓝底 C_device_B_BG 与 C_device_G_txt
            (Self::Green, ResolvedSlotWidth::Three) => ColorVisualProfile {
                color: self,
                width,
                box_frame: 6,
                eff_frame: 6,
                loop_frame: 6,
                show_bg_cast: CAST_BOX_G_BG,
                override_bg_width: None,
                hide_box_casts: [CAST_BOX_G_TXT, CAST_BOX_B_BG, 0],
                eff_override: None,
                loop_color_override: None,
                led_color_anim: self.led_color_anim(),
                default_label_color: self.default_label_color(),
            },
            // 2/4 键绿底在 SRD 中无内置帧 缩放 C_device_G_BG 并染色特效
            (Self::Green, ResolvedSlotWidth::Two | ResolvedSlotWidth::Four) => ColorVisualProfile {
                color: self,
                width,
                box_frame: width.blank_box_frame(),
                eff_frame: width.neutral_effect_frame(),
                loop_frame: width.neutral_effect_frame(),
                show_bg_cast: CAST_BOX_G_BG,
                override_bg_width: Some(width.bg_width_px()),
                hide_box_casts: [CAST_BOX_G_TXT, CAST_BOX_B_BG, 0],
                eff_override: Some(self.eff_box_style()),
                loop_color_override: Some((width.active_loop_cast_id(), self.active_loop_rgba())),
                led_color_anim: self.led_color_anim(),
                default_label_color: self.default_label_color(),
            },
            // 帧 50 为原生 2 键红底 (NextRight02) 隐藏烘焙红字 Cast
            (Self::Red, ResolvedSlotWidth::Two) => ColorVisualProfile {
                color: self,
                width,
                box_frame: 50,
                eff_frame: 50,
                loop_frame: 50,
                show_bg_cast: CAST_BOX_R_BG,
                override_bg_width: None,
                hide_box_casts: [CAST_BOX_R_TXT_0, CAST_BOX_R_TXT_1, 0],
                eff_override: None,
                loop_color_override: None,
                led_color_anim: self.led_color_anim(),
                default_label_color: self.default_label_color(),
            },
            // 帧 5 为原生 4 键红底 (Decide) 隐藏烘焙红字 Cast
            (Self::Red, ResolvedSlotWidth::Four) => ColorVisualProfile {
                color: self,
                width,
                box_frame: 5,
                eff_frame: 5,
                loop_frame: 5,
                show_bg_cast: CAST_BOX_R_BG,
                override_bg_width: None,
                hide_box_casts: [CAST_BOX_R_TXT_0, CAST_BOX_R_TXT_1, 0],
                eff_override: None,
                loop_color_override: None,
                led_color_anim: self.led_color_anim(),
                default_label_color: self.default_label_color(),
            },
            // 3 键红底使用 3 键空白帧并缩放 C_device_R_BG 与染色特效
            (Self::Red, ResolvedSlotWidth::Three) => ColorVisualProfile {
                color: self,
                width,
                box_frame: width.blank_box_frame(),
                eff_frame: width.neutral_effect_frame(),
                loop_frame: width.neutral_effect_frame(),
                show_bg_cast: CAST_BOX_R_BG,
                override_bg_width: Some(width.bg_width_px()),
                hide_box_casts: [CAST_BOX_R_TXT_0, CAST_BOX_R_TXT_1, 0],
                eff_override: Some(self.eff_box_style()),
                loop_color_override: Some((width.active_loop_cast_id(), self.active_loop_rgba())),
                led_color_anim: self.led_color_anim(),
                default_label_color: self.default_label_color(),
            },
        }
    }
}

/// 结合调用方偏好与当前布局解析具体键宽
pub const fn resolve_width(
    pref: ButtonSlotWidth,
    layout: LayoutMode,
    slot: u8,
) -> ResolvedSlotWidth {
    match pref {
        ButtonSlotWidth::TwoKey => ResolvedSlotWidth::Two,
        ButtonSlotWidth::ThreeKey => ResolvedSlotWidth::Three,
        ButtonSlotWidth::FourKey => ResolvedSlotWidth::Four,
        ButtonSlotWidth::Auto => match layout.default_width(slot) {
            Some(w) => w,
            None => ResolvedSlotWidth::Two,
        },
    }
}

/// 校验手台键范围 `(start_key, end_key)` 是否在 `0..=15` 内
pub const fn normalize_key_range(range: (u8, u8)) -> Option<(u8, u8)> {
    let (start, end) = range;
    if (start as usize) < SLIDER_KEY_COUNT && (end as usize) < SLIDER_KEY_COUNT && start <= end {
        Some((start, end))
    } else {
        None
    }
}

/// 展开 31 灯珠单元索引 (`2*k` 为键位灯 `2*k + 1` 为键间分隔灯)
pub fn slider_led_units(start_key: u8, end_key: u8) -> Vec<usize> {
    let Some((start, end)) = normalize_key_range((start_key, end_key)) else {
        return Vec::new();
    };
    let mut units = Vec::with_capacity(((end - start) as usize) * 2 + 1);
    for key in start..=end {
        units.push((key as usize) * 2);
        if key < end {
            units.push((key as usize) * 2 + 1);
        }
    }
    units
}
