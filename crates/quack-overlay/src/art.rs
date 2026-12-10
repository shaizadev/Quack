//! Mascot and logo art: the brand SVGs, rasterised with resvg into textures at
//! the pixel size they are drawn at. The duck is never painted with code.
use std::collections::HashMap;

use eframe::egui::{self, Color32, ColorImage, Context, Rect, TextureHandle, TextureOptions, Ui, Vec2};
use resvg::{tiny_skia, usvg};

use crate::logic::Face;
use crate::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Img {
    /// brand/logo/quack-mark.svg, for sizes below 48px.
    Mark,
    /// brand/mascot/quack-hero.svg, the welcome screen.
    Hero,
    Face(Face),
    /// brand/mascot/peek-*.svg: the dock, tilted and clipped at the screen edge.
    Peek(Face),
}

fn svg(img: Img) -> &'static [u8] {
    match img {
        Img::Mark => include_bytes!("../../../brand/logo/quack-mark.svg"),
        Img::Hero => include_bytes!("../../../brand/mascot/quack-hero.svg"),
        Img::Peek(Face::Open) => include_bytes!("../../../brand/mascot/peek-open.svg"),
        Img::Peek(Face::Think) => include_bytes!("../../../brand/mascot/peek-think.svg"),
        Img::Peek(Face::Happy) => include_bytes!("../../../brand/mascot/peek-happy.svg"),
        Img::Peek(Face::Worried) => include_bytes!("../../../brand/mascot/peek-worried.svg"),
        Img::Peek(Face::Sleep) => include_bytes!("../../../brand/mascot/peek-sleep.svg"),
        Img::Peek(Face::Wink) => include_bytes!("../../../brand/mascot/peek-wink.svg"),
        Img::Face(Face::Open) => include_bytes!("../../../brand/mascot/face-open.svg"),
        Img::Face(Face::Think) => include_bytes!("../../../brand/mascot/face-think.svg"),
        Img::Face(Face::Happy) => include_bytes!("../../../brand/mascot/face-happy.svg"),
        Img::Face(Face::Worried) => include_bytes!("../../../brand/mascot/face-worried.svg"),
        Img::Face(Face::Sleep) => include_bytes!("../../../brand/mascot/face-sleep.svg"),
        Img::Face(Face::Wink) => include_bytes!("../../../brand/mascot/face-wink.svg"),
    }
}

pub struct Art {
    opt: usvg::Options<'static>,
    cache: HashMap<(Img, u32, u32, bool), TextureHandle>,
}

impl Art {
    pub fn new() -> Self {
        let mut opt = usvg::Options::default();
        // face-sleep draws its "z" as text in Fredoka.
        opt.fontdb_mut().load_font_data(theme::FREDOKA_TTF.to_vec());
        opt.font_family = "Fredoka".into();
        Self { opt, cache: HashMap::new() }
    }

    /// Rasterise `img` fitted and centred in a `w` x `h` pixel box.
    /// `silhouette` gives a solid outline-brown copy, for the hard sticker shadow.
    pub fn raster(&self, img: Img, w: u32, h: u32, silhouette: bool) -> ColorImage {
        let (w, h) = (w.max(1), h.max(1));
        let size = [w as usize, h as usize];
        let Ok(tree) = usvg::Tree::from_data(svg(img), &self.opt) else {
            return ColorImage::filled(size, Color32::TRANSPARENT);
        };
        let Some(mut pm) = tiny_skia::Pixmap::new(w, h) else {
            return ColorImage::filled(size, Color32::TRANSPARENT);
        };
        let s = (w as f32 / tree.size().width()).min(h as f32 / tree.size().height());
        let (tx, ty) = ((w as f32 - tree.size().width() * s) / 2.0, (h as f32 - tree.size().height() * s) / 2.0);
        resvg::render(&tree, tiny_skia::Transform::from_scale(s, s).post_translate(tx, ty), &mut pm.as_mut());
        let mut data = pm.take();
        if silhouette {
            let b = theme::BROWN;
            for p in data.as_chunks_mut::<4>().0 {
                let a = u32::from(p[3]);
                p[0] = (u32::from(b.r()) * a / 255) as u8;
                p[1] = (u32::from(b.g()) * a / 255) as u8;
                p[2] = (u32::from(b.b()) * a / 255) as u8;
            }
        }
        ColorImage::from_rgba_premultiplied(size, &data)
    }

    fn texture(&mut self, ctx: &Context, img: Img, w: u32, h: u32, silhouette: bool) -> egui::TextureId {
        let key = (img, w, h, silhouette);
        if !self.cache.contains_key(&key) {
            let image = self.raster(img, w, h, silhouette);
            let name = format!("quack-{img:?}-{w}x{h}-{silhouette}");
            self.cache.insert(key, ctx.load_texture(name, image, TextureOptions::LINEAR));
        }
        self.cache[&key].id()
    }

    /// Draw `img` fitted into `rect`, sharp at the current pixels_per_point.
    pub fn paint(&mut self, ui: &Ui, img: Img, rect: Rect, shadow: bool) {
        self.paint_ex(ui, img, rect, shadow, false, 1.0);
    }

    /// [`Art::paint`] with the texture mirrored left to right (`mirror`) and
    /// faded (`alpha` 0..1). Mirroring flips the UVs; the art is not redrawn.
    pub fn paint_ex(&mut self, ui: &Ui, img: Img, rect: Rect, shadow: bool, mirror: bool, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let ctx = ui.ctx();
        let ppp = ctx.pixels_per_point();
        let (w, h) = ((rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32);
        let (u0, u1) = crate::logic::mirror_uv(mirror);
        let uv = Rect::from_min_max(egui::pos2(u0, 0.0), egui::pos2(u1, 1.0));
        let tint = Color32::WHITE.gamma_multiply(alpha.min(1.0));
        if shadow {
            let id = self.texture(ctx, img, w, h, true);
            ui.painter().image(id, rect.translate(Vec2::splat(3.0)), uv, tint);
        }
        let id = self.texture(ctx, img, w, h, false);
        ui.painter().image(id, rect, uv, tint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_embedded_svg_renders() {
        let art = Art::new();
        for f in [Face::Open, Face::Think, Face::Happy, Face::Worried, Face::Sleep, Face::Wink] {
            for img in [Img::Face(f), Img::Mark, Img::Hero, Img::Peek(f)] {
                let im = art.raster(img, 96, 96, false);
                let opaque = im.pixels().iter().filter(|p| p.a() > 0).count();
                assert!(opaque > 96 * 96 / 4, "{img:?} rendered {opaque} px");
                // Corners stay transparent: the art is fitted, not stretched.
                assert_eq!(im.pixels()[0].a(), 0, "{img:?}");
            }
        }
        // The peek art is 180x292: fitted into a 72x116 dock window it fills it.
        let peek = art.raster(Img::Peek(Face::Open), 72, 116, false);
        assert_eq!(peek.resolution(), [72, 116]);
        assert!(peek.pixels().iter().filter(|p| p.a() > 0).count() > 72 * 116 / 4);
        let sil = art.raster(Img::Face(Face::Open), 64, 64, true);
        assert!(sil.pixels().iter().all(|p| p.a() == 0 || (p.r(), p.g(), p.b()) == (0x3A, 0x26, 0x22) || p.a() < 255));
    }
}
