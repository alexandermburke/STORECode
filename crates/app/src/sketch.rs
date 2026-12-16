//! The pictures the text-art lotus turns into while agents work. Shapes live
//! in the icon's 128 unit square. Details stay above about four units, since
//! one character covers 1.5 by 3.4 units.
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

fn disc((x, y): Point2, (cx, cy): Point2, r: f32) -> bool {
    (x - cx).powi(2) + (y - cy).powi(2) < r * r
}

fn ring(p: Point2, c: Point2, r: f32, width: f32) -> bool {
    disc(p, c, r) && !disc(p, c, r - width)
}

fn rect((x, y): Point2, (x0, y0): Point2, (x1, y1): Point2) -> bool {
    x >= x0 && x < x1 && y >= y0 && y < y1
}

/// A thick line with round ends.
fn stroke((x, y): Point2, a: Point2, b: Point2, r: f32) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let along = ((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy).max(0.001);
    let along = along.clamp(0., 1.);
    disc((x, y), (a.0 + dx * along, a.1 + dy * along), r)
}

/// The color layer at a point, or nothing outside the picture. `t` runs from
/// 0 to 1 and loops. The lotus draws itself in `lotus`.
pub fn sample(scene: Scene, p: Point2, t: f32) -> Option<usize> {
    let (x, y) = p;
    let wave = (t * TAU).sin();
    // Mirrored shapes are described on the left side.
    let side = if x > 64. { 128. - x } else { x };
    let m = (side, y);
    let layers: &[(bool, usize)] = &match scene {
        Scene::Lotus => return None,
        Scene::Read => {
            let top = 42. - 10. * (PI * (side - 8.) / 54.).sin();
            let page = (8. ..62.).contains(&side) && y > top && y < top + 60.;
            let line = ((y - top) / 8.5) as usize;
            let text = page && line % 2 == 1 && (14. ..56.).contains(&side);
            let at = (t * 6.) as usize;
            let now = line / 2 == at % 3 && (x > 64.) == (at >= 3);
            [(text && now, 0), (text, 1), (page, 3)].to_vec()
        }
        Scene::Search => {
            let c = (52. + 8. * (t * TAU).cos(), 50. + 6. * wave);
            let handle = stroke(p, (c.0 + 26., c.1 + 26.), (c.0 + 52., c.1 + 52.), 7.);
            let line = disc(p, c, 25.) && (y / 8.).rem_euclid(2.) < 1.;
            [(ring(p, c, 36., 8.), 0), (handle, 2), (line, 3)].to_vec()
        }
        Scene::Plan => {
            let row = ((y - 18.) / 24.).floor();
            let top = 18. + row * 24.;
            let here = (0. ..4.).contains(&row) && y < top + 15.;
            let ticked = t * 5. > row + 0.5;
            let mark = here && rect(p, (16., top), (36., top + 15.));
            let hollow = rect(p, (20., top + 4.), (32., top + 11.));
            let bar = here && rect(p, (46., top + 3.), (112., top + 12.));
            [
                (mark && ticked, 0),
                (mark && !hollow, 3),
                (bar, if ticked { 1 } else { 2 }),
            ]
            .to_vec()
        }
        Scene::Code => {
            let out = 2. + 2. * wave;
            let (tip, end) = (14. - out, 38. - out);
            let bracket =
                stroke(m, (end, 34.), (tip, 62.), 5.) || stroke(m, (tip, 62.), (end, 90.), 5.);
            let slash = stroke(p, (75., 28.), (53., 96.), 5.);
            let caret = rect(p, (48., 108.), (80., 115.)) && (t * 8.).fract() < 0.5;
            [(slash, 0), (bracket, 1), (caret, 2)].to_vec()
        }
        Scene::Debug => {
            let step = 3. * (t * TAU * 4.).sin();
            let body = ((x - 64.) / 24.).powi(2) + ((y - 76.) / 34.).powi(2) < 1.;
            let legs = (0..3).any(|i| {
                let i = i as f32;
                let sway = if i == 1. { -step } else { step };
                stroke(m, (44., 60. + 15. * i), (16., 48. + 26. * i + sway), 3.5)
            });
            let feeler = stroke(m, (58., 28.), (44., 12.), 3.);
            [
                (disc(p, (64., 36.), 14.), 0),
                (body && side > 61., 3),
                (body, 1),
                (legs || feeler, 2),
            ]
            .to_vec()
        }
        Scene::Test => {
            let half = 11. + (y - 50.).max(0.) * 0.6;
            let reach = (x - 64.).abs();
            let glass = reach < half && (18. ..112.).contains(&y);
            let liquid = glass && y > 76. + 3. * (x * 0.14 + t * TAU * 2.).sin();
            let bubble = (0..3).any(|i| {
                let i = i as f32;
                let rise = (t * 2. + i / 3.).fract();
                disc(p, (52. + 12. * i, 106. - 70. * rise), 4.5)
            });
            let rim = rect(p, (48., 12.), (80., 20.));
            let wall = glass && (reach > half - 6. || y > 106.);
            [(glass && bubble, 1), (liquid, 0), (rim || wall, 2)].to_vec()
        }
        Scene::Build => {
            let (dx, dy) = (x - 64., y - 64.);
            let r = (dx * dx + dy * dy).sqrt();
            // Two teeth per loop, so the turn repeats without a jump.
            let angle = dy.atan2(dx) + t * TAU / 4.;
            let tooth = (angle * 8.).cos() > 0.;
            [
                (r > 40. && r < 54. && tooth, 0),
                (r <= 40. && r > 27., 1),
                (r <= 27. && r > 16., 2),
            ]
            .to_vec()
        }
        Scene::Paint => {
            let inside = rect(p, (16., 26.), (112., 102.));
            let frame = rect(p, (10., 20.), (118., 108.)) && !inside;
            let sun = disc(p, (88., 48. + 4. * wave), 10.);
            let near = y > 62. + (x - 46.).abs() * 0.9;
            let far = y > 74. + (x - 84.).abs() * 0.8;
            [
                (frame, 3),
                (inside && near, 1),
                (inside && far, 2),
                (sun, 0),
            ]
            .to_vec()
        }
        Scene::Write => {
            let at = t * 5.;
            let row = ((y - 24.) / 18.).floor();
            let top = 24. + row * 18.;
            let end = 34. + 56. * (at - row).clamp(0., 1.);
            let ink = (0. ..5.).contains(&row) && rect(p, (34., top), (end, top + 7.));
            let tip = (34. + 56. * at.fract(), 28. + 18. * at.floor());
            let pencil = stroke(p, (tip.0 + 3., tip.1 - 3.), (tip.0 + 24., tip.1 - 26.), 4.5);
            let page = rect(p, (22., 10.), (102., 118.));
            let edge = page && !rect(p, (27., 15.), (97., 113.));
            [(pencil, 0), (ink, 1), (edge, 3)].to_vec()
        }
        Scene::Data => {
            let reach = (x - 64.) / 42.;
            let curve = 9. * (1. - reach * reach).max(0.).sqrt();
            let deep = y - curve - 10.;
            let band = (deep / 32.).floor();
            let disk = reach.abs() < 1. && (0. ..3.).contains(&band) && deep - band * 32. < 26.;
            let lit = (t * 3.) as usize == band.max(0.) as usize;
            let color = if lit { 0 } else { 1 + band.max(0.) as usize };
            [(disk, color.min(3))].to_vec()
        }
        Scene::Team => {
            let corners = [(22., 28.), (106., 28.), (106., 100.), (22., 100.)];
            let center = (64., 64.);
            let link = corners.iter().any(|c| stroke(p, center, *c, 2.5));
            let at = (t * 4.) as usize % 4;
            let go = (t * 4.).fract();
            let to = corners[at];
            let note = (64. + (to.0 - 64.) * go, 64. + (to.1 - 64.) * go);
            [
                (disc(p, center, 14.) || disc(p, note, 6.), 0),
                (corners.iter().any(|c| disc(p, *c, 11.)), 1),
                (link, 3),
            ]
            .to_vec()
        }
        Scene::Ask => {
            let outer = rect(p, (12., 12.), (116., 96.));
            let edge = outer && !rect(p, (17., 18.), (111., 90.));
            let tail = stroke(p, (40., 94.), (28., 114.), 5.);
            let hook = ring(p, (64., 40.), 16., 7.) && (x > 64. || y < 40.);
            let stem = stroke(p, (64., 54.), (64., 62.), 3.8);
            let dot = disc(p, (64., 77.), 5.) && (t * 4.).fract() < 0.7;
            [(hook || stem || dot, 0), (edge || tail, 2)].to_vec()
        }
        Scene::Done => {
            let mark =
                stroke(p, (38., 66.), (56., 84.), 7.) || stroke(p, (56., 84.), (90., 44.), 7.);
            [(mark, 0), (ring(p, (64., 64.), 56. + 2. * wave, 8.), 2)].to_vec()
        }
    };
    layers.iter().find(|(hit, _)| *hit).map(|(_, layer)| *layer)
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
