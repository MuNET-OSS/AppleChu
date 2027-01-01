use super::color::{
    normalize_key_range, resolve_width, slider_led_units, ButtonColor, ButtonSlotWidth, LayoutMode,
    ResolvedSlotWidth,
};
use super::discover::discover_in_memory;
use super::srd::{
    sr_rgba, CAST_BOX_B_BG, CAST_BOX_G_BG, CAST_BOX_G_TXT, CAST_BOX_R_BG, CAST_BOX_R_TXT_0,
    CAST_BOX_R_TXT_1, CAST_BOX_Y_BG, CAST_BOX_Y_TXT, CAST_LOOP_VEC_SMALL, LED_ANIM_RGBX_GREEN,
    LED_ANIM_RGBX_RED, LED_ANIM_RGBX_YELLOW,
};
use crate::gameplay::state_machine::GameImage;
use crate::util::memory::PatchMemory;

#[test]
fn yellow_green_red_profiles_cover_all_widths() {
    // 2 键黄底使用原生空白帧 46
    let y2 = ButtonColor::Yellow.visual_profile(ResolvedSlotWidth::Two);
    assert_eq!(y2.box_frame, 46);
    assert_eq!(y2.show_bg_cast, CAST_BOX_Y_BG);
    assert_eq!(y2.override_bg_width, None);
    assert_eq!(y2.hide_box_casts[0], CAST_BOX_Y_TXT);
    assert_eq!(y2.led_color_anim, LED_ANIM_RGBX_YELLOW);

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

    // 2 键红底使用原生 NextRight02 帧 50 并隐藏红字 Cast
    let r2 = ButtonColor::Red.visual_profile(ResolvedSlotWidth::Two);
    assert_eq!(r2.box_frame, 50);
    assert_eq!(r2.show_bg_cast, CAST_BOX_R_BG);
    assert_eq!(r2.override_bg_width, None);
    assert_eq!(r2.hide_box_casts, [CAST_BOX_R_TXT_0, CAST_BOX_R_TXT_1, 0]);
    assert_eq!(r2.led_color_anim, LED_ANIM_RGBX_RED);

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

struct ImagePatchMemory<'a> {
    image: &'a GameImage,
}

impl PatchMemory for ImagePatchMemory<'_> {
    fn game_base(&self) -> usize {
        self.image.game_base()
    }

    fn game_size(&self) -> u32 {
        self.image.image().len() as u32
    }

    fn aob_scan(&self, start: usize, size: u32, pat: &[u8], mask: &str) -> usize {
        let base = self.image.game_base();
        let bytes = self.image.image();
        let Some(off) = start.checked_sub(base) else {
            return 0;
        };
        let end = off.saturating_add(size as usize).min(bytes.len());
        if pat.is_empty() || off + pat.len() > end {
            return 0;
        }
        let mask_bytes = mask.as_bytes();
        for pos in off..=(end - pat.len()) {
            let mut matched = true;
            for i in 0..pat.len() {
                if mask_bytes.get(i) == Some(&b'x') && bytes[pos + i] != pat[i] {
                    matched = false;
                    break;
                }
            }
            if matched {
                return base + pos;
            }
        }
        0
    }

    fn mem_read(&self, addr: usize, buf: &mut [u8]) -> bool {
        let Some(off) = addr.checked_sub(self.image.game_base()) else {
            return false;
        };
        let bytes = self.image.image();
        if off + buf.len() > bytes.len() {
            return false;
        }
        buf.copy_from_slice(&bytes[off..off + buf.len()]);
        true
    }

    fn mem_write(&self, _addr: usize, _data: &[u8]) -> bool {
        false
    }

    fn log_info(&self, _message: &str) {}
    fn log_warn(&self, _message: &str) {}
}

fn load_local_pe(path: &str) -> Option<GameImage> {
    let pe = std::fs::read(path).ok()?;
    let pe_off = u32::from_le_bytes(pe[0x3C..0x40].try_into().unwrap()) as usize;
    let num_sec = u16::from_le_bytes(pe[pe_off + 6..pe_off + 8].try_into().unwrap()) as usize;
    let opt_sz = u16::from_le_bytes(pe[pe_off + 20..pe_off + 22].try_into().unwrap()) as usize;
    let img_base = u32::from_le_bytes(pe[pe_off + 52..pe_off + 56].try_into().unwrap()) as usize;
    let img_size = u32::from_le_bytes(pe[pe_off + 80..pe_off + 84].try_into().unwrap()) as usize;
    let sec_off = pe_off + 24 + opt_sz;

    let mut mapped = vec![0u8; img_size];
    let mut text_va = 0usize;
    let mut text_sz = 0usize;
    for i in 0..num_sec {
        let o = sec_off + i * 40;
        let name = &pe[o..o + 8];
        let vsz = u32::from_le_bytes(pe[o + 8..o + 12].try_into().unwrap()) as usize;
        let va = u32::from_le_bytes(pe[o + 12..o + 16].try_into().unwrap()) as usize;
        let rsz = u32::from_le_bytes(pe[o + 16..o + 20].try_into().unwrap()) as usize;
        let ra = u32::from_le_bytes(pe[o + 20..o + 24].try_into().unwrap()) as usize;
        let copy_len = rsz
            .min(img_size.saturating_sub(va))
            .min(pe.len().saturating_sub(ra));
        mapped[va..va + copy_len].copy_from_slice(&pe[ra..ra + copy_len]);
        if name.starts_with(b".text") {
            text_va = img_base + va;
            text_sz = vsz.max(rsz);
        }
    }
    Some(GameImage::from_parts(mapped, img_base, text_va, text_sz))
}

