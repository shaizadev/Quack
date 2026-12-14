//! Quack's animations for both apps. A [`Duck`] plays the keyframes of
//! `brand/mascot/motion.json` (made by `brand/tools/mascot_motion.js`) and
//! returns flat shapes to fill and stroke, plus when it next needs drawing: a
//! duck at rest asks for nothing until its next move. The drawing matches
//! `brand/tools/make_mascot.py`; a test in quack-overlay compares the two.
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};
use std::sync::{LazyLock, Mutex};

use serde_json::Value;

/// One polygon or line, in the caller's units. Colours are 0xRRGGBBAA; 0 is none.
/// Every filled shape is convex.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub points: Vec<[f32; 2]>,
    pub closed: bool,
    pub fill: u32,
    pub stroke: u32,
    pub width: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub shapes: Vec<Shape>,
    /// Seconds until the duck needs drawing again; `None` while nothing will move.
    pub next: Option<f64>,
}

const FPS30: f64 = 1.0 / 30.0;
/// The quick slide of the docked duck gets more frames.
const FPS60: f64 = 1.0 / 60.0;
const BLEND_SECS: f64 = 0.28;
/// How long the pointer must be away before the docked duck goes back.
const LEAVE_SECS: f64 = 0.4;

const DUCK: u32 = 0xFFC7_2CFF;
const WING: u32 = 0xF0A9_0FFF;
const BILL: u32 = 0xF271_1CFF;
const BILL2: u32 = 0xD255_1AFF;
const INK: u32 = 0x1816_17FF;
const KNOT: u32 = 0x3A36_34FF;
const SHADOW: u32 = 0xD6D4_D2FF;
const WHITE: u32 = 0xFFFF_FFFF;
const GLASS: u32 = 0xFFFF_FF8C;

// A pose is one flat array, so blending two poses is one loop. These are the offsets.
const SCALARS: [&str; 30] = [
    "x", "y", "r", "sx", "sy", "sp", "fx", "fy", "oL", "oR", "kL", "kR", "es", "lx", "ly", "gy", "gr", "b", "tu", "fl",
    "fr", "sh", "fL", "fR", "px", "pr", "tip", "", "", "",
];
const LENS_L: usize = 30;
const LENS_R: usize = 38;
const WING_L: usize = 46;
const WING_R: usize = 51;
const N: usize = 56;
type Pose = [f32; N];

const fn at(key: &str) -> usize {
    let mut i = 0;
    while i < SCALARS.len() {
        let (a, b) = (SCALARS[i].as_bytes(), key.as_bytes());
        if a.len() == b.len() && a[0] == b[0] && (a.len() == 1 || a[1] == b[1] && (a.len() == 2 || a[2] == b[2])) {
            return i;
        }
        i += 1;
    }
    panic!("unknown pose key")
}

/// Where a track's value goes: one or two places in the pose (`o` and `k` set both eyes).
fn slots(key: &str) -> [Option<usize>; 2] {
    match key {
        "L" => [Some(LENS_L), None],
        "R" => [Some(LENS_R), None],
        "wL" => [Some(WING_L), None],
        "wR" => [Some(WING_R), None],
        "o" => [Some(const { at("oL") }), Some(const { at("oR") })],
        "k" => [Some(const { at("kL") }), Some(const { at("kR") })],
        k => [SCALARS.iter().position(|s| *s == k), None],
    }
}

struct Key {
    t: f32,
    v: Vec<f32>,
    ease: u8,
}

type Track = Vec<Key>;

struct Extra {
    prop: String,
    rest: [f32; 4],
    /// x, y, scale, turn.
    tracks: Vec<(usize, Track)>,
}

struct Anim {
    d: f32,
    /// Where a play-once animation stops, and the still frame for reduced motion.
    end: f32,
    hold: f32,
    rare: bool,
    base: Pose,
    tracks: Vec<(usize, Track)>,
    extras: Vec<Extra>,
}

struct Mood {
    gap: Option<f32>,
    variants: Vec<usize>,
}

struct Dock {
    anim: usize,
    enter: Option<[f32; 2]>,
    out: [f32; 2],
    back: [f32; 2],
}

struct Motion {
    anims: Vec<Anim>,
    names: Vec<String>,
    moods: Vec<Mood>,
    docks: Vec<Dock>,
}

static MOTION: LazyLock<Motion> = LazyLock::new(|| {
    parse(include_str!("../../../brand/mascot/motion.json")).expect("brand/mascot/motion.json is checked by the tests")
});

/// The last variant each mood played, shared so a new duck doesn't repeat the previous one.
static LAST: LazyLock<Mutex<(u32, HashMap<usize, usize>)>> = LazyLock::new(|| {
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos());
    Mutex::new((seed | 1, HashMap::new()))
});

