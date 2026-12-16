//! The pictures the text-art lotus turns into while agents work. Shapes live
//! in the icon's 128 unit square. Details stay above about three units, since
//! one character covers 1.3 by 2.9 units.
use std::f32::consts::{PI, TAU};
use store_code_agents::scene::{Scene, Shot};

type Point2 = (f32, f32);

/// Ticks each agent's picture stays, about seven seconds.
const HOLD: usize = 78;
/// Ticks one picture takes to turn into the next.
const MORPH: usize = 16;

/// What the backdrop shows now and what it is turning from.
#[derive(Clone, Default)]
pub struct Stage {
    pub shot: Shot,
    pub from: Scene,
    /// The drawn share of the picture. It eases toward the reported progress.
    pub fill: f32,
    age: usize,
}

impl Stage {
    /// A finished frame without motion.
    pub fn still(shots: &[Shot]) -> Self {
        let shot = shots.first().cloned().unwrap_or_default();
        Self {
            from: shot.scene,
            fill: shot.progress().unwrap_or(1.),
            age: MORPH,
            shot,
        }
    }

    /// How far the current picture has replaced the last one.
    pub fn morph(&self) -> f32 {
        (self.age as f32 / MORPH as f32).min(1.)
    }

    /// Advance one tick. A change of work shows at once. Agents with nothing
    /// new take turns.
    pub fn advance(&mut self, shots: &[Shot]) {
        self.age += 1;
        if self.age >= MORPH {
            let here = shots.iter().position(|s| s.agent == self.shot.agent);
            let next = match here {
                Some(i) if self.age >= HOLD => shots.get((i + 1) % shots.len()),
                Some(i) => shots.get(i),
                None => shots.first(),
            };
            let next = next.cloned().unwrap_or_default();
            if next.scene != self.shot.scene {
                self.from = self.shot.scene;
                self.age = 0;
            } else if self.age >= HOLD {
                self.from = next.scene;
                self.age = MORPH;
            }
            self.shot = next;
        }
        let target = self.shot.progress().unwrap_or(1.);
        self.fill += (target - self.fill) * 0.1;
    }
}

/// A color layer and how bright it is there, from 0 to 1.
pub type Ink = Option<(usize, f32)>;