#[test]
fn discover_against_local_chusan_250_if_present() {
    let Some(image) = load_local_pe(r"D:\HDD\SDHD250applechu\bin\chusanApp.exe") else {
        return;
    };
    let mem = ImagePatchMemory { image: &image };
    let syms = discover_in_memory(&mem, &image).expect("discovery must succeed on 2.50 sample");

    assert_eq!(syms.impl_update, 0x00B4_CAF0);
    assert_eq!(syms.impl_reset, 0x00B4_DCC0);
    assert_eq!(syms.impl_set_button_set, 0x00B4_DFE0);
    assert_eq!(syms.impl_hide, 0x00B4_F3D0);
    assert!(syms.impl_hide_has_arg);
    assert_eq!(syms.impl_get_triggered_button, 0x00B4_D0B0);
    assert_eq!(syms.sr_player_off, 0x08);
    assert_eq!(syms.anim_queue_off, 0x188);
    assert_eq!(syms.set_id_off, 0x1A0);
    assert_eq!(syms.box_layer_base, 0x0104_0000);
    assert_eq!(syms.eff_layer_base, 0x0105_0000);
    assert_eq!(syms.loop_layer_base, 0x0106_0000);
    assert_eq!(syms.box_ref_ids[0], 0x0101_0004);
    assert_eq!(syms.eff_ref_ids[0], 0x0101_0015);
    assert_eq!(syms.loop_ref_ids[0], 0x0101_0026);
    assert_eq!(syms.in_anim_ids[0], 0x0101_1400);
    assert_eq!(syms.out_anim_ids[0], 0x0101_1800);
    assert_eq!(syms.mate_garden_ref_ids.map(|a| a[0]), Some(0x041D_0000));
    assert_eq!(syms.mate_garden_ref_ids.map(|a| a[7]), Some(0x0424_0000));
    assert_eq!(syms.get_button_set_slot_count, 0x0113_41E0);
    assert_eq!(syms.anim_queue_is_busy, 0x00C5_8EE0);
    assert_eq!(syms.sr_is_ready, 0x00BA_68D0);
    assert_eq!(syms.sr_set_layer_visible, 0x00BA_7AE0);
    assert_eq!(syms.sr_set_cast_visible, 0x00BA_7A40);
    assert_eq!(syms.sr_set_cast_color, 0x00BA_7CE0);
    assert_eq!(syms.sr_set_cast_crop, 0x00BA_7860);
    assert_eq!(syms.sr_set_cast_position, 0x00BA_8720);
    assert_eq!(syms.sr_get_cast_size, 0x00BA_5E00);
    assert_eq!(syms.sr_set_cast_text, 0x00BA_8110);
    assert_eq!(syms.sr_set_anim_frame, 0x00BA_6F00);
    assert_eq!(syms.sr_play_anim, 0x00BA_6C80);
    assert_eq!(syms.sr_play_loop_anim, 0x00BA_7400);
    assert_eq!(syms.sr_stop_anim, 0x00BA_8850);
    assert_eq!(syms.sr_reset_anim, 0x00BA_6D60);
    assert_eq!(syms.sr_stop_all_anims, 0x00BA_87D0);
    assert_eq!(syms.sr_is_anim_playing, 0x00BA_6AD0);
    assert_eq!(syms.sr_get_anim_frame, 0x00BA_5EC0);
    assert_eq!(syms.sr_seek_anim_frame, 0x00BA_7900);
    assert_eq!(syms.sr_play_track, 0x00BA_7460);
    assert_eq!(syms.sr_stop_track, 0x00BA_89A0);
    assert_eq!(syms.cast_scale_off, 0x74);
    let fp = syms
        .text_font_param
        .expect("FontParamData offsets must be discovered on 2.50");
    assert_eq!(fp.font_param_off, 0x2F4);
    assert_eq!(fp.shadow_x_off, 0x0C);
    assert_eq!(fp.shadow_y_off, 0x10);
    assert_eq!(fp.shadow_color_off, 0x38);
    assert_eq!(syms.input_mgr_ptr_va, 0x01CA_0C90);
    assert_eq!(syms.slider_ctrl_off, 0x90);
    assert_eq!(syms.slider_is_triggered, 0x00A9_2EA0);
    assert_eq!(syms.slider_is_held, 0x00A9_3040);
    assert_eq!(syms.led_mgr_ptr_va, 0x01CB_96A8);
    assert_eq!(syms.slider_led_obj_off, 0x04);
    assert_eq!(syms.slider_led_impl_off, 0x08);
    assert_eq!(syms.slider_led_sr_off, 0x58);
    assert_eq!(syms.slider_led_ref_ids[0], 0x0101_0005);
    assert_eq!(syms.slider_led_ref_ids[30], 0x0101_0032);
}