fn num(v: &Value) -> Option<f32> {
    v.as_f64().map(|n| n as f32)
}

fn parse(json: &str) -> Option<Motion> {
    let j: Value = serde_json::from_str(json).ok()?;
    let nums = |v: &Value| -> Option<Vec<f32>> { v.as_array()?.iter().map(num).collect() };
    let value = |key: &str, v: &Value| -> Option<Vec<f32>> {
        if let Some(name) = v.as_str() {
            let l = nums(j["lenses"].get(name)?)?;
            return Some(if key == "R" { vec![400.0 - l[2], l[3], 400.0 - l[0], l[1], 400.0 - l[6], l[7], 400.0 - l[4], l[5]] } else { l });
        }
        if v.is_array() { nums(v) } else { Some(vec![num(v)?]) }
    };
    let track = |key: &str, v: &Value| -> Option<Track> {
        let ease = |k: &Value| k.get(2).and_then(Value::as_str).map_or(b' ', |s| s.as_bytes()[0]);
        v.as_array()?.iter().map(|k| Some(Key { t: num(k.get(0)?)?, v: value(key, k.get(1)?)?, ease: ease(k) })).collect()
    };
    let apply = |pose: &mut Pose, v: &Value| -> Option<()> {
        for (key, v) in v.as_object()? {
            let vals = value(key, v)?;
            for at in slots(key).into_iter().flatten() {
                pose[at..at + vals.len()].copy_from_slice(&vals);
            }
        }
        Some(())
    };
    let mut rest = [0.0; N];
    apply(&mut rest, &j["rest"])?;
    let (mut anims, mut names) = (vec![], vec![]);
    for (name, a) in j["animations"].as_object()? {
        let mut base = rest;
        if let Some(b) = a.get("base").and_then(Value::as_str) {
            apply(&mut base, j["base"].get(b)?)?;
        }
        let mut tracks = vec![];
        for (key, v) in a["t"].as_object()? {
            for at in slots(key).into_iter().flatten() {
                tracks.push((at, track(key, v)?));
            }
        }
        let mut extras = vec![];
        for e in a.get("ex").and_then(Value::as_array).into_iter().flatten() {
            let tracks = e["t"].as_object()?.iter().map(|(k, v)| Some((["x", "y", "s", "r"].iter().position(|n| n == k)?, track(k, v)?)));
            extras.push(Extra { prop: e["p"].as_str()?.into(), rest: [num(&e["x"])?, num(&e["y"])?, 1.0, 0.0], tracks: tracks.collect::<Option<_>>()? });
        }
        names.push(name.clone());
        let hold = a.get("hold").and_then(num).unwrap_or(0.0);
        anims.push(Anim { d: num(&a["d"])?, end: num(&a["end"])?, hold, rare: a.get("rare").is_some(), base, tracks, extras });
    }
    let find = |n: &str| names.iter().position(|x| x == n);
    let mut moods = vec![];
    for m in MOODS {
        let m = j["moods"].get(m)?;
        let variants = m["variants"].as_array()?.iter().map(|v| find(v.as_str()?)).collect::<Option<_>>()?;
        moods.push(Mood { gap: m.get("gap").and_then(num), variants });
    }
    let part = |d: &Value, k: &str| d.get(k).and_then(nums).map(|v| [v[0], v[1]]);
    let dock = j["dock"].as_object()?;
    let back = dock.values().find_map(|d| part(d, "back"))?;
    let docks = dock.iter().map(|(n, d)| Some(Dock { anim: find(n)?, enter: part(d, "enter"), out: part(d, "out")?, back: part(d, "back").unwrap_or(back) })).collect::<Option<_>>()?;
    Some(Motion { anims, names, moods, docks })
}

/// Every mood, by the names the apps use. `open` is idle.
pub const MOODS: [&str; 12] = ["open", "think", "happy", "worried", "sleep", "wink", "hello", "curious", "munch", "confused", "roll", "nudge"];

fn ease(kind: u8, u: f32) -> f32 {
    match kind {
        b'i' => u * u,
        b'o' => 1.0 - (1.0 - u) * (1.0 - u),
        b'l' => u,
        b's' => 0.0,
        b'b' => 1.0 + 2.7 * (u - 1.0).powi(3) + 1.7 * (u - 1.0).powi(2),
        _ => (1.0 - (PI * u).cos()) / 2.0,
    }
}

