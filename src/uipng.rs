//! Test only: draws egui frames to a PNG without a window or GPU (stage 5: screens
//! are checked from pictures). The triangles egui hands to a renderer are filled
//! here on the CPU with the same textures (the font atlas included), so a test can
//! count pixels of a colour and a person can look at the file.

use eframe::egui::{self, epaint::Primitive, Color32, TextureId};
use std::collections::HashMap;

/// A frame buffer with the textures egui has set so far.
pub struct Shot {
    pub w: usize,
    pub h: usize,
    /// premultiplied RGBA, 0..1
    px: Vec<[f32; 4]>,
    tex: HashMap<TextureId, ([usize; 2], Vec<Color32>)>,
}

impl Shot {
    pub fn new(w: usize, h: usize) -> Self {
        Shot { w, h, px: vec![[1., 1., 1., 1.]; w * h], tex: HashMap::new() }
    }

    fn textures(&mut self, d: &egui::TexturesDelta) {
        for (id, delta) in &d.set {
            let (size, pixels): ([usize; 2], Vec<Color32>) = match &delta.image {
                egui::ImageData::Color(c) => (c.size, c.pixels.clone()),
                egui::ImageData::Font(f) => (f.size, f.srgba_pixels(None).collect()),
            };
            match delta.pos {
                None => {
                    self.tex.insert(*id, (size, pixels));
                }
                Some([x0, y0]) => {
                    if let Some((full, old)) = self.tex.get_mut(id) {
                        for y in 0..size[1] {
                            for x in 0..size[0] {
                                if x0 + x < full[0] && y0 + y < full[1] {
                                    old[(y0 + y) * full[0] + x0 + x] = pixels[y * size[0] + x];
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Fill this frame's triangles (later frames draw over earlier ones: call
    /// [`Shot::clear`] between frames to keep only the last).
    pub fn draw(&mut self, ctx: &egui::Context, out: egui::FullOutput) {
        self.textures(&out.textures_delta);
        let ppp = out.pixels_per_point;
        for cp in ctx.tessellate(out.shapes, ppp) {
            let Primitive::Mesh(m) = &cp.primitive else { continue };
            let clip = cp.clip_rect;
            let (cx0, cy0) = ((clip.min.x * ppp).max(0.) as usize, (clip.min.y * ppp).max(0.) as usize);
            let (cx1, cy1) = (((clip.max.x * ppp).ceil() as usize).min(self.w), ((clip.max.y * ppp).ceil() as usize).min(self.h));
            let tex = self.tex.get(&m.texture_id);
            for t in m.indices.chunks_exact(3) {
                let v = [m.vertices[t[0] as usize], m.vertices[t[1] as usize], m.vertices[t[2] as usize]];
                let p: Vec<[f32; 2]> = v.iter().map(|v| [v.pos.x * ppp, v.pos.y * ppp]).collect();
                let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
                if area.abs() < 1e-9 {
                    continue;
                }
                let x0 = p.iter().map(|q| q[0]).fold(f32::MAX, f32::min).floor().max(cx0 as f32) as usize;
                let x1 = (p.iter().map(|q| q[0]).fold(f32::MIN, f32::max).ceil() as usize).min(cx1);
                let y0 = p.iter().map(|q| q[1]).fold(f32::MAX, f32::min).floor().max(cy0 as f32) as usize;
                let y1 = (p.iter().map(|q| q[1]).fold(f32::MIN, f32::max).ceil() as usize).min(cy1);
                for y in y0..y1 {
                    for x in x0..x1 {
                        let (sx, sy) = (x as f32 + 0.5, y as f32 + 0.5);
                        let w0 = ((p[1][0] - sx) * (p[2][1] - sy) - (p[2][0] - sx) * (p[1][1] - sy)) / area;
                        let w1 = ((p[2][0] - sx) * (p[0][1] - sy) - (p[0][0] - sx) * (p[2][1] - sy)) / area;
                        let w2 = 1. - w0 - w1;
                        if w0 < 0. || w1 < 0. || w2 < 0. {
                            continue;
                        }
                        let mut c = [0f32; 4];
                        for (k, wk) in [w0, w1, w2].into_iter().enumerate() {
                            let col = v[k].color.to_array();
                            for i in 0..4 {
                                c[i] += wk * col[i] as f32 / 255.;
                            }
                        }
                        if let Some((size, pix)) = tex {
                            let u = w0 * v[0].uv.x + w1 * v[1].uv.x + w2 * v[2].uv.x;
                            let vv = w0 * v[0].uv.y + w1 * v[1].uv.y + w2 * v[2].uv.y;
                            let tx = ((u * size[0] as f32) as usize).min(size[0].saturating_sub(1));
                            let ty = ((vv * size[1] as f32) as usize).min(size[1].saturating_sub(1));
                            let s = pix[ty * size[0] + tx].to_array();
                            for i in 0..4 {
                                c[i] *= s[i] as f32 / 255.;
                            }
                        }
                        let d = &mut self.px[y * self.w + x];
                        for i in 0..4 {
                            d[i] = c[i] + d[i] * (1. - c[3]);
                        }
                    }
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.px.iter_mut().for_each(|p| *p = [1., 1., 1., 1.]);
    }

    pub fn rgb(&self, x: usize, y: usize) -> [u8; 3] {
        let p = self.px[y * self.w + x];
        [0, 1, 2].map(|i| (p[i].clamp(0., 1.) * 255.).round() as u8)
    }

    /// Pixels within `tol` of `c` in every channel, inside `[x0,y0,x1,y1)` (all when `None`).
    pub fn count(&self, c: [u8; 3], tol: u8, area: Option<[usize; 4]>) -> usize {
        let [x0, y0, x1, y1] = area.unwrap_or([0, 0, self.w, self.h]);
        let mut n = 0;
        for y in y0..y1.min(self.h) {
            for x in x0..x1.min(self.w) {
                let p = self.rgb(x, y);
                if (0..3).all(|i| p[i].abs_diff(c[i]) <= tol) {
                    n += 1;
                }
            }
        }
        n
    }

    /// Pixels for which `f(rgb)` holds.
    pub fn count_by(&self, f: impl Fn([u8; 3]) -> bool) -> usize {
        (0..self.h).map(|y| (0..self.w).filter(|&x| f(self.rgb(x, y))).count()).sum()
    }

    /// [`Shot::count_by`] inside `[x0, y0, x1, y1]`.
    pub fn count_by_in(&self, [x0, y0, x1, y1]: [usize; 4], f: impl Fn([u8; 3]) -> bool) -> usize {
        (y0..y1.min(self.h)).map(|y| (x0..x1.min(self.w)).filter(|&x| f(self.rgb(x, y))).count()).sum()
    }

    pub fn png(&self) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            let mut wr = e.write_header().unwrap();
            let data: Vec<u8> = (0..self.h).flat_map(|y| (0..self.w).flat_map(move |x| self.rgb(x, y))).collect();
            wr.write_image_data(&data).unwrap();
        }
        out
    }

    /// Writes the picture to `$UIPNG_OUT/name` when that folder is given (evidence).
    pub fn save(&self, name: &str) {
        if let Some(d) = std::env::var_os("UIPNG_OUT") {
            let _ = std::fs::write(std::path::Path::new(&d).join(name), self.png());
        }
    }
}

/// Raw input for a `w` x `h` point screen.
pub fn input(w: f32, h: f32) -> egui::RawInput {
    egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h))), ..Default::default() }
}
