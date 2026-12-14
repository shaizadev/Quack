//! The duck and the logo, drawn as plain egui shapes. `quack_core::motion`
//! decides what they look like and when they next move; nothing is drawn, and
//! no texture is kept, while the duck stands still.
use std::collections::HashMap;
use std::time::Duration;

use eframe::egui::{self, Color32, Id, Painter, Pos2, Rect, Stroke, Ui, epaint::PathShape};
use quack_core::motion::{self, Duck, Shape};

use crate::logic::Face;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Img {
    /// The logo, for sizes below 48px.
    Mark,
    /// The duck in a mood.
    Face(Face),
    /// The duck peeking in from the right edge of its box.
    Peek,
}

/// A duck on screen, and the pass it was last painted in.
struct Placed {
    duck: Duck,
    seen: u64,
}

#[derive(Default)]
pub struct Art {
    ducks: HashMap<Id, Placed>,
}

fn rgba(c: u32) -> Color32 {
    let [r, g, b, a] = c.to_be_bytes();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn add(p: &Painter, shapes: Vec<Shape>, origin: Pos2) {
    for s in shapes {
        let stroke = Stroke::new(s.width, rgba(s.stroke));
        let points: Vec<Pos2> = s.points.iter().map(|[x, y]| origin + egui::vec2(*x, *y)).collect();
        if !s.closed {
            // egui's lines have square ends and corners; the brand's are round.
            for c in &points {
                p.circle_filled(*c, s.width / 2.0, stroke.color);
            }
        }
        p.add(PathShape { points, closed: s.closed, fill: rgba(s.fill), stroke: stroke.into() });
    }
}

impl Art {
    /// Draw `img` fitted into `rect`.
    pub fn paint(&mut self, ui: &Ui, img: Img, rect: Rect) {
        match img {
            Img::Mark => add(ui.painter(), motion::mark(rect.width()), rect.min),
            // Room for hops, but Hello drops in from far above: not over the rest of the page.
            Img::Face(f) => self.duck(ui, &ui.painter().with_clip_rect(rect.expand(rect.height() * 0.35).intersect(ui.clip_rect())), f, rect, false, |now| Duck::new(f.mood(), now), |_, _| {}),
            Img::Peek => self.duck(ui, &ui.painter_at(rect), Face::Open, rect, false, |now| Duck::docked("open", now), |_, _| {}),
        }
    }

    /// The minimized overlay: the duck at the screen edge, coming out while `hovered`.
    pub fn dock(&mut self, ui: &Ui, face: Face, rect: Rect, left: bool, hovered: bool) {
        let new = |now| {
            let mut d = Duck::docked(face.mood(), now);
            d.enter(now);
            d
        };
        self.duck(ui, ui.painter(), face, rect, left, new, |d, now| d.hover(hovered, now));
    }

    #[allow(clippy::too_many_arguments)]
    fn duck(&mut self, ui: &Ui, p: &Painter, face: Face, rect: Rect, left: bool, new: impl Fn(f64) -> Duck, before: impl Fn(&mut Duck, f64)) {
        let ctx = ui.ctx();
        let (now, pass) = (ctx.input(|i| i.time), ctx.cumulative_pass_nr());
        let still = ctx.global_style().animation_time <= 0.0 || std::env::var_os("QUACK_REDUCE_MOTION").is_some();
        let at = self.ducks.entry(ui.scope_id()).or_insert_with(|| Placed { duck: new(now), seen: pass });
        if at.seen + 1 < pass {
            // It left the screen and came back: start over.
            at.duck = new(now);
        }
        at.seen = pass;
        at.duck.set_mood(face.mood(), now);
        before(&mut at.duck, now);
        let frame = at.duck.frame(now, rect.width(), rect.height(), left, still);
        add(p, frame.shapes, rect.min);
        if let Some(s) = frame.next {
            ctx.request_repaint_after(Duration::from_secs_f64(s));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use resvg::{tiny_skia as sk, usvg};

    fn svg(path: &str, w: u32, h: u32) -> sk::Pixmap {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../brand").join(path);
        let tree = usvg::Tree::from_data(&std::fs::read(file).unwrap(), &usvg::Options::default()).unwrap();
        let mut pm = sk::Pixmap::new(w, h).unwrap();
        pm.fill(sk::Color::WHITE);
        let s = (w as f32 / tree.size().width()).min(h as f32 / tree.size().height());
        resvg::render(&tree, sk::Transform::from_scale(s, s), &mut pm.as_mut());
        pm
    }

    fn shapes(list: Vec<Shape>, w: u32, h: u32) -> sk::Pixmap {
        let mut pm = sk::Pixmap::new(w, h).unwrap();
        pm.fill(sk::Color::WHITE);
        for s in list {
            let mut b = sk::PathBuilder::new();
            s.points.iter().enumerate().for_each(|(i, [x, y])| if i == 0 { b.move_to(*x, *y) } else { b.line_to(*x, *y) });
            if s.closed {
                b.close();
            }
            let path = b.finish().unwrap();
            let paint = |c: u32| {
                let [r, g, b, a] = c.to_be_bytes();
                let mut p = sk::Paint { anti_alias: true, ..Default::default() };
                p.set_color_rgba8(r, g, b, a);
                p
            };
            if s.fill != 0 {
                pm.fill_path(&path, &paint(s.fill), sk::FillRule::Winding, sk::Transform::identity(), None);
            }
            if s.stroke != 0 {
                let st = sk::Stroke { width: s.width, line_cap: sk::LineCap::Round, line_join: sk::LineJoin::Round, ..Default::default() };
                pm.stroke_path(&path, &paint(s.stroke), &st, sk::Transform::identity(), None);
            }
        }
        pm
    }

    /// The share of pixels that clearly differ.
    fn differ(a: &sk::Pixmap, b: &sk::Pixmap) -> f32 {
        let far = |(p, q): (&[u8], &[u8])| p.iter().zip(q).any(|(p, q)| p.abs_diff(*q) > 60);
        a.data().chunks(4).zip(b.data().chunks(4)).filter(|x| far(*x)).count() as f32 / (a.width() * a.height()) as f32
    }

    /// The drawing code and the brand's SVGs are the same duck.
    #[test]
    fn shapes_match_the_brand_art() {
        let idle = Duck::new("open", 0.0).frame(0.0, 320.0, 304.0, false, true);
        let d = differ(&shapes(idle.shapes, 320, 304), &svg("mascot/face-open.svg", 320, 304));
        assert!(d < 0.01, "duck differs in {:.1}% of pixels", d * 100.0);
        let d = differ(&shapes(motion::mark(200.0), 200, 200), &svg("logo/quack-mark.svg", 200, 200));
        assert!(d < 0.01, "mark differs in {:.1}% of pixels", d * 100.0);
        let peek = Duck::docked("open", 0.0).frame(0.0, 182.0, 293.0, false, true);
        let d = differ(&shapes(peek.shapes, 182, 293), &svg("mascot/peek-open.svg", 182, 293));
        assert!(d < 0.04, "peek differs in {:.1}% of pixels", d * 100.0);
    }
}