fn sample(track: &Track, t: f32, out: &mut [f32]) {
    let i = track.partition_point(|k| k.t <= t);
    let (a, b) = (&track[i.max(1) - 1], track.get(i.max(1)));
    match b {
        Some(b) if i > 0 => {
            let u = ease(b.ease, (t - a.t) / (b.t - a.t));
            out.iter_mut().zip(a.v.iter().zip(&b.v)).for_each(|(o, (a, b))| *o = a + (b - a) * u);
        }
        _ => out.iter_mut().zip(&a.v).for_each(|(o, v)| *o = *v),
    }
}

fn pose_at(a: &Anim, t: f32) -> Pose {
    let mut p = a.base;
    for (at, track) in &a.tracks {
        let n = track[0].v.len();
        sample(track, t, &mut p[*at..*at + n]);
    }
    p
}

const DOCK_KEYS: [usize; 4] = [at("px"), at("pr"), at("tip"), at("sh")];
/// `DOCK_KEYS` while peeking: pushed in, tilted, a wing tip on the edge, no shadow.
const PEEKING: [f32; 4] = [-22.0, -12.0, 1.0, 0.0];
const SHOWN: [f32; 4] = [-72.0, 0.0, 0.0, 1.0];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Peeking,
    Enter,
    Out,
    Shown,
    Back,
}

struct Docked {
    phase: Phase,
    since: f64,
    pick: usize,
    hover: bool,
    left_at: f64,
}

/// One duck on screen.
pub struct Duck {
    mood: usize,
    anim: usize,
    start: f64,
    /// The pose to ease out of after a change, and when that began.
    from: Option<(Pose, f64)>,
    last: Option<Pose>,
    dock: Option<Docked>,
}

impl Duck {
    /// A whole duck, drawn in a box. `now` is any clock in seconds that only goes forward.
    pub fn new(mood: &str, now: f64) -> Self {
        let mood = mood_index(mood);
        Self { mood, anim: pick(mood), start: now, from: None, last: None, dock: None }
    }

    /// A duck peeking in from the edge of the screen.
    pub fn docked(mood: &str, now: f64) -> Self {
        let dock = Docked { phase: Phase::Peeking, since: now, pick: pick_dock(), hover: false, left_at: now };
        Self { dock: Some(dock), ..Self::new(mood, now) }
    }

    /// Change mood. The mood it already has carries on.
    pub fn set_mood(&mut self, mood: &str, now: f64) {
        let mood = mood_index(mood);
        if mood != self.mood {
            self.mood = mood;
            self.play(now);
        }
    }

    fn play(&mut self, now: f64) {
        self.anim = pick(self.mood);
        self.start = now;
        self.from = self.last.map(|p| (p, now));
    }

    /// The docked duck was just put at the screen edge.
    pub fn enter(&mut self, now: f64) {
        if let Some(d) = &mut self.dock {
            d.pick = pick_dock();
            d.hover = false;
            d.since = now;
            d.phase = if MOTION.docks[d.pick].enter.is_some() { Phase::Enter } else { Phase::Peeking };
            self.last = None;
        }
    }

    /// The pointer is on the docked duck, or not.
    pub fn hover(&mut self, on: bool, now: f64) {
        if let Some(d) = &mut self.dock {
            if d.hover && !on {
                d.left_at = now;
            }
            d.hover = on;
        }
    }

    /// Move the dock along. Returns the part of the dock animation being played and when to draw next.
    fn step_dock(&mut self, now: f64, still: bool) -> (Option<(usize, f32)>, Option<f64>) {
        let Some(d) = &mut self.dock else { return (None, None) };
        let mut changed = false;
        let part = loop {
            let def = &MOTION.docks[d.pick];
            let (part, after) = match d.phase {
                Phase::Enter => (def.enter.unwrap_or([0.0; 2]), Phase::Peeking),
                Phase::Out => (def.out, Phase::Shown),
                Phase::Back => (def.back, Phase::Peeking),
                Phase::Peeking if d.hover => {
                    d.pick = pick_dock();
                    (d.phase, d.since, changed) = (Phase::Out, now, true);
                    continue;
                }
                Phase::Shown if !d.hover && now - d.left_at >= LEAVE_SECS => {
                    (d.phase, d.since, changed) = (Phase::Back, now, true);
                    continue;
                }
                Phase::Shown if !d.hover => break (None, Some((LEAVE_SECS - (now - d.left_at)).max(FPS60))),
                _ => break (None, None),
            };
            let t = part[0] + (now - d.since) as f32;
            if !still && t < part[1] {
                // A missing way back borrows dockA's, so play it from there.
                let anim = if d.phase == Phase::Back { MOTION.docks.iter().find(|o| o.back == def.back).map_or(def.anim, |o| o.anim) } else { def.anim };
                break (Some((anim, t)), Some(FPS60));
            }
            (d.phase, d.since, changed) = (after, now, true);
        };
        if changed && self.mood == 0 && !still {
            // Idle: the dock move takes the whole body, then a still moment before the next idle.
            self.from = self.last.map(|p| (p, now));
            self.start = now - f64::from(MOTION.anims[self.anim].d);
        }
        part
    }