#[test]
#[ignore = "需要本地多版本 chusanApp.exe 样本"]
fn discover_against_local_multi_version_samples() {
    let samples = [
        (
            "sun",
            r"D:\Work\Chusan old\chusanApp sun.exe",
            0x0103_0000u32,
            false,
        ),
        (
            "lmn",
            r"D:\Work\Chusan old\chusanApp lmn.exe",
            0x0103_0000u32,
            false,
        ),
        (
            "250",
            r"D:\HDD\SDHD250applechu\bin\chusanApp.exe",
            0x0104_0000u32,
            true,
        ),
        (
            "xvx",
            r"D:\Work\Chusan old\chusanApp xvx.exe",
            0x0103_0000u32,
            true,
        ),
    ];
    for (label, path, expected_box_layer, expected_hide_has_arg) in samples {
        let image = load_local_pe(path).unwrap_or_else(|| panic!("missing sample {label}: {path}"));
        let mem = ImagePatchMemory { image: &image };
        let syms = discover_in_memory(&mem, &image)
            .unwrap_or_else(|e| panic!("discovery failed on {label}: {e}"));
        assert_eq!(
            syms.impl_hide_has_arg, expected_hide_has_arg,
            "{label} impl_hide_has_arg"
        );
        assert_eq!(syms.sr_player_off, 0x08, "{label} sr_player_off");
        assert_eq!(syms.anim_queue_off, 0x188, "{label} anim_queue_off");
        assert_eq!(syms.set_id_off, 0x1A0, "{label} set_id_off");
        assert_eq!(
            syms.box_layer_base, expected_box_layer,
            "{label} box_layer_base"
        );
        assert_eq!(
            syms.eff_layer_base,
            expected_box_layer + 0x0001_0000,
            "{label} eff_layer_base"
        );
        assert_eq!(
            syms.loop_layer_base,
            expected_box_layer + 0x0002_0000,
            "{label} loop_layer_base"
        );
        assert_eq!(syms.cast_scale_off, 0x74, "{label} cast_scale_off");
        assert_eq!(syms.slider_ctrl_off, 0x90, "{label} slider_ctrl_off");
        assert_eq!(syms.box_ref_ids[0], 0x0101_0004, "{label} box_ref_ids[0]");
        assert_eq!(syms.eff_ref_ids[0], 0x0101_0015, "{label} eff_ref_ids[0]");
        assert_eq!(syms.loop_ref_ids[0], 0x0101_0026, "{label} loop_ref_ids[0]");
        assert_eq!(syms.in_anim_ids[0], 0x0101_1400, "{label} in_anim_ids[0]");
        assert_eq!(syms.out_anim_ids[0], 0x0101_1800, "{label} out_anim_ids[0]");
        assert_eq!(
            syms.slider_led_ref_ids[0], 0x0101_0005,
            "{label} slider_led_ref_ids[0]"
        );
        let fp = syms
            .text_font_param
            .unwrap_or_else(|| panic!("{label}: FontParamData missing"));
        assert_eq!(fp.font_param_off, 0x2F4, "{label} font_param_off");
        assert_eq!(fp.shadow_x_off, 0x0C, "{label} shadow_x_off");
        assert_eq!(fp.shadow_y_off, 0x10, "{label} shadow_y_off");
        assert_eq!(fp.shadow_color_off, 0x38, "{label} shadow_color_off");
        eprintln!(
            "[{label}] OK: layers=0x{:08X}/0x{:08X}/0x{:08X} setButtonSet=0x{:08X} hide=0x{:08X} trig=0x{:08X} update=0x{:08X} reset=0x{:08X} setText=0x{:08X} setVis=0x{:08X} setPos=0x{:08X}",
            syms.box_layer_base,
            syms.eff_layer_base,
            syms.loop_layer_base,
            syms.impl_set_button_set,
            syms.impl_hide,
            syms.impl_get_triggered_button,
            syms.impl_update,
            syms.impl_reset,
            syms.sr_set_cast_text,
            syms.sr_set_cast_visible,
            syms.sr_set_cast_position,
        );
    }
}
