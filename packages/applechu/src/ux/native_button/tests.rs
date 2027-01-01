use super::color::{
    normalize_key_range, resolve_width, slider_led_units, ButtonColor, ButtonSlotWidth, LayoutMode,
    ResolvedSlotWidth,
};
use super::srd::{
    sr_rgba, CAST_BOX_B_BG, CAST_BOX_G_BG, CAST_BOX_G_TXT, CAST_BOX_R_BG, CAST_BOX_R_TXT_0,
    CAST_BOX_R_TXT_1, CAST_BOX_Y_BG, CAST_BOX_Y_TXT, CAST_LOOP_VEC_MIDDLE_00,
    CAST_LOOP_VEC_MIDDLE_01, CAST_LOOP_VEC_SMALL, LED_ANIM_RGBX_GREEN, LED_ANIM_RGBX_RED,
    LED_ANIM_RGBX_YELLOW,
};

#[test]
fn yellow_green_red_profiles_cover_all_widths() {
    // 2 键黄底使用原生空白帧 46
    let y2 = ButtonColor::Yellow.visual_profile(ResolvedSlotWidth::Two);
    assert_eq!(y2.box_frame, 46);
    assert_eq!(y2.show_bg_cast, CAST_BOX_Y_BG);
    assert_eq!(y2.override_bg_width, None);
    assert_eq!(y2.hide_box_casts[0], CAST_BOX_Y_TXT);
    assert_eq!(y2.led_color_anim, LED_ANIM_RGBX_YELLOW);

    // 3 键黄底使用 3 键空白帧 1 并缩放至 238px 与染色特效
    let y3 = ButtonColor::Yellow.visual_profile(ResolvedSlotWidth::Three);
    assert_eq!(y3.box_frame, 1);
    assert_eq!(y3.show_bg_cast, CAST_BOX_Y_BG);
    assert_eq!(y3.override_bg_width, Some(238.0));
    assert_eq!(y3.hide_box_casts[0], CAST_BOX_Y_TXT);
    assert!(y3.eff_override.is_some());
    assert_eq!(
        y3.loop_color_override,
        Some((CAST_LOOP_VEC_MIDDLE_00, sr_rgba(255, 255, 0, 255)))
    );
    assert_eq!(y3.led_color_anim, LED_ANIM_RGBX_YELLOW);

    // 4 键黄底使用原生帧 59 并隐藏烘焙文字
    let y4 = ButtonColor::Yellow.visual_profile(ResolvedSlotWidth::Four);
    assert_eq!(y4.box_frame, 59);
    assert_eq!(y4.override_bg_width, None);
    assert_eq!(y4.hide_box_casts[0], CAST_BOX_Y_TXT);

    // 3 键绿底使用原生 MoveLeft 帧 6 并隐藏蓝底与绿字
    let g3 = ButtonColor::Green.visual_profile(ResolvedSlotWidth::Three);
    assert_eq!(g3.box_frame, 6);
    assert_eq!(g3.show_bg_cast, CAST_BOX_G_BG);
    assert_eq!(g3.override_bg_width, None);
    assert_eq!(g3.hide_box_casts, [CAST_BOX_G_TXT, CAST_BOX_B_BG, 0]);
    assert_eq!(g3.led_color_anim, LED_ANIM_RGBX_GREEN);

    // 2 键绿底缩放 C_device_G_BG 至 158px 并染色特效
    let g2 = ButtonColor::Green.visual_profile(ResolvedSlotWidth::Two);
    assert_eq!(g2.box_frame, 0);
    assert_eq!(g2.override_bg_width, Some(158.0));
    assert!(g2.eff_override.is_some());
    assert_eq!(
        g2.loop_color_override,
        Some((CAST_LOOP_VEC_SMALL, sr_rgba(0, 255, 0, 255)))
    );

    // 4 键绿底使用 4 键空白帧 2 并缩放 C_device_G_BG 至 318px
    let g4 = ButtonColor::Green.visual_profile(ResolvedSlotWidth::Four);
    assert_eq!(g4.box_frame, 2);
    assert_eq!(g4.show_bg_cast, CAST_BOX_G_BG);
    assert_eq!(g4.override_bg_width, Some(318.0));
    assert!(g4.eff_override.is_some());
    assert_eq!(
        g4.loop_color_override,
        Some((CAST_LOOP_VEC_MIDDLE_01, sr_rgba(0, 255, 0, 255)))
    );

    // 2 键红底使用原生 NextRight02 帧 50 并隐藏红字 Cast
    let r2 = ButtonColor::Red.visual_profile(ResolvedSlotWidth::Two);
    assert_eq!(r2.box_frame, 50);
    assert_eq!(r2.show_bg_cast, CAST_BOX_R_BG);
    assert_eq!(r2.override_bg_width, None);
    assert_eq!(r2.hide_box_casts, [CAST_BOX_R_TXT_0, CAST_BOX_R_TXT_1, 0]);
    assert_eq!(r2.led_color_anim, LED_ANIM_RGBX_RED);

    // 3 键红底使用 3 键空白帧 1 并缩放至 238px 与染色特效
    let r3 = ButtonColor::Red.visual_profile(ResolvedSlotWidth::Three);
    assert_eq!(r3.box_frame, 1);
    assert_eq!(r3.show_bg_cast, CAST_BOX_R_BG);
    assert_eq!(r3.override_bg_width, Some(238.0));
    assert_eq!(r3.hide_box_casts, [CAST_BOX_R_TXT_0, CAST_BOX_R_TXT_1, 0]);
    assert!(r3.eff_override.is_some());
    assert_eq!(
        r3.loop_color_override,
        Some((CAST_LOOP_VEC_MIDDLE_00, sr_rgba(255, 0, 0, 255)))
    );

    // 4 键红底使用原生 Decide 帧 5
    let r4 = ButtonColor::Red.visual_profile(ResolvedSlotWidth::Four);
    assert_eq!(r4.box_frame, 5);
    assert_eq!(r4.override_bg_width, None);
}