    fn pose(&mut self, now: f64, still: bool) -> (Pose, usize, f32, Option<f64>) {
        let (part, dock_next) = self.step_dock(now, still);
        let gap = MOTION.moods[self.mood].gap;
        if let Some(g) = gap.filter(|g| *g > 0.0)
            && !still
            && now - self.start >= f64::from(MOTION.anims[self.anim].d + g)
        {
            self.play(now);
        }
        let a = &MOTION.anims[self.anim];
        let t = (now - self.start).max(0.0);
        let (d, end) = (f64::from(a.d), f64::from(a.end));
        // One-shots may run their loop a few times before they rest, so `end` can be past `d`.
        let wrap = |t: f64| if t <= d { t } else { t % d };
        let (t, mut next) = match gap {
            _ if still => (if gap.is_some() { f64::from(a.hold) } else { wrap(end) }, None),
            Some(0.0) => (t % d, Some(FPS30)),
            Some(_) if t < d => (t, Some(FPS30)),
            Some(g) => (0.0, Some(d + f64::from(g) - t)),
            None if t < end => (wrap(t), Some(FPS30)),
            None => (wrap(end), None),
        };
        let t = t as f32;
        let mut p = match part {
            Some((anim, t)) if self.mood == 0 => pose_at(&MOTION.anims[anim], t),
            _ => pose_at(a, t),
        };
        if let Some((from, at)) = &self.from {
            let u = ((now - at) / BLEND_SECS) as f32;
            if u < 1.0 && !still {
                let u = ease(b' ', u);
                p.iter_mut().zip(from).for_each(|(p, f)| *p = f + (*p - f) * u);
                next = Some(FPS30);
            } else {
                self.from = None;
            }
        }
        if let Some(d) = &self.dock {
            let vals = match part {
                Some((anim, t)) => {
                    let q = pose_at(&MOTION.anims[anim], t);
                    DOCK_KEYS.map(|k| q[k])
                }
                None if d.phase == Phase::Shown => SHOWN,
                None => PEEKING,
            };
            // A mood that lies down needs its own, wider shadow.
            let sh = p[const { at("sh") }];
            DOCK_KEYS.iter().zip(vals).for_each(|(k, v)| p[*k] = v);
            if part.is_none() {
                p[const { at("sh") }] *= sh.max(1.0);
            }
            next = [next, dock_next].into_iter().flatten().reduce(f64::min);
        }
        self.last = Some(p);
        (p, self.anim, t, next)
    }

    /// What to draw in a `w` x `h` box with y down, and when to ask again. The docked duck stands
    /// at the box's right edge, or at its left edge with `left`. `still` (reduced motion) shows
    /// each mood's pose without moving.
    pub fn frame(&mut self, now: f64, w: f32, h: f32, left: bool, still: bool) -> Frame {
        let (p, anim, t, next) = self.pose(now, still);
        let k = |key: usize| p[key];
        let m = if self.dock.is_some() {
            // Peeking fills the box; all the way out it is small enough to show whole.
            let out = ((PEEKING[0] - k(DOCK_KEYS[0])) / (PEEKING[0] - SHOWN[0])).clamp(0.0, 1.0);
            let s = (0.3956 + (0.24 - 0.3956) * out) * h / 116.0;
            let floor = h * (0.975 + (0.78 - 0.975) * out);
            let m = Affine([s, 0.0, 0.0, s, w - 252.0 * s, floor - 352.0 * s]);
            if left { Affine([-1.0, 0.0, 0.0, 1.0, w, 0.0]).then(m) } else { m }
        } else {
            // The frame of the face-*.svg files.
            let s = (w / 320.0).min(h / 304.0);
            Affine([s, 0.0, 0.0, s, w / 2.0 - 200.0 * s, h / 2.0 - 218.0 * s])
        };
        let mut shapes = Vec::with_capacity(40);
        let fade = self.from.map_or(1.0, |(_, at)| ((now - at) / BLEND_SECS).clamp(0.0, 1.0) as f32);
        draw(&p, &MOTION.anims[anim], t, fade, &mut Pen { m, out: &mut shapes });
        Frame { shapes, next }
    }

    /// The animation playing, for tests and logs.
    pub fn playing(&self) -> &'static str {
        &MOTION.names[self.anim]
    }
}

