#![cfg(windows)]

use std::collections::HashMap;
use std::time::{Duration, Instant};

use applechu_config_gui::theme;
use egui::{Color32, Pos2, ViewportBuilder, ViewportCommand, ViewportId, ViewportInfo};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{
    GetDC, ReleaseDC, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::windows::{Color as WinColor, WindowExtWindows};
use winit::window::{Theme as WinitTheme, Window, WindowId};

use crate::{app, fonts, platform};

#[derive(Debug)]
enum UserEvent {
    Repaint,
    WakeAt(Instant),
    Undock,
    Dock(usize),
    ForceClose,
}

// (a * b + 127) / 255 无除法整数恒等式
#[inline(always)]
fn mul_div255(a: u32, b: u32) -> u32 {
    let t = a * b + 128;
    (t + (t >> 8)) >> 8
}

#[inline(always)]
fn color32_to_bgra(c: Color32) -> u32 {
    0xFF00_0000 | (u32::from(c.r()) << 16) | (u32::from(c.g()) << 8) | u32::from(c.b())
}

#[inline(always)]
fn blend_over_bgra(dst: u32, sr: u32, sg: u32, sb: u32, sa: u32) -> u32 {
    if sa == 255 {
        return 0xFF00_0000 | (sr << 16) | (sg << 8) | sb;
    }
    if (sr | sg | sb | sa) == 0 {
        return dst;
    }
    let inv_a = 255 - sa;
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;
    let r = (sr + mul_div255(dr, inv_a)).min(255);
    let g = (sg + mul_div255(dg, inv_a)).min(255);
    let b = (sb + mul_div255(db, inv_a)).min(255);
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

struct SwTexture {
    width: usize,
    height: usize,
    pixels: Vec<Color32>,
}

impl SwTexture {
    #[inline]
    fn sample_bilinear(&self, u: f32, v: f32) -> Color32 {
        if self.width == 0 || self.height == 0 {
            return Color32::WHITE;
        }
        let max_x = (self.width - 1) as i32;
        let max_y = (self.height - 1) as i32;
        let fx = (u * self.width as f32 - 0.5).clamp(0.0, max_x as f32);
        let fy = (v * self.height as f32 - 0.5).clamp(0.0, max_y as f32);

        let x0 = fx.floor() as i32;
        let y0 = fy.floor() as i32;
        let x1 = (x0 + 1).min(max_x);
        let y1 = (y0 + 1).min(max_y);

        let tx = ((fx - x0 as f32) * 256.0 + 0.5) as u32;
        let ty = ((fy - y0 as f32) * 256.0 + 0.5) as u32;

        if tx == 0 && ty == 0 {
            return self.pixels[y0 as usize * self.width + x0 as usize];
        }

        let c00 = self.pixels[y0 as usize * self.width + x0 as usize];
        let c10 = self.pixels[y0 as usize * self.width + x1 as usize];
        let c01 = self.pixels[y1 as usize * self.width + x0 as usize];
        let c11 = self.pixels[y1 as usize * self.width + x1 as usize];

        let wx0 = 256 - tx;
        let wy0 = 256 - ty;
        let w00 = wx0 * wy0;
        let w10 = tx * wy0;
        let w01 = wx0 * ty;
        let w11 = tx * ty;

        let r = (u32::from(c00.r()) * w00
            + u32::from(c10.r()) * w10
            + u32::from(c01.r()) * w01
            + u32::from(c11.r()) * w11
            + 32768)
            >> 16;
        let g = (u32::from(c00.g()) * w00
            + u32::from(c10.g()) * w10
            + u32::from(c01.g()) * w01
            + u32::from(c11.g()) * w11
            + 32768)
            >> 16;
        let b = (u32::from(c00.b()) * w00
            + u32::from(c10.b()) * w10
            + u32::from(c01.b()) * w01
            + u32::from(c11.b()) * w11
            + 32768)
            >> 16;
        let a = (u32::from(c00.a()) * w00
            + u32::from(c10.a()) * w10
            + u32::from(c01.a()) * w01
            + u32::from(c11.a()) * w11
            + 32768)
            >> 16;

        Color32::from_rgba_premultiplied(r as u8, g as u8, b as u8, a as u8)
    }
}

pub struct SoftwareRenderer {
    textures: HashMap<egui::TextureId, SwTexture>,
    framebuffer: Vec<u32>,
    width: usize,
    height: usize,
}

impl SoftwareRenderer {
    pub fn new() -> Self {
        Self {
            textures: HashMap::new(),
            framebuffer: Vec::new(),
            width: 0,
            height: 0,
        }
    }

    pub fn update_textures(&mut self, delta: &egui::TexturesDelta) {
        for (id, image_deltas) in &delta.set {
            for image_delta in image_deltas {
                let egui::ImageData::Color(image) = &image_delta.image;
                let [img_w, img_h] = image.size;
                if let Some([pos_x, pos_y]) = image_delta.pos {
                    if let Some(tex) = self.textures.get_mut(id) {
                        for row in 0..img_h {
                            let dst_y = pos_y + row;
                            if dst_y >= tex.height {
                                break;
                            }
                            let copy_w = img_w.min(tex.width.saturating_sub(pos_x));
                            let src_start = row * img_w;
                            let dst_start = dst_y * tex.width + pos_x;
                            tex.pixels[dst_start..dst_start + copy_w]
                                .copy_from_slice(&image.pixels[src_start..src_start + copy_w]);
                        }
                    }
                } else {
                    self.textures.insert(
                        *id,
                        SwTexture {
                            width: img_w,
                            height: img_h,
                            pixels: image.pixels.clone(),
                        },
                    );
                }
            }
        }

        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    pub fn render(
        &mut self,
        width: usize,
        height: usize,
        pixels_per_point: f32,
        clear_color: Color32,
        primitives: &[egui::ClippedPrimitive],
    ) {
        if width == 0 || height == 0 {
            return;
        }
        self.width = width;
        self.height = height;
        let len = width * height;
        if self.framebuffer.len() != len {
            self.framebuffer.resize(len, 0);
        }
        self.framebuffer.fill(color32_to_bgra(clear_color));

        for egui::ClippedPrimitive {
            clip_rect,
            primitive,
        } in primitives
        {
            let egui::epaint::Primitive::Mesh(mesh) = primitive else {
                continue;
            };
            if mesh.indices.len() < 3 || mesh.vertices.is_empty() {
                continue;
            }
            let clip_min_x = (clip_rect.min.x * pixels_per_point).floor().max(0.0) as i32;
            let clip_min_y = (clip_rect.min.y * pixels_per_point).floor().max(0.0) as i32;
            let clip_max_x = (clip_rect.max.x * pixels_per_point)
                .ceil()
                .min(width as f32) as i32;
            let clip_max_y = (clip_rect.max.y * pixels_per_point)
                .ceil()
                .min(height as f32) as i32;
            if clip_min_x >= clip_max_x || clip_min_y >= clip_max_y {
                continue;
            }
            let clip = [clip_min_x, clip_min_y, clip_max_x, clip_max_y];
            let tex = self.textures.get(&mesh.texture_id);

            let indices = &mesh.indices;
            let verts = &mesh.vertices;
            let fb = &mut self.framebuffer;
            let fb_width = self.width;
            let mut idx = 0;
            while idx + 2 < indices.len() {
                if idx + 5 < indices.len() {
                    if let Some(quad) =
                        try_extract_aligned_quad(verts, &indices[idx..idx + 6], pixels_per_point)
                    {
                        draw_aligned_quad(fb, fb_width, quad, tex, clip);
                        idx += 6;
                        continue;
                    }
                }
                let i0 = indices[idx] as usize;
                let i1 = indices[idx + 1] as usize;
                let i2 = indices[idx + 2] as usize;
                if i0 < verts.len() && i1 < verts.len() && i2 < verts.len() {
                    draw_triangle(
                        fb,
                        fb_width,
                        verts[i0],
                        verts[i1],
                        verts[i2],
                        pixels_per_point,
                        tex,
                        clip,
                    );
                }
                idx += 3;
            }
        }
    }

    pub fn present_to_hwnd(&self, hwnd: HWND) {
        if hwnd.is_null() || self.width == 0 || self.height == 0 || self.framebuffer.is_empty() {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: self.width as i32,
                // 负高度表示自顶向下 DIB
                biHeight: -(self.height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [unsafe { std::mem::zeroed() }],
        };
        // SAFETY: hwnd 有效且 framebuffer 与 bmi 尺寸匹配
        unsafe {
            let hdc = GetDC(hwnd);
            if !hdc.is_null() {
                StretchDIBits(
                    hdc,
                    0,
                    0,
                    self.width as i32,
                    self.height as i32,
                    0,
                    0,
                    self.width as i32,
                    self.height as i32,
                    self.framebuffer.as_ptr().cast(),
                    &bmi,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                ReleaseDC(hwnd, hdc);
            }
        }
    }
}

fn draw_aligned_quad(
    framebuffer: &mut [u32],
    fb_width: usize,
    quad: AlignedQuad,
    tex: Option<&SwTexture>,
    clip: [i32; 4],
) {
    let x0 = ((quad.min_x - 0.5).ceil() as i32).max(clip[0]);
    let y0 = ((quad.min_y - 0.5).ceil() as i32).max(clip[1]);
    let x1 = ((quad.max_x - 0.5).ceil() as i32).min(clip[2]);
    let y1 = ((quad.max_y - 0.5).ceil() as i32).min(clip[3]);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let vr = u32::from(quad.color.r());
    let vg = u32::from(quad.color.g());
    let vb = u32::from(quad.color.b());
    let va = u32::from(quad.color.a());

    if !quad.textured || tex.is_none() {
        if va == 255 {
            let bgra = color32_to_bgra(quad.color);
            for y in y0 as usize..y1 as usize {
                let row = y * fb_width;
                framebuffer[row + x0 as usize..row + x1 as usize].fill(bgra);
            }
        } else if (vr | vg | vb | va) != 0 {
            for y in y0 as usize..y1 as usize {
                let row = y * fb_width;
                for px in &mut framebuffer[row + x0 as usize..row + x1 as usize] {
                    *px = blend_over_bgra(*px, vr, vg, vb, va);
                }
            }
        }
        return;
    }

    let tex = tex.unwrap();
    let inv_w = 1.0 / (quad.max_x - quad.min_x).max(1e-6);
    let inv_h = 1.0 / (quad.max_y - quad.min_y).max(1e-6);
    let du = (quad.u1 - quad.u0) * inv_w;
    let dv = (quad.v1 - quad.v0) * inv_h;

    for y in y0..y1 {
        let v = quad.v0 + (y as f32 + 0.5 - quad.min_y) * dv;
        let row = y as usize * fb_width;
        let mut u = quad.u0 + (x0 as f32 + 0.5 - quad.min_x) * du;
        for x in x0..x1 {
            let sample = tex.sample_bilinear(u, v);
            u += du;
            if sample == Color32::TRANSPARENT {
                continue;
            }
            let sr = mul_div255(vr, u32::from(sample.r()));
            let sg = mul_div255(vg, u32::from(sample.g()));
            let sb = mul_div255(vb, u32::from(sample.b()));
            let sa = mul_div255(va, u32::from(sample.a()));
            let slot = &mut framebuffer[row + x as usize];
            *slot = blend_over_bgra(*slot, sr, sg, sb, sa);
        }
    }
}

const SUBPIXEL_BITS: i32 = 4;
const SUBPIXEL_SCALE: f32 = (1 << SUBPIXEL_BITS) as f32;
const SUBPIXEL_STEP: i64 = 1 << SUBPIXEL_BITS;
const SUBPIXEL_HALF: i64 = SUBPIXEL_STEP / 2;

#[allow(clippy::too_many_arguments)]
fn draw_triangle(
    framebuffer: &mut [u32],
    fb_width: usize,
    v0: egui::epaint::Vertex,
    mut v1: egui::epaint::Vertex,
    mut v2: egui::epaint::Vertex,
    ppp: f32,
    tex: Option<&SwTexture>,
    clip: [i32; 4],
) {
    // 28.4 定点整数光栅化 防止共享边浮点舍入漏点
    let x0 = (v0.pos.x * ppp * SUBPIXEL_SCALE).round() as i64;
    let y0 = (v0.pos.y * ppp * SUBPIXEL_SCALE).round() as i64;
    let mut x1 = (v1.pos.x * ppp * SUBPIXEL_SCALE).round() as i64;
    let mut y1 = (v1.pos.y * ppp * SUBPIXEL_SCALE).round() as i64;
    let mut x2 = (v2.pos.x * ppp * SUBPIXEL_SCALE).round() as i64;
    let mut y2 = (v2.pos.y * ppp * SUBPIXEL_SCALE).round() as i64;

    let mut area = edge_i64(x0, y0, x1, y1, x2, y2);
    if area == 0 {
        return;
    }
    if area < 0 {
        std::mem::swap(&mut x1, &mut x2);
        std::mem::swap(&mut y1, &mut y2);
        std::mem::swap(&mut v1, &mut v2);
        area = -area;
    }

    let min_sx = x0.min(x1).min(x2);
    let max_sx = x0.max(x1).max(x2);
    let min_sy = y0.min(y1).min(y2);
    let max_sy = y0.max(y1).max(y2);

    let min_x = ((min_sx - SUBPIXEL_HALF + SUBPIXEL_STEP - 1).div_euclid(SUBPIXEL_STEP) as i32)
        .max(clip[0]);
    let min_y = ((min_sy - SUBPIXEL_HALF + SUBPIXEL_STEP - 1).div_euclid(SUBPIXEL_STEP) as i32)
        .max(clip[1]);
    let max_x = ((max_sx + SUBPIXEL_HALF).div_euclid(SUBPIXEL_STEP) as i32).min(clip[2]);
    let max_y = ((max_sy + SUBPIXEL_HALF).div_euclid(SUBPIXEL_STEP) as i32).min(clip[3]);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let inv_area = 1.0 / (area as f32);

    // 顶左规则 bias=-1 把严格 >0 归并到 >=0
    let bias0 = if is_top_left_i64(x1, y1, x2, y2) {
        0
    } else {
        -1
    };
    let bias1 = if is_top_left_i64(x2, y2, x0, y0) {
        0
    } else {
        -1
    };
    let bias2 = if is_top_left_i64(x0, y0, x1, y1) {
        0
    } else {
        -1
    };

    let dx0 = (y1 - y2) * SUBPIXEL_STEP;
    let dy0 = (x2 - x1) * SUBPIXEL_STEP;
    let dx1 = (y2 - y0) * SUBPIXEL_STEP;
    let dy1 = (x0 - x2) * SUBPIXEL_STEP;
    let dx2 = (y0 - y1) * SUBPIXEL_STEP;
    let dy2 = (x1 - x0) * SUBPIXEL_STEP;

    let start_sx = i64::from(min_x) * SUBPIXEL_STEP + SUBPIXEL_HALF;
    let start_sy = i64::from(min_y) * SUBPIXEL_STEP + SUBPIXEL_HALF;
    let mut w0_row = edge_i64(x1, y1, x2, y2, start_sx, start_sy);
    let mut w1_row = edge_i64(x2, y2, x0, y0, start_sx, start_sy);
    let mut w2_row = edge_i64(x0, y0, x1, y1, start_sx, start_sy);

    let untextured = is_solid_uv(v0.uv) && is_solid_uv(v1.uv) && is_solid_uv(v2.uv);
    let flat_color = v0.color == v1.color && v1.color == v2.color;

    if untextured && flat_color {
        let sr = u32::from(v0.color.r());
        let sg = u32::from(v0.color.g());
        let sb = u32::from(v0.color.b());
        let sa = u32::from(v0.color.a());
        if (sr | sg | sb | sa) == 0 {
            return;
        }
        for y in min_y..max_y {
            let mut w0 = w0_row;
            let mut w1 = w1_row;
            let mut w2 = w2_row;
            let row = y as usize * fb_width;
            for x in min_x..max_x {
                if ((w0 + bias0) | (w1 + bias1) | (w2 + bias2)) >= 0 {
                    let slot = &mut framebuffer[row + x as usize];
                    *slot = blend_over_bgra(*slot, sr, sg, sb, sa);
                }
                w0 += dx0;
                w1 += dx1;
                w2 += dx2;
            }
            w0_row += dy0;
            w1_row += dy1;
            w2_row += dy2;
        }
        return;
    }

    let c0 = [
        f32::from(v0.color.r()),
        f32::from(v0.color.g()),
        f32::from(v0.color.b()),
        f32::from(v0.color.a()),
    ];
    let c1 = [
        f32::from(v1.color.r()),
        f32::from(v1.color.g()),
        f32::from(v1.color.b()),
        f32::from(v1.color.a()),
    ];
    let c2 = [
        f32::from(v2.color.r()),
        f32::from(v2.color.g()),
        f32::from(v2.color.b()),
        f32::from(v2.color.a()),
    ];

    for y in min_y..max_y {
        let mut w0 = w0_row;
        let mut w1 = w1_row;
        let mut w2 = w2_row;
        let row = y as usize * fb_width;
        for x in min_x..max_x {
            if ((w0 + bias0) | (w1 + bias1) | (w2 + bias2)) >= 0 {
                let b0 = (w0 as f32) * inv_area;
                let b1 = (w1 as f32) * inv_area;
                let b2 = 1.0 - b0 - b1;

                let (mut sr, mut sg, mut sb, mut sa) = if flat_color {
                    (
                        u32::from(v0.color.r()),
                        u32::from(v0.color.g()),
                        u32::from(v0.color.b()),
                        u32::from(v0.color.a()),
                    )
                } else {
                    (
                        (b0 * c0[0] + b1 * c1[0] + b2 * c2[0]).clamp(0.0, 255.0) as u32,
                        (b0 * c0[1] + b1 * c1[1] + b2 * c2[1]).clamp(0.0, 255.0) as u32,
                        (b0 * c0[2] + b1 * c1[2] + b2 * c2[2]).clamp(0.0, 255.0) as u32,
                        (b0 * c0[3] + b1 * c1[3] + b2 * c2[3]).clamp(0.0, 255.0) as u32,
                    )
                };

                if !untextured {
                    if let Some(tex) = tex {
                        let u = b0 * v0.uv.x + b1 * v1.uv.x + b2 * v2.uv.x;
                        let v = b0 * v0.uv.y + b1 * v1.uv.y + b2 * v2.uv.y;
                        let sample = tex.sample_bilinear(u, v);
                        sr = mul_div255(sr, u32::from(sample.r()));
                        sg = mul_div255(sg, u32::from(sample.g()));
                        sb = mul_div255(sb, u32::from(sample.b()));
                        sa = mul_div255(sa, u32::from(sample.a()));
                    }
                }

                let slot = &mut framebuffer[row + x as usize];
                *slot = blend_over_bgra(*slot, sr, sg, sb, sa);
            }
            w0 += dx0;
            w1 += dx1;
            w2 += dx2;
        }
        w0_row += dy0;
        w1_row += dy1;
        w2_row += dy2;
    }
}

#[derive(Clone, Copy)]
struct AlignedQuad {
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    color: Color32,
    textured: bool,
}

fn try_extract_aligned_quad(
    verts: &[egui::epaint::Vertex],
    idx6: &[u32],
    ppp: f32,
) -> Option<AlignedQuad> {
    let mut unique = [0usize; 4];
    let mut count = 0usize;
    for &raw in idx6 {
        let i = raw as usize;
        if i >= verts.len() {
            return None;
        }
        if !unique[..count].contains(&i) {
            if count == 4 {
                return None;
            }
            unique[count] = i;
            count += 1;
        }
    }
    if count != 4 {
        return None;
    }

    let vs = [
        verts[unique[0]],
        verts[unique[1]],
        verts[unique[2]],
        verts[unique[3]],
    ];
    let color = vs[0].color;
    if vs[1].color != color || vs[2].color != color || vs[3].color != color {
        return None;
    }

    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for v in &vs {
        let x = v.pos.x * ppp;
        let y = v.pos.y * ppp;
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    if (max_x - min_x) <= 0.0 || (max_y - min_y) <= 0.0 {
        return None;
    }

    let mut corners = [None::<egui::epaint::Vertex>; 4];
    for v in vs {
        let x = v.pos.x * ppp;
        let y = v.pos.y * ppp;
        let right = if (x - min_x).abs() < 1e-3 {
            0
        } else if (x - max_x).abs() < 1e-3 {
            1
        } else {
            return None;
        };
        let bottom = if (y - min_y).abs() < 1e-3 {
            0
        } else if (y - max_y).abs() < 1e-3 {
            2
        } else {
            return None;
        };
        let slot = right | bottom;
        if corners[slot].is_some() {
            return None;
        }
        corners[slot] = Some(v);
    }

    let tl = corners[0]?;
    let tr = corners[1]?;
    let bl = corners[2]?;
    let br = corners[3]?;

    let untextured =
        is_solid_uv(tl.uv) && is_solid_uv(tr.uv) && is_solid_uv(bl.uv) && is_solid_uv(br.uv);
    if !untextured {
        let axis_aligned_uv = (tl.uv.x - bl.uv.x).abs() < 1e-5
            && (tr.uv.x - br.uv.x).abs() < 1e-5
            && (tl.uv.y - tr.uv.y).abs() < 1e-5
            && (bl.uv.y - br.uv.y).abs() < 1e-5;
        if !axis_aligned_uv {
            return None;
        }
    }

    Some(AlignedQuad {
        min_x,
        min_y,
        max_x,
        max_y,
        u0: tl.uv.x,
        v0: tl.uv.y,
        u1: br.uv.x,
        v1: br.uv.y,
        color,
        textured: !untextured,
    })
}

#[inline(always)]
fn is_solid_uv(uv: Pos2) -> bool {
    uv.x == 0.0 && uv.y == 0.0
}

#[inline(always)]
fn edge_i64(ax: i64, ay: i64, bx: i64, by: i64, cx: i64, cy: i64) -> i64 {
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}

#[inline(always)]
fn is_top_left_i64(ax: i64, ay: i64, bx: i64, by: i64) -> bool {
    by < ay || (by == ay && bx > ax)
}

fn hwnd_of(window: &Window) -> HWND {
    match window.window_handle() {
        Ok(handle) => match handle.as_raw() {
            RawWindowHandle::Win32(win32) => win32.hwnd.get() as HWND,
            _ => std::ptr::null_mut(),
        },
        Err(_) => std::ptr::null_mut(),
    }
}

struct SoftwareAppRunner {
    viewport_builder: ViewportBuilder,
    embed_parent: Option<usize>,
    is_docked: bool,
    force_close: bool,
    last_titlebar_style: Option<(bool, Color32)>,
    launch: Option<app::LaunchTarget>,
    egui_ctx: egui::Context,
    window: Option<Window>,
    egui_state: Option<egui_winit::State>,
    viewport_info: ViewportInfo,
    renderer: SoftwareRenderer,
    app: Option<app::ConfigApp>,
    repaint_deadline: Option<Instant>,
    close_requested: bool,
}

impl SoftwareAppRunner {
    fn sync_standalone_titlebar(&mut self) {
        if self.is_docked {
            return;
        }
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let pal = theme::palette();
        let key = (pal.dark, pal.page_bg);
        if self.last_titlebar_style == Some(key) {
            return;
        }
        self.last_titlebar_style = Some(key);
        window.set_theme(Some(if pal.dark {
            WinitTheme::Dark
        } else {
            WinitTheme::Light
        }));
        window.set_title_background_color(Some(WinColor::from_rgb(
            pal.page_bg.r(),
            pal.page_bg.g(),
            pal.page_bg.b(),
        )));
    }

    fn render_frame(&mut self, event_loop: &ActiveEventLoop) {
        self.sync_standalone_titlebar();

        let Some(window) = self.window.as_ref() else {
            return;
        };
        let Some(egui_state) = self.egui_state.as_mut() else {
            return;
        };
        let Some(app) = self.app.as_mut() else {
            return;
        };

        egui_winit::update_viewport_info(&mut self.viewport_info, &self.egui_ctx, window, false);
        let mut raw_input = egui_state.take_egui_input(window);
        raw_input
            .viewports
            .insert(ViewportId::ROOT, self.viewport_info.clone());
        self.viewport_info.events.clear();

        let full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            app.ui(ui);
        });

        egui_state.handle_platform_output(window, full_output.platform_output);

        let mut cancel_close = false;
        let mut has_close_cmd = false;
        let mut repaint_after = Duration::MAX;

        if let Some(vp_output) = full_output.viewport_output.get(&ViewportId::ROOT) {
            repaint_after = vp_output.repaint_delay;
            let mut forward_cmds = Vec::new();
            for cmd in &vp_output.commands {
                match cmd {
                    ViewportCommand::CancelClose => cancel_close = true,
                    ViewportCommand::Close => has_close_cmd = true,
                    // 嵌入态阻止 winit 覆写子窗口样式
                    ViewportCommand::Decorations(_)
                    | ViewportCommand::OuterPosition(_)
                    | ViewportCommand::InnerSize(_)
                    | ViewportCommand::SetTheme(_)
                        if self.is_docked => {}
                    other => forward_cmds.push(other.clone()),
                }
            }
            let mut actions = Vec::new();
            egui_winit::process_viewport_commands(
                &self.egui_ctx,
                &mut self.viewport_info,
                forward_cmds,
                window,
                &mut actions,
            );
        }

        if cancel_close {
            self.close_requested = false;
        } else if self.close_requested || has_close_cmd {
            event_loop.exit();
            return;
        }

        if repaint_after.is_zero() {
            self.repaint_deadline = None;
            window.request_redraw();
        } else if repaint_after < Duration::from_secs(3600) {
            self.repaint_deadline = Instant::now().checked_add(repaint_after);
        } else {
            self.repaint_deadline = None;
        }

        self.renderer.update_textures(&full_output.textures_delta);

        let size = window.inner_size();
        if size.width > 0 && size.height > 0 {
            let ppp = full_output.pixels_per_point;
            let primitives = self.egui_ctx.tessellate(full_output.shapes, ppp);
            self.renderer.render(
                size.width as usize,
                size.height as usize,
                ppp,
                theme::page_bg(),
                &primitives,
            );
            self.renderer.present_to_hwnd(hwnd_of(window));
        }
    }
}

impl ApplicationHandler<UserEvent> for SoftwareAppRunner {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let window =
            match egui_winit::create_window(&self.egui_ctx, event_loop, &self.viewport_builder) {
                Ok(w) => w,
                Err(err) => {
                    platform::show_error_dialog(crate::APP_TITLE, &format!("创建窗口失败：{err}"));
                    event_loop.exit();
                    return;
                }
            };

        fonts::install(&self.egui_ctx);
        theme::apply(&self.egui_ctx);

        let attached = platform::install_window_subclass(self.embed_parent);
        if attached && self.embed_parent.is_some() {
            window.set_visible(true);
        }

        let mut egui_state = egui_winit::State::new(
            self.egui_ctx.clone(),
            ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(4096),
        );
        egui_state.set_max_texture_side(4096);

        egui_winit::update_viewport_info(&mut self.viewport_info, &self.egui_ctx, &window, true);

        let theme_dirty = app::spawn_theme_file_watcher(self.egui_ctx.clone());
        let launch = self.launch.take().expect("LaunchTarget 仅初始化一次");
        self.app = Some(app::ConfigApp::new(
            launch,
            theme_dirty,
            self.embed_parent.is_some(),
        ));
        self.egui_state = Some(egui_state);
        window.request_redraw();
        self.window = Some(window);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Repaint => {
                self.repaint_deadline = None;
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            UserEvent::WakeAt(at) => {
                self.repaint_deadline = Some(match self.repaint_deadline {
                    Some(prev) => prev.min(at),
                    None => at,
                });
            }
            UserEvent::Undock => {
                let Some(window) = self.window.as_ref() else {
                    return;
                };
                if !self.is_docked {
                    window.set_minimized(false);
                    window.focus_window();
                    return;
                }
                let hwnd = hwnd_of(window);
                let scale = window.scale_factor();
                self.is_docked = false;
                self.last_titlebar_style = None;
                platform::detach_to_standalone(hwnd);
                window.set_decorations(true);
                window.set_resizable(true);
                window.set_skip_taskbar(false);
                window.set_visible(true);
                platform::place_undocked_window(hwnd, scale);
                self.sync_standalone_titlebar();
                if let Some(window) = self.window.as_ref() {
                    window.focus_window();
                    window.request_redraw();
                }
            }
            UserEvent::Dock(parent) => {
                let Some(window) = self.window.as_ref() else {
                    return;
                };
                let hwnd = hwnd_of(window);
                platform::prepare_for_dock(hwnd);
                window.set_skip_taskbar(true);
                window.set_decorations(false);
                if platform::dock_window(hwnd, parent) {
                    self.is_docked = true;
                    window.request_redraw();
                }
            }
            UserEvent::ForceClose => {
                self.force_close = true;
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        if window.id() != window_id {
            return;
        }

        match &event {
            WindowEvent::CloseRequested => {
                // 弹出态点关闭转交宿主回嵌
                if self.embed_parent.is_some()
                    && !self.is_docked
                    && !self.force_close
                    && platform::request_host_reembed()
                {
                    return;
                }
                self.close_requested = true;
                self.viewport_info.events.push(egui::ViewportEvent::Close);
                window.request_redraw();
                return;
            }
            WindowEvent::Destroyed => {
                event_loop.exit();
                return;
            }
            WindowEvent::RedrawRequested => {
                self.render_frame(event_loop);
                return;
            }
            _ => {}
        }

        let repaint = if let Some(egui_state) = self.egui_state.as_mut() {
            egui_state.on_window_event(window, &event).repaint
        } else {
            false
        };
        if repaint
            || matches!(
                event,
                WindowEvent::Resized(_)
                    | WindowEvent::ScaleFactorChanged { .. }
                    | WindowEvent::Occluded(false)
            )
        {
            window.request_redraw();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(deadline) = self.repaint_deadline {
            let now = Instant::now();
            if now >= deadline {
                self.repaint_deadline = None;
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

pub fn run(
    viewport_builder: ViewportBuilder,
    embed_parent: Option<usize>,
    launch: app::LaunchTarget,
) -> Result<(), String> {
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(|err| format!("初始化窗口事件循环失败：{err}"))?;

    let proxy = event_loop.create_proxy();
    let host_proxy = event_loop.create_proxy();
    platform::set_host_command_handler(Box::new(move |cmd| {
        let ev = match cmd {
            platform::HostWindowCommand::Undock => UserEvent::Undock,
            platform::HostWindowCommand::Dock(parent) => UserEvent::Dock(parent),
            platform::HostWindowCommand::ForceClose => UserEvent::ForceClose,
        };
        let _ = host_proxy.send_event(ev);
    }));

    let egui_ctx = egui::Context::default();
    egui_ctx.set_request_repaint_callback(move |info| {
        if info.delay.is_zero() {
            let _ = proxy.send_event(UserEvent::Repaint);
        } else if let Some(at) = Instant::now().checked_add(info.delay) {
            let _ = proxy.send_event(UserEvent::WakeAt(at));
        }
    });

    let mut runner = SoftwareAppRunner {
        viewport_builder,
        embed_parent,
        is_docked: embed_parent.is_some(),
        force_close: false,
        last_titlebar_style: None,
        launch: Some(launch),
        egui_ctx,
        window: None,
        egui_state: None,
        viewport_info: ViewportInfo::default(),
        renderer: SoftwareRenderer::new(),
        app: None,
        repaint_deadline: None,
        close_requested: false,
    };

    event_loop
        .run_app(&mut runner)
        .map_err(|err| format!("窗口事件循环异常退出：{err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mul_div255_matches_exact_integer_formula() {
        for a in 0..=255u32 {
            for b in 0..=255u32 {
                assert_eq!(mul_div255(a, b), (a * b + 127) / 255);
            }
        }
    }

    #[test]
    fn software_renderer_draws_opaque_and_translucent_meshes() {
        let mut renderer = SoftwareRenderer::new();
        let mut mesh = egui::Mesh::default();
        let red = Color32::from_rgb(200, 40, 20);
        mesh.vertices.extend_from_slice(&[
            egui::epaint::Vertex {
                pos: Pos2::new(2.0, 2.0),
                uv: Pos2::ZERO,
                color: red,
            },
            egui::epaint::Vertex {
                pos: Pos2::new(6.0, 2.0),
                uv: Pos2::ZERO,
                color: red,
            },
            egui::epaint::Vertex {
                pos: Pos2::new(6.0, 6.0),
                uv: Pos2::ZERO,
                color: red,
            },
            egui::epaint::Vertex {
                pos: Pos2::new(2.0, 6.0),
                uv: Pos2::ZERO,
                color: red,
            },
        ]);
        mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);

        let prim = egui::ClippedPrimitive {
            clip_rect: egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(10.0, 10.0)),
            primitive: egui::epaint::Primitive::Mesh(mesh),
        };

        let bg = Color32::from_rgb(10, 20, 30);
        renderer.render(10, 10, 1.0, bg, &[prim]);
        assert_eq!(renderer.framebuffer[0], color32_to_bgra(bg));
        assert_eq!(renderer.framebuffer[3 * 10 + 3], color32_to_bgra(red));
        assert_eq!(renderer.framebuffer[7 * 10 + 7], color32_to_bgra(bg));
    }

    #[test]
    fn pill_rounded_rect_has_no_interior_pinholes() {
        let fill = Color32::from_rgb(177, 69, 118);
        let bg = Color32::from_rgb(248, 239, 242);

        for &ppp in &[1.0_f32, 1.25, 1.5, 2.0] {
            for xi in 0..10 {
                let offset_x = xi as f32 * 0.1 + 100.0;
                let offset_y = xi as f32 * 0.1 + 100.0;
                let mut renderer = SoftwareRenderer::new();
                let mut tess = egui::epaint::Tessellator::new(
                    ppp,
                    egui::epaint::TessellationOptions::default(),
                    [1, 1],
                    vec![],
                );
                let rect = egui::Rect::from_min_size(
                    Pos2::new(offset_x, offset_y),
                    egui::vec2(34.0, 18.0),
                );
                let shape = egui::epaint::Shape::Rect(egui::epaint::RectShape::new(
                    rect,
                    egui::CornerRadius::same(9),
                    fill,
                    egui::Stroke::new(1.0, fill),
                    egui::StrokeKind::Inside,
                ));
                let prims = tess.tessellate_shapes(vec![egui::epaint::ClippedShape {
                    clip_rect: egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(300.0, 300.0)),
                    shape,
                }]);

                let w = (160.0 * ppp).ceil() as usize;
                let h = (140.0 * ppp).ceil() as usize;
                renderer.render(w, h, ppp, bg, &prims);

                let r = 9.0_f32;
                let left_cx = rect.left() + r;
                let right_cx = rect.right() - r;
                let cy = rect.center().y;
                let inner_r = r - 1.0;
                let mut pinholes = Vec::new();
                for py in 0..h {
                    for px in 0..w {
                        let x = (px as f32 + 0.5) / ppp;
                        let y = (py as f32 + 0.5) / ppp;
                        let dx = if x < left_cx {
                            x - left_cx
                        } else if x > right_cx {
                            x - right_cx
                        } else {
                            0.0
                        };
                        let dy = y - cy;
                        if dx * dx + dy * dy <= inner_r * inner_r {
                            let actual = renderer.framebuffer[py * w + px];
                            let r_ch = (actual >> 16) & 0xFF;
                            if r_ch > 210 {
                                pinholes.push((px, py, r_ch));
                            }
                        }
                    }
                }
                assert!(
                    pinholes.is_empty(),
                    "ppp={ppp} pos=({offset_x},{offset_y}): found {} pinholes, all={:?}",
                    pinholes.len(),
                    &pinholes[..pinholes.len().min(8)]
                );
            }
        }
    }
}