#[test]
fn layout_modes_resolve_slots_and_key_ranges() {
    assert_eq!(LayoutMode::from_slot_count(8), LayoutMode::Eight);
    assert_eq!(LayoutMode::from_slot_count(7), LayoutMode::Seven);
    assert_eq!(LayoutMode::from_slot_count(6), LayoutMode::Six);

    // 8 槽布局 (MusicResult) 槽位 0 对应键 0..=1
    assert_eq!(LayoutMode::Eight.default_key_range(0), Some((0, 1)));
    assert_eq!(LayoutMode::Eight.default_key_range(7), Some((14, 15)));
    assert_eq!(LayoutMode::Eight.default_key_range(8), None);
    assert_eq!(
        resolve_width(ButtonSlotWidth::Auto, LayoutMode::Eight, 0),
        ResolvedSlotWidth::Two
    );

    // 6 槽布局 (SelectMusic): 0/1 为 3 键 2 为 4 键 3..5 为 2 键
    assert_eq!(LayoutMode::Six.default_key_range(0), Some((0, 2)));
    assert_eq!(LayoutMode::Six.default_key_range(2), Some((6, 9)));
    assert_eq!(LayoutMode::Six.default_key_range(5), Some((14, 15)));
    assert_eq!(
        resolve_width(ButtonSlotWidth::Auto, LayoutMode::Six, 0),
        ResolvedSlotWidth::Three
    );
    assert_eq!(
        resolve_width(ButtonSlotWidth::Auto, LayoutMode::Six, 2),
        ResolvedSlotWidth::Four
    );
}

#[test]
fn slider_led_units_include_keys_and_interior_dividers() {
    assert_eq!(slider_led_units(0, 1), vec![0, 1, 2]);
    assert_eq!(slider_led_units(6, 9), vec![12, 13, 14, 15, 16, 17, 18]);
    assert_eq!(slider_led_units(14, 15), vec![28, 29, 30]);
    assert!(slider_led_units(5, 3).is_empty());
    assert!(normalize_key_range((0, 16)).is_none());
}

#[test]
fn sr_rgba_packing_matches_surfride_tracks() {
    assert_eq!(sr_rgba(255, 0, 0, 255), 0xFFFF_0000);
    assert_eq!(sr_rgba(0, 255, 0, 255), 0xFF00_FF00);
    assert_eq!(sr_rgba(255, 255, 0, 255), 0xFFFF_FF00);
    assert_eq!(sr_rgba(45, 32, 0, 255), 0xFF2D_2000);
    assert_eq!(sr_rgba(255, 255, 255, 255), 0xFFFF_FFFF);
}