fn mood_index(mood: &str) -> usize {
    MOODS.iter().position(|m| *m == mood).unwrap_or(0)
}

fn random(seed: &mut u32, n: usize) -> usize {
    // xorshift32: plenty for choosing between three.
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed as usize % n
}

fn pick(mood: usize) -> usize {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let all = &MOTION.moods[mood].variants;
    // Rare ones get one ticket, the others three; the last one played gets none.
    let tickets: Vec<usize> = all
        .iter()
        .filter(|v| all.len() == 1 || last.1.get(&mood) != Some(v))
        .flat_map(|v| std::iter::repeat_n(*v, if MOTION.anims[*v].rare { 1 } else { 3 }))
        .collect();
    let v = tickets[random(&mut last.0, tickets.len())];
    last.1.insert(mood, v);
    v
}

fn pick_dock() -> usize {
    random(&mut LAST.lock().unwrap_or_else(|e| e.into_inner()).0, MOTION.docks.len())
}

// ---------- drawing ----------

/// [a, b, c, d, e, f], as in SVG's matrix().
#[derive(Clone, Copy)]
struct Affine([f32; 6]);

impl Affine {
    /// `self` applied after `o`.
    fn then(self, o: Affine) -> Affine {
        let ([a, b, c, d, e, f], o) = (self.0, o.0);
        Affine([a * o[0] + c * o[1], b * o[0] + d * o[1], a * o[2] + c * o[3], b * o[2] + d * o[3], a * o[4] + c * o[5] + e, b * o[4] + d * o[5] + f])
    }

    fn shift(self, x: f32, y: f32) -> Affine {
        self.then(Affine([1.0, 0.0, 0.0, 1.0, x, y]))
    }

    fn turn(self, deg: f32, x: f32, y: f32) -> Affine {
        let (s, c) = deg.to_radians().sin_cos();
        self.shift(x, y).then(Affine([c, s, -s, c, 0.0, 0.0])).shift(-x, -y)
    }

    fn at(self, [x, y]: [f32; 2]) -> [f32; 2] {
        let m = self.0;
        [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
    }

    fn scale(self) -> f32 {
        (self.0[0] * self.0[3] - self.0[1] * self.0[2]).abs().sqrt()
    }
}

struct Pen<'a> {
    m: Affine,
    out: &'a mut Vec<Shape>,
}

fn arc(cx: f32, cy: f32, rx: f32, ry: f32, from: f32, sweep: f32, n: usize) -> impl Iterator<Item = [f32; 2]> {
    (0..n).map(move |i| {
        let (s, c) = (from + sweep * i as f32 / n as f32).sin_cos();
        [cx + rx * c, cy + ry * s]
    })
}