fn length(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

fn disc((x, y): Point2, (cx, cy): Point2, r: f32) -> bool {
    length(x - cx, y - cy) < r
}

fn ring(p: Point2, c: Point2, r: f32, width: f32) -> bool {
    disc(p, c, r) && !disc(p, c, r - width)
}

fn oval((x, y): Point2, (cx, cy): Point2, (rx, ry): Point2) -> bool {
    length((x - cx) / rx, (y - cy) / ry) < 1.
}

/// A rectangle with round corners, grown or shrunk by `grow`.
fn panel((x, y): Point2, (x0, y0): Point2, (x1, y1): Point2, round: f32, grow: f32) -> bool {
    let (cx, cy) = ((x0 + x1) / 2., (y0 + y1) / 2.);
    let dx = (x - cx).abs() - (x1 - x0) / 2. + round;
    let dy = (y - cy).abs() - (y1 - y0) / 2. + round;
    length(dx.max(0.), dy.max(0.)) + dx.max(dy).min(0.) < round + grow
}

/// A thick line with round ends.
fn stroke((x, y): Point2, a: Point2, b: Point2, r: f32) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let along = ((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy).max(0.001);
    let along = along.clamp(0., 1.);
    disc((x, y), (a.0 + dx * along, a.1 + dy * along), r)
}

/// Light on a ball, from the upper left.
fn ball((x, y): Point2, (cx, cy): Point2, r: f32) -> f32 {
    (0.95 - length(x - cx + r * 0.35, y - cy + r * 0.4) / r * 0.55).clamp(0.2, 1.)
}

/// A gear with tapered teeth. `turn` counts teeth, so whole numbers loop.
fn gear((x, y): Point2, (cx, cy): Point2, root: f32, tip: f32, teeth: f32, turn: f32) -> bool {
    let (dx, dy) = (x - cx, y - cy);
    let wave = (dy.atan2(dx) * teeth - turn * TAU).cos();
    length(dx, dy) < root + (tip - root) * (0.5 + wave * 1.6).clamp(0., 1.)
}

/// Segments along the turning page.
const FOLDS: usize = 10;

/// How far and how high each part of the page is.
type Page = [Point2; FOLDS + 1];

thread_local! {
    static PAGE: std::cell::Cell<(f32, Option<Page>)> = const { std::cell::Cell::new((-1., None)) };
}

/// Where the turning page is: how far from the spine and how high above the
/// book each part sits. `None` while the page lies flat.
fn turning_page(t: f32) -> Option<Page> {
    let k = (t - 0.42) / 0.52;
    if !(0.01..0.99).contains(&k) {
        return None;
    }
    // It starts and lands gently, like a page let down by hand.
    let k = k * k * (3. - 2. * k);
    let curl = (k * PI).sin();
    let mut at = [(0., 0.); FOLDS + 1];
    for i in 0..FOLDS {
        let part = (i as f32 + 0.5) / FOLDS as f32;
        // The hand leads with the outer edge and the paper bends behind it.
        // Past the top, air holds the edge back instead.
        let bend = curl * (1.5 - 2.4 * k) * (part - 0.45);
        let angle = (k * PI + bend).clamp(0., PI);
        let step = 56. / FOLDS as f32;
        at[i + 1] = (at[i].0 + step * angle.cos(), at[i].1 + step * angle.sin());
    }
    Some(at)
}

fn read((x, y): Point2, t: f32) -> Ink {
    // Both pages rise from the spine and fall away to the side.
    let top = |x: f32| 52. - 11. * (PI * ((x - 64.).abs() / 58.).min(1.).powf(0.75)).sin();
    let text = |deep: f32, across: f32| {
        let line = (deep / 4.5) as usize;
        let end = [0.86, 0.8, 0.86, 0.84, 0.5][line / 2 % 5];
        (line % 2 == 1 && line < 11 && (0.14..end).contains(&across)).then_some(line / 2)
    };
    let mut shadow = 0.;
    if let Some(page) = PAGE.with(|kept| {
        // Every point of a frame shares one page.
        if kept.get().0 != t {
            kept.set((t, turning_page(t)));
        }
        kept.get().1
    }) {
        for (i, pair) in page.windows(2).enumerate().rev() {
            let ((x0, z0), (x1, z1)) = (pair[0], pair[1]);
            let run = if (x1 - x0).abs() < 0.4 { 0.4 } else { x1 - x0 };
            let k = (x - 64. - x0) / run;
            if !(-0.02..=1.02).contains(&k) {
                continue;
            }
            let lift = (z0 + (z1 - z0) * k) * 0.62;
            // The raised edge is nearer to the eye, so it looks taller.
            let deep = y - top(x) + lift;
            let tall = 54. + lift * 0.14;
            if (0. ..tall).contains(&deep) {
                let across = (i as f32 + k) / FOLDS as f32;
                // Light comes from the upper left, so the slope sets the tone.
                let slope = (z1 - z0) / length(x1 - x0, z1 - z0);
                let facing = if x1 < x0 {
                    0.95 - 0.4 * slope
                } else {
                    0.75 - 0.35 * slope
                };
                let ink = text(deep * 54. / tall, across).is_some();
                return Some(if ink { (1, 0.4) } else { (0, facing) });
            }
            shadow = 0.1;
        }
    }
    let side = (x - 64.).abs() / 58.;
    let deep = y - top(x);
    if side < 0.965 && (0. ..54.).contains(&deep) {
        if let Some(line) = text(deep, side) {
            // The line being read moves down the left page, then the right.
            let now = (t * 24.) as usize;
            let reading = now < 10 && line == now % 5 && (x > 64.) == (now >= 5);
            return Some(if reading {
                (0, 1.)
            } else {
                (1, 0.65 - shadow * 2.)
            });
        }
        return Some((3, (0.12 + 0.2 * side - shadow).max(0.)));
    }
    // Page edges and the cover show underneath.
    (side < 1.04 && (3. ..62.).contains(&deep)).then_some((2, 0.55))
}

fn search(p: Point2, t: f32) -> Ink {
    let angle = t * TAU;
    let c = (50. + 11. * angle.cos(), 48. + 8. * angle.sin());
    let words = |(x, y): Point2| {
        let row = (y / 12.).floor();
        let word = ((x + row * 17.) / 23.).fract().abs();
        (0. ..10.).contains(&row)
            && y - row * 12. > 3.5
            && y - row * 12. < 8.5
            && word < 0.78
            && (8. ..120.).contains(&x)
    };
    if ring(p, c, 38., 6.) {
        return Some((0, ball(p, c, 38.).max(0.5)));
    }
    if disc(p, c, 32.) {
        // The lens enlarges what is under it.
        let zoomed = (c.0 + (p.0 - c.0) / 1.9, c.1 + (p.1 - c.1) / 1.9);
        let glint = ring(p, c, 28., 3.) && p.0 < c.0 - 8. && p.1 < c.1 - 8.;
        return if glint {
            Some((0, 0.9))
        } else {
            words(zoomed).then_some((1, 0.85))
        };
    }
    let grip =
        |from: f32, to: f32, r: f32| stroke(p, (c.0 + from, c.1 + from), (c.0 + to, c.1 + to), r);
    if grip(36., 54., 6.5) {
        return Some((2, 0.8));
    }
    if grip(26., 36., 3.5) {
        return Some((0, 0.6));
    }
    None
}

fn plan(p: Point2, t: f32) -> Ink {
    let (x, y) = p;
    if panel(p, (46., 6.), (82., 20.), 5., 0.) && !disc(p, (64., 11.), 2.5) {
        return Some((0, 0.85));
    }
    if !panel(p, (18., 13.), (110., 122.), 7., 0.) {
        return None;
    }
    if !panel(p, (18., 13.), (110., 122.), 7., -4.) {
        return Some((2, 0.6));
    }
    for row in 0..4 {
        let top = 30. + 22. * row as f32;
        let done = ((t * 6. - row as f32 - 0.4) * 2.5).clamp(0., 1.);
        // The tick draws itself: a short stroke, then a long one.
        let (a, b, c) = ((31., top + 6.), (36., top + 11.), (47., top - 2.));
        let first = (done * 3.).min(1.);
        let second = ((done - 0.33) * 1.5).clamp(0., 1.);
        let to = |a: Point2, b: Point2, k: f32| (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
        if done > 0. && (stroke(p, a, to(a, b, first), 2.3) || stroke(p, b, to(b, c, second), 2.3))
        {
            return Some((0, 1.));
        }
        let end = [100., 90., 98., 82.][row];
        if (56. ..end).contains(&x) && (top + 1. ..top + 8.).contains(&y) {
            return Some(if done >= 1. { (1, 0.8) } else { (2, 0.35) });
        }
    }
    Some((3, 0.08))
}

fn code(p: Point2, t: f32) -> Ink {
    let out = 2. + 2. * (t * TAU).sin();
    let m = (if p.0 > 64. { 128. - p.0 } else { p.0 }, p.1);
    if stroke(p, (76., 22.), (52., 98.), 5.5) {
        return Some((0, 0.95));
    }
    let (tip, end) = (12. - out, 38. - out);
    if stroke(m, (end, 32.), (tip, 60.), 5.5) || stroke(m, (tip, 60.), (end, 88.), 5.5) {
        return Some((1, 0.95 - (p.1 - 28.) * 0.006));
    }
    let caret = panel(p, (46., 110.), (82., 117.), 1., 0.) && (t * 8.).fract() < 0.55;
    caret.then_some((2, 0.8))
}

fn debug(p: Point2, t: f32) -> Ink {
    let side = if p.0 > 64. { 128. - p.0 } else { p.0 };
    let m = (side, p.1);
    let step = 4. * (t * TAU * 3.).sin();
    if disc(m, (57., 27.), 3.) {
        return Some((3, 0.1));
    }
    if oval(p, (64., 33.), (15., 13.)) {
        return Some((0, ball(p, (64., 33.), 15.)));
    }
    if oval(p, (64., 78.), (29., 37.)) {
        // Wing cases meet in the middle, with spots on each side.
        if side > 62.2 {
            return Some((3, 0.1));
        }
        let spot = disc(m, (50., 64.), 6.) || disc(m, (46., 84.), 6.5) || disc(m, (55., 101.), 5.);
        return Some(if spot {
            (3, 0.25)
        } else {
            (1, ball(p, (64., 78.), 36.))
        });
    }
    let leg = [(60f32, 40f32, 46f32), (78., 22., 80.), (94., 26., 112.)]
        .iter()
        .enumerate()
        .any(|(i, &(hip, knee, foot))| {
            let sway = if (i % 2 == 0) == (p.0 > 64.) {
                step
            } else {
                -step
            };
            let joint = (22., (hip + foot) / 2. - 5. + sway * 0.5);
            let end = (knee.min(16.) - 6., foot + sway);
            stroke(m, (42., hip), joint, 2.6) || stroke(m, joint, end, 2.2)
        });
    let feeler = stroke(m, (57., 22.), (50., 12.), 2.) || stroke(m, (50., 12.), (40., 7.), 2.);
    (leg || feeler).then_some((2, 0.7))
}

fn test(p: Point2, t: f32) -> Ink {
    let (x, y) = p;
    if panel(p, (46., 8.), (82., 15.), 3., 0.) {
        return Some((2, 0.9));
    }
    let reach = (x - 64.).abs();
    let half = |y: f32| 10.5 + (y - 48.).max(0.) * 0.66;
    let wide = half(y).min(48.);
    let floor = 116. - (reach - 40.).max(0.).powi(2) * 0.12;
    if !(12. ..floor).contains(&y) || reach > wide {
        return None;
    }
    if reach > wide - 3.6 || y > floor - 4. {
        return Some((2, 0.75));
    }
    let surface = 76. + 2.5 * (x * 0.16 + t * TAU * 2.).sin();
    for i in 0..5 {
        let i = i as f32;
        let rise = (t * 2. + i * 0.37).fract();
        let at = (
            64. + 13. * (i * 2.4).sin() * (1. - rise * 0.6),
            108. - 84. * rise,
        );
        let r = 2.6 + (i % 3.) * 1.1;
        if disc(p, at, r) {
            return Some((1, 0.9));
        }
    }
    let bright = if y < surface + 4. {
        1.
    } else {
        0.75 - (y - 80.) * 0.008
    };
    (y > surface).then_some((0, bright))
}

fn build(p: Point2, t: f32) -> Ink {
    let (big, small): (Point2, Point2) = ((48., 50.), (95., 92.));
    let turn = t * 2.;
    // A tooth of one gear meets a gap of the other where they touch.
    let touch = (small.1 - big.1).atan2(small.0 - big.0);
    let mesh = (touch * 10. + (touch + PI) * 6. - PI) / TAU - turn;
    if !disc(p, big, 13.) && gear(p, big, 35., 44., 10., turn) {
        let r = length(p.0 - big.0, p.1 - big.1);
        return Some(if r < 19. {
            (1, 0.9)
        } else if r < 30. {
            (1, 0.35)
        } else {
            (0, ball(p, big, 44.).max(0.45))
        });
    }
    if !disc(p, small, 6.5) && gear(p, small, 18., 26., 6., mesh) {
        return Some((2, ball(p, small, 26.).max(0.45)));
    }
    None
}

fn paint(p: Point2, t: f32) -> Ink {
    let angle = t * TAU;
    let tip = (68. + 9. * angle.cos(), 80. + 5. * angle.sin());
    let along = |k: f32| (tip.0 + 44. * k, tip.1 - 66. * k);
    if stroke(p, tip, along(0.16), 4.) {
        return Some((0, 1.));
    }
    if stroke(p, along(0.2), along(0.3), 4.2) {
        return Some((3, 0.6));
    }
    if stroke(p, along(0.34), along(1.), 3.) {
        return Some((2, 0.85));
    }
    // A palette with a thumb hole and a bite out of its lower edge.
    let board = oval(p, (58., 72.), (54., 42.));
    if !board || disc(p, (84., 112.), 17.) || oval(p, (34., 92.), (8., 6.5)) {
        return None;
    }
    let blobs = [
        ((24., 66.), 0),
        ((40., 48.), 1),
        ((63., 42.), 2),
        ((88., 54.), 0),
    ];
    for (i, &(c, layer)) in blobs.iter().enumerate() {
        let r = 8.5 + 1.2 * (angle + i as f32 * 1.6).sin();
        if disc(p, c, r) {
            return Some((layer, ball(p, c, r)));
        }
    }
    // Wet paint trails behind the brush.
    let wet = ring(p, (68., 80.), 13., 8.) && oval(p, (68., 80.), (13., 8.));
    Some(if wet { (1, 0.6) } else { (3, 0.15) })
}

fn write(p: Point2, t: f32) -> Ink {
    let (x, y) = p;
    let at = t * 5.;
    let line = at.floor();
    let tip = (
        30. + 52. * at.fract(),
        37. + 16. * line + 1.2 * (t * TAU * 24.).sin(),
    );
    let along = |k: f32| (tip.0 + 30. * k, tip.1 - 34. * k);
    if stroke(p, along(0.06), along(0.16), 2.2) {
        return Some((3, 0.9));
    }
    if stroke(p, along(0.3), along(0.82), 4.6) {
        return Some((0, 0.95));
    }
    if stroke(p, along(0.94), along(1.02), 4.6) {
        return Some((1, 0.9));
    }
    // A sheet with a folded corner.
    if !panel(p, (16., 8.), (100., 122.), 3., 0.) || x - y > 70. {
        return None;
    }
    if x > 80. && y < 30. && x - y > 50. {
        return Some((2, 0.75));
    }
    if !panel(p, (16., 8.), (100., 122.), 3., -3.) {
        return Some((2, 0.5));
    }
    let row = ((y - 32.) / 16.).floor();
    let end = 30. + 52. * (at - row).clamp(0., 1.);
    let word = ((x + row * 13.) / 19.).fract() < 0.8;
    let ink = (0. ..5.).contains(&row) && y - 32. - row * 16. < 6. && (30. ..end).contains(&x);
    Some(if ink && word { (1, 0.8) } else { (3, 0.08) })
}

fn data(p: Point2, t: f32) -> Ink {
    let (x, y) = p;
    let reach = (x - 64.) / 44.;
    if reach.abs() >= 1. {
        return None;
    }
    let curve = 12. * (1. - reach * reach).sqrt();
    if oval(p, (64., 24.), (44., 12.)) {
        let inner = oval(p, (64., 24.), (36., 8.));
        return Some(if inner { (0, 0.55) } else { (0, 1.) });
    }
    let deep = y - 24. - curve;
    if !(0. ..80.).contains(&deep) || y < 24. {
        return None;
    }
    // Light falls on the left of the round side.
    let light = (0.95 - (reach + 0.45).abs() * 0.62).max(0.15);
    let band = (deep / 27.).floor();
    let inside = deep - band * 27.;
    if inside < 3.5 && band > 0. {
        return None;
    }
    // A record travels down through the store.
    let lamp = disc(p, (90., 24. + curve + band * 27. + 14.), 4.);
    let lit = (t * 6.) as usize % 3 == band as usize;
    Some(if lamp {
        (0, if lit { 1. } else { 0.2 })
    } else {
        (1 + band as usize % 2, light)
    })
}

fn team(p: Point2, t: f32) -> Ink {
    let side = if p.0 > 64. { 128. - p.0 } else { p.0 };
    let m = (side, p.1);
    // A note hops from the lead to each teammate and back.
    let leg = (t * 4.) as usize % 4;
    let k = (t * 4.).fract();
    let far = if leg < 2 { 22. } else { 106. };
    let k = if leg.is_multiple_of(2) { k } else { 1. - k };
    let x = 64. + (far - 64.) * k;
    let y = 30. + 14. * k - 22. * (k * PI).sin();
    if panel(p, (x - 7., y - 5.5), (x + 7., y + 5.5), 1.5, 0.) {
        return Some((0, 1.));
    }
    let person = |p: Point2, (cx, cy): Point2, r: f32| {
        let chest = (cx, cy + r * 3.6);
        let wide = r * 2.05;
        if disc(p, (cx, cy), r) {
            Some(ball(p, (cx, cy), r))
        } else if p.1 < chest.1 && oval(p, chest, (wide, r * 2.3)) {
            Some(ball(p, (cx, chest.1 - r * 0.6), wide))
        } else {
            None
        }
    };
    if let Some(light) = person(p, (64., 52.), 15.5) {
        return Some((1, light));
    }
    // A gap keeps the lead apart from the people behind.
    if person(p, (64., 52.), 17.).is_some() {
        return None;
    }
    person(m, (23., 62.), 11.5).map(|light| (2, light))
}

fn ask(p: Point2, t: f32) -> Ink {
    let bob = 1.5 * (t * TAU).sin();
    let p = (p.0, p.1 - bob);
    let hook = ring(p, (64., 41.), 17., 7.5) && (p.0 > 64. || p.1 < 41.);
    let hook = hook || disc(p, (50.8, 41.), 3.7);
    let stem = stroke(p, (64., 54.2), (64., 62.), 3.8);
    let dot = disc(p, (64., 76.), 5.);
    if hook || stem || (dot && (t * 4.).fract() < 0.75) {
        return Some((0, 1.));
    }
    let tail = |grow: f32| {
        let k = (p.1 - 90.) / 28.;
        (0. ..1.).contains(&k) && p.0 > 28. - grow && p.0 < 58. - 30. * k + grow
    };
    let outer = panel(p, (8., 8.), (120., 94.), 20., 0.);
    if !outer && !tail(0.) {
        return None;
    }
    let inner = panel(p, (8., 8.), (120., 94.), 20., -4.5);
    let throat = p.1 < 108. && p.1 > 88. && p.0 > 32.5 && p.0 < 52. - (p.1 - 90.) * 1.07;
    Some(if inner || throat {
        (3, 0.08)
    } else {
        (2, 0.85)
    })
}

fn done(p: Point2, t: f32) -> Ink {
    let c = (64., 64.);
    if stroke(p, (40., 66.), (57., 83.), 6.5) || stroke(p, (57., 83.), (90., 46.), 6.5) {
        return Some((0, 1.));
    }
    if ring(p, c, 50., 6.5) {
        return Some((1, ball(p, c, 50.).max(0.5)));
    }
    if disc(p, c, 43.5) {
        return Some((3, 0.06));
    }
    // Short rays pulse around the badge.
    let angle = (p.1 - 64.).atan2(p.0 - 64.);
    let spoke = (angle * 12. / TAU).round();
    let aim = spoke * TAU / 12.;
    let grow = 3. * (t * TAU * 2. + (spoke.rem_euclid(2.)) * PI).sin();
    let at = |r: f32| (64. + r * aim.cos(), 64. + r * aim.sin());
    stroke(p, at(55.5), at(59. + grow), 1.8).then_some((2, 0.9))
}

/// The ink at a point. `t` runs from 0 to 1 and loops. The lotus draws itself
/// in `lotus`.
pub fn sample(scene: Scene, p: Point2, t: f32) -> Ink {
    match scene {
        Scene::Lotus => None,
        Scene::Read => read(p, t),
        Scene::Search => search(p, t),
        Scene::Plan => plan(p, t),
        Scene::Code => code(p, t),
        Scene::Debug => debug(p, t),
        Scene::Test => test(p, t),
        Scene::Build => build(p, t),
        Scene::Paint => paint(p, t),
        Scene::Write => write(p, t),
        Scene::Data => data(p, t),
        Scene::Team => team(p, t),
        Scene::Ask => ask(p, t),
        Scene::Done => done(p, t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(agent: &str, scene: Scene, steps: Option<(usize, usize)>) -> Shot {
        Shot {
            agent: agent.into(),
            scene,
            steps,
        }
    }

    #[test]
    fn agents_take_turns_and_a_change_of_work_shows_early() {
        let mut shots = vec![
            shot("a", Scene::Code, Some((1, 4))),
            shot("b", Scene::Test, None),
        ];
        let mut stage = Stage::default();
        let run = |stage: &mut Stage, shots: &[Shot], ticks| {
            for _ in 0..ticks {
                stage.advance(shots);
            }
        };
        run(&mut stage, &shots, MORPH);
        assert_eq!((stage.from, stage.shot.scene), (Scene::Lotus, Scene::Code));
        assert_eq!(stage.morph(), 0.);
        run(&mut stage, &shots, HOLD - 1);
        assert_eq!(stage.shot.agent, "a");
        assert!((stage.fill - 0.25).abs() < 0.01);
        shots[0].scene = Scene::Debug;
        run(&mut stage, &shots[..1], 1);
        assert_eq!(stage.shot.scene, Scene::Debug);
        run(&mut stage, &shots, HOLD);
        assert_eq!(stage.shot.agent, "b");
        run(&mut stage, &[], MORPH * 2);
        assert_eq!(stage.shot.scene, Scene::Lotus);
    }

    #[test]
    fn still_frames_show_the_reported_progress() {
        let stage = Stage::still(&[shot("a", Scene::Read, Some((2, 4)))]);
        assert_eq!((stage.morph(), stage.fill), (1., 0.5));
        assert_eq!(Stage::still(&[]).fill, 1.);
    }
}