fn quad(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> impl Iterator<Item = [f32; 2]> {
    (0..=6).map(move |i| {
        let u = i as f32 / 6.0;
        let f = |k: usize| (1.0 - u) * (1.0 - u) * a[k] + 2.0 * u * (1.0 - u) * b[k] + u * u * c[k];
        [f(0), f(1)]
    })
}

impl Pen<'_> {
    fn with(&mut self, m: Affine) -> Pen<'_> {
        Pen { m, out: self.out }
    }

    fn add(&mut self, pts: impl IntoIterator<Item = [f32; 2]>, closed: bool, fill: u32, stroke: u32, width: f32) {
        let (m, width) = (self.m, width * self.m.scale());
        self.out.push(Shape { points: pts.into_iter().map(|p| m.at(p)).collect(), closed, fill, stroke, width });
    }

    fn line(&mut self, pts: impl IntoIterator<Item = [f32; 2]>, colour: u32, width: f32) {
        self.add(pts, false, 0, colour, width);
    }

    fn ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, fill: u32) {
        self.add(arc(cx, cy, rx, ry, 0.0, TAU, if rx.max(ry) < 12.0 { 14 } else { 28 }), true, fill, 0, 0.0);
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, fill: u32) {
        let r = r.min(w / 2.0).min(h / 2.0);
        let corner = |cx, cy, q: f32| arc(cx, cy, r, r, q * PI / 2.0, PI / 2.0 * 8.0 / 7.0, 8);
        let (x0, y0, x1, y1) = (x + r, y + r, x + w - r, y + h - r);
        self.add(corner(x1, y1, 0.0).chain(corner(x0, y1, 1.0)).chain(corner(x0, y0, 2.0)).chain(corner(x1, y0, 3.0)), true, fill, 0, 0.0);
    }

    fn wing(&mut self, w: &[f32]) {
        let m = self.m.turn(w[2], w[0], w[1]);
        self.with(m).ellipse(w[0], w[1], w[3], w[4], WING);
    }

    /// Four corners (tl, tr, br, bl) with soft joints, as `rpath` in make_mascot.py.
    fn lens(&mut self, c: &[f32]) {
        let corner = |i: usize| [c[i % 4 * 2], c[i % 4 * 2 + 1]];
        let pts = (0..4).flat_map(|i| {
            let p = corner(i);
            let toward = |q: [f32; 2]| {
                let u = (30.0 / (q[0] - p[0]).hypot(q[1] - p[1])).min(0.48);
                [p[0] + (q[0] - p[0]) * u, p[1] + (q[1] - p[1]) * u]
            };
            quad(toward(corner(i + 3)), p, toward(corner(i + 1)))
        });
        self.add(pts, true, GLASS, INK, 9.0);
    }

    fn eye(&mut self, p: &Pose, c: &[f32], open: f32, curve: f32, inward: f32) {
        let xs = [c[0], c[2], c[4], c[6]];
        let (top, bottom) = (c[1].max(c[3]), c[5].min(c[7]));
        let mid = (xs.iter().copied().fold(f32::MAX, f32::min) + xs.iter().copied().fold(f32::MIN, f32::max)) / 2.0;
        let (x, y) = (mid + inward + p[const { at("lx") }], (top + bottom) / 2.0 + 3.0 + p[const { at("ly") }]);
        let r = ((bottom - top) / 2.0 - 7.0).min(27.0) * p[const { at("es") }];
        if open > 0.2 {
            self.ellipse(x, y, r, r * open, INK);
            if open > 0.55 {
                self.ellipse(x + r * 0.38, y - r * 0.38 * open, r * 0.32, r * 0.32, WHITE);
            }
        } else {
            let y = y - curve * 0.27;
            self.line(quad([x - 15.0, y], [x, y + curve], [x + 15.0, y]), INK, 8.0);
        }
    }

    fn prop(&mut self, name: &str) {
        match name {
            // Two crossed slivers instead of one star, so each is convex.
            "star" => {
                self.add([[0.0, -10.0], [2.2, 0.0], [0.0, 10.0], [-2.2, 0.0]], true, WING, 0, 0.0);
                self.add([[-10.0, 0.0], [0.0, -2.2], [10.0, 0.0], [0.0, 2.2]], true, WING, 0, 0.0);
            }
            "dot" => self.ellipse(0.0, 0.0, 10.0, 10.0, INK),
            "zed" => {
                // Never mirrored: a docked duck on the left still says z.
                let x = if self.m.0[0] * self.m.0[3] - self.m.0[1] * self.m.0[2] < 0.0 { -9.0 } else { 9.0 };
                self.line([[-x, -11.0], [x, -11.0], [-x, 11.0], [x, 11.0]], INK, 5.0);
            }
            "drop" => {
                let (a, b) = ([0.0, -12.0], [0.0, 12.0]);
                self.add(quad(a, [12.0, 6.0], b).chain(quad(b, [-12.0, 6.0], a)), true, WHITE, INK, 4.0);
            }
            "ask" => {
                self.line(arc(0.0, -13.0, 10.5, 10.5, PI, PI * 1.35, 12).chain([[1.0, 1.0], [1.0, 6.0]]), INK, 7.0);
                self.ellipse(1.0, 18.0, 4.0, 4.0, INK);
            }
            _ => {
                self.add([[-26.0, -32.0], [26.0, -32.0], [26.0, 32.0], [-26.0, 32.0]], true, WHITE, INK, 6.0);
                for (y, x) in [(-16.0, 14.0), (0.0, 14.0), (16.0, 2.0)] {
                    self.line([[-14.0, y], [x, y]], INK, 6.0);
                }
            }
        }
    }
}

/// `attrs` in brand/tools/mascot_motion.js, as shapes.
fn draw(p: &Pose, a: &Anim, t: f32, fade: f32, pen: &mut Pen) {
    macro_rules! k {
        ($n:literal) => {
            p[const { at($n) }]
        };
    }
    let (lens_l, lens_r) = (&p[LENS_L..LENS_L + 8], &p[LENS_R..LENS_R + 8]);
    let (wing_l, wing_r) = (&p[WING_L..WING_L + 5], &p[WING_R..WING_R + 5]);
    let edge = pen.m;
    // Peeking sits 4 lower, as in the peek-*.svg files; `pr` is -12 there.
    let dock = edge.turn(k!("pr"), 252.0, 230.0).shift(k!("px"), k!("pr") / -3.0);
    let mut pen = pen.with(dock);
    if k!("sh") > 0.02 {
        let lean = if k!("r").abs() > 20.0 { k!("r").to_radians().sin() * 110.0 } else { 0.0 };
        pen.ellipse(200.0 + k!("x") + lean, 352.0, (108.0 + k!("y") * 0.9).max(30.0) * k!("sh"), 12.0, SHADOW);
    }
    let body = dock.shift(k!("x"), k!("y")).turn(k!("r"), 200.0, 340.0).turn(k!("sp"), 200.0, 230.0);
    let body = body.shift(200.0, 340.0).then(Affine([k!("sx"), 0.0, 0.0, k!("sy"), 0.0, 0.0])).shift(-200.0, -340.0);
    let mut b = pen.with(body);
    let front = [(wing_l, k!("fL") >= 0.5), (wing_r, k!("fR") >= 0.5)];
    front.iter().filter(|w| !w.1).for_each(|w| b.wing(w.0));
    b.rect(150.0, 326.0 - k!("fl"), 42.0, 20.0, 10.0, BILL);
    b.rect(208.0, 326.0 - k!("fr"), 42.0, 20.0, 10.0, BILL);
    // c-8-22 8-30 16-18 from (196, 130)
    let tuft = |u: f32| {
        let f = |a: f32, b: f32, c: f32| 3.0 * (1.0 - u) * (1.0 - u) * u * a + 3.0 * (1.0 - u) * u * u * b + u * u * u * c;
        [196.0 + f(-8.0, 8.0, 16.0), 130.0 + f(-22.0, -30.0, -18.0)]
    };
    b.with(body.turn(k!("tu"), 200.0, 128.0)).line((0..=8).map(|i| tuft(i as f32 / 8.0)), DUCK, 12.0);
    b.rect(110.0, 122.0, 180.0, 210.0, 68.0, DUCK);
    let face = body.shift(k!("fx"), k!("fy"));
    let mut f = b.with(face);
    {
        let mut g = f.with(face.shift(0.0, k!("gy")).turn(k!("gr"), 200.0, 200.0));
        g.lens(lens_l);
        g.lens(lens_r);
        let y = lens_l[3].min(lens_r[1]) + 30.0;
        g.line(quad([196.0, y], [200.0, y - 5.0], [204.0, y]), INK, 7.0);
    }
    f.eye(p, lens_l, k!("oL"), k!("kL"), 5.0);
    f.eye(p, lens_r, k!("oR"), k!("kR"), -5.0);
    f.rect(186.0, 243.0, 28.0, 14.0 + k!("b") * 12.0, 7.0, BILL2);
    f.rect(176.0, 228.0, 48.0, 22.0, 11.0, BILL);
    let mut tie = f.with(face.shift(-k!("fx") * 0.5, -k!("fy") * 0.4));
    for s in [-34.0, 34.0] {
        tie.add([[200.0, 290.0], [200.0 + s, 276.0], [200.0 + s, 304.0]], true, INK, INK, 6.0);
    }
    tie.rect(190.0, 281.0, 20.0, 18.0, 6.0, KNOT);
    front.iter().filter(|w| w.1).for_each(|w| b.wing(w.0));
    for e in &a.extras {
        let mut v = e.rest;
        for (at, track) in &e.tracks {
            sample(track, t, &mut v[*at..*at + 1]);
        }
        let s = v[2] * fade;
        if s > 0.02 {
            let m = dock.shift(v[0], v[1]).turn(v[3], 0.0, 0.0).then(Affine([s, 0.0, 0.0, s, 0.0, 0.0]));
            pen.with(m).prop(&e.prop);
        }
    }
    let tip = k!("tip").max(0.0);
    if tip > 0.02 {
        pen.with(edge).ellipse(252.0, 232.0, 14.0 * (tip * 1.5).min(1.0), 24.0 * tip, WING);
    }
}

/// The logo mark (brand/logo/quack-mark.svg) in a `size` square.
pub fn mark(size: f32) -> Vec<Shape> {
    let mut out = vec![];
    let s = size / 100.0;
    let mut p = Pen { m: Affine([s, 0.0, 0.0, s, 0.0, 0.0]), out: &mut out };
    p.rect(0.0, 0.0, 100.0, 100.0, 30.0, DUCK);
    for x in [11.0, 53.0] {
        p.rect(x, 28.0, 36.0, 34.0, 11.0, GLASS);
        if let Some(glass) = p.out.last_mut() {
            (glass.stroke, glass.width) = (INK, 5.0 * s);
        }
    }
    p.line(quad([47.0, 40.0], [50.0, 37.0], [53.0, 40.0]), INK, 4.0);
    for x in [31.0, 69.0] {
        p.ellipse(x, 46.0, 10.5, 10.5, INK);
        p.ellipse(x + 4.0, 42.0, 3.4, 3.4, WHITE);
    }
    p.rect(39.0, 58.0, 22.0, 11.0, 5.5, BILL);
    p.rect(43.5, 65.0, 13.0, 7.0, 3.5, BILL2);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(d: &mut Duck, from: f64, to: f64) -> Vec<(f64, Frame)> {
        let (mut now, mut out) = (from, vec![]);
        while now < to {
            let f = d.frame(now, 72.0, 116.0, false, false);
            let next = f.next;
            out.push((now, f));
            let Some(n) = next else { break };
            assert!(n > 0.0);
            now += n;
        }
        out
    }

    #[test]
    fn every_animation_draws_finite_convex_shapes() {
        for (a, name) in MOTION.anims.iter().zip(&MOTION.names) {
            for i in 0..=60 {
                let t = a.d * i as f32 / 60.0;
                let mut out = vec![];
                draw(&pose_at(a, t), a, t, 1.0, &mut Pen { m: Affine([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]), out: &mut out });
                for s in &out {
                    assert!(s.points.iter().flatten().all(|v| v.is_finite()), "{name} at {t}");
                    if s.fill == 0 {
                        continue;
                    }
                    let n = s.points.len();
                    let turns = (0..n).map(|i| {
                        let (a, b, c) = (s.points[i], s.points[(i + 1) % n], s.points[(i + 2) % n]);
                        (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
                    });
                    let (lo, hi) = turns.fold((0.0f32, 0.0f32), |(l, h), v| (l.min(v), h.max(v)));
                    assert!(lo > -0.6 || hi < 0.6, "{name} at {t}: fill {:08x} is not convex ({lo}, {hi})", s.fill);
                }
            }
        }
    }

    #[test]
    fn a_still_duck_asks_for_no_frames() {
        // Plays once, then nothing ever again.
        for mood in ["happy", "worried", "wink", "hello", "munch", "confused", "roll", "nudge"] {
            let mut d = Duck::new(mood, 0.0);
            let f = frames(&mut d, 0.0, 60.0);
            let (last, frame) = f.last().unwrap();
            assert!(frame.next.is_none() && *last < 5.0, "{mood} rests after {last}");
        }
        // Idle: one play, then one long wait.
        let mut d = Duck::new("open", 0.0);
        let f = frames(&mut d, 0.0, 19.0);
        assert!(f.iter().all(|(t, _)| *t < 6.1), "no frames while waiting");
        assert!(f.last().unwrap().1.next.unwrap() > 15.0);
    }

    #[test]
    fn moods_vary_and_never_repeat() {
        let m = mood_index("nothing like this");
        assert_eq!(m, 0);
        let (mut last, mut counts) = (usize::MAX, HashMap::new());
        // Another test may pick from the same mood in between, so use one only this test plays.
        let sleep = mood_index("sleep");
        for _ in 0..300 {
            let v = pick(sleep);
            assert_ne!(v, last);
            last = v;
            *counts.entry(v).or_insert(0) += 1;
        }
        assert_eq!(counts.len(), 3);
    }

    #[test]
    fn dock_slides_out_waits_and_goes_back() {
        let mut d = Duck::docked("worried", 0.0);
        let phase = |d: &Duck| d.dock.as_ref().unwrap().phase;
        let run = |d: &mut Duck, from: f64, to: f64| {
            let mut t = from;
            while t < to {
                d.frame(t, 72.0, 116.0, false, false);
                t += FPS60;
            }
        };
        run(&mut d, 0.0, 5.0);
        assert_eq!(phase(&d), Phase::Peeking);
        d.hover(true, 5.0);
        run(&mut d, 5.0, 7.0);
        assert_eq!(phase(&d), Phase::Shown);
        d.hover(false, 7.0);
        run(&mut d, 7.0, 7.3);
        assert_eq!(phase(&d), Phase::Shown, "waits a moment");
        run(&mut d, 7.3, 9.0);
        assert_eq!(phase(&d), Phase::Peeking);
        // Reduced motion swaps at once.
        d.hover(true, 9.0);
        assert!(d.frame(9.0, 72.0, 116.0, false, true).next.is_none());
        assert_eq!(phase(&d), Phase::Shown);
    }

    #[test]
    fn docked_duck_is_flush_with_its_edge() {
        let xs = |left| {
            let f = Duck::docked("open", 0.0).frame(0.0, 72.0, 116.0, left, true);
            f.shapes.into_iter().filter(|s| s.fill == DUCK).flat_map(|s| s.points).map(|p| p[0]).collect::<Vec<_>>()
        };
        assert!(xs(false).iter().any(|x| *x > 72.0) && xs(true).iter().any(|x| *x < 0.0));
    }
}
