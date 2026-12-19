//! Orchestrate uses the app icon's petals. Agent scenes fill in as steps finish.
use crate::sketch::{sample, Stage};
use crate::splash::PETALS;
use crate::theme;
use gpui_kit::*;
use std::f32::consts::TAU;
use std::sync::OnceLock;
use store_code_agents::scene::Scene;

const COLUMNS: usize = 100;
const ROWS: usize = 44;
/// One bloom takes about eight seconds.
const CYCLE: usize = 88;
const FONT: f32 = 11.;
const LINE: f32 = 13.;
const OPACITY: f32 = 0.34;
/// Dim the art behind text.
const BEHIND_TEXT: f32 = 0.13;
/// Opacity beside the text.
const BESIDE_TEXT: f32 = 0.4;
/// Min text width beside the art, and space for the art.
pub const TEXT_WIDTH: f32 = 1080.;
pub const ART_WIDTH: f32 = 700.;
/// Lightest to darkest.
const SHADES: [char; 8] = ['.', ':', '-', '=', '+', '*', '%', '#'];
/// Shades for unfinished petals.
const SKETCH: usize = 2;
/// Extra shades for the filled area.
const SOLID: [char; 10] = ['.', ':', '-', '=', '+', '*', 'o', '%', '#', '@'];
/// Background layer.
const PAPER: usize = 3;
/// Keep outlines brighter than the original purple.
const PICTURE: [u32; 4] = [0xffb070, 0xf77983, 0xe56aa5, 0xc07ad0];
/// Ivory center with warm cream petals.
const DONE_PETALS: [u32; PETALS.len()] = [0xfffbed, 0xffefcf, 0xecd6b5, 0xcab394];
const DONE_START: usize = PETALS.len() + PICTURE.len();
/// Shared base of the petals.
const ROOT: (f32, f32) = (64., 108.);

type Point2 = (f32, f32);

/// Glyph and color index.
type Cell = Option<(char, usize)>;

/// Flatten the icon's absolute M, C, Q and Z paths.
fn outline(path: &str) -> Vec<Point2> {
    let mut spaced = String::new();
    for c in path.chars() {
        if c.is_ascii_alphabetic() {
            spaced.extend([' ', c, ' ']);
        } else {
            spaced.push(if c == ',' { ' ' } else { c });
        }
    }
    let mut points: Vec<Point2> = Vec::new();
    let mut command = 'M';
    let mut numbers: Vec<f32> = Vec::new();
    for token in spaced.split_whitespace() {
        let Ok(number) = token.parse::<f32>() else {
            command = token.chars().next().unwrap_or('Z');
            numbers.clear();
            continue;
        };
        numbers.push(number);
        let needed = match command {
            'C' => 6,
            'Q' => 4,
            _ => 2,
        };
        if numbers.len() < needed {
            continue;
        }
        let end = (numbers[needed - 2], numbers[needed - 1]);
        let start = points.last().copied().unwrap_or(end);
        if needed == 2 {
            points.push(end);
        } else {
            for step in 1..=10 {
                let t = step as f32 / 10.;
                let u = 1. - t;
                let at = |axis: usize, from: f32, to: f32| {
                    if needed == 6 {
                        u.powi(3) * from
                            + 3. * u * u * t * numbers[axis]
                            + 3. * u * t * t * numbers[axis + 2]
                            + t.powi(3) * to
                    } else {
                        u * u * from + 2. * u * t * numbers[axis] + t * t * to
                    }
                };
                points.push((at(0, start.0, end.0), at(1, start.1, end.1)));
            }
        }
        numbers.clear();
    }
    points
}

fn outlines() -> &'static [Vec<Point2>; PETALS.len()] {
    static OUTLINES: OnceLock<[Vec<Point2>; PETALS.len()]> = OnceLock::new();
    OUTLINES.get_or_init(|| PETALS.map(|(_, path, _)| outline(path)))
}

fn contains(shape: &[Point2], (x, y): Point2) -> bool {
    let mut inside = false;
    let mut previous = shape[shape.len() - 1];
    for &point in shape {
        if (point.1 > y) != (previous.1 > y) {
            let cross = (previous.0 - point.0) * (y - point.1) / (previous.1 - point.1) + point.0;
            inside ^= x < cross;
        }
        previous = point;
    }
    inside
}

/// Open the center first.
fn bloom(tick: usize, layer: usize) -> f32 {
    let phase = (tick % CYCLE) as f32 / CYCLE as f32 - layer as f32 * 0.05;
    0.5 - 0.5 * (phase * TAU).cos()
}

/// Map the moving petal back to the icon.
fn unsway((x, y): Point2, layer: usize, open: f32) -> Point2 {
    let scale = 0.9 + 0.1 * open;
    // Fold the sides inward.
    let angle = (1. - open) * 0.09 * layer as f32;
    let (sin, cos) = angle.sin_cos();
    let (dx, dy) = ((x - ROOT.0) / scale, (y - ROOT.1) / scale);
    (ROOT.0 + dx * cos + dy * sin, ROOT.1 - dx * sin + dy * cos)
}

/// Give each cell a fixed transition point from 0 to 1.
fn scatter(row: usize, column: usize) -> f32 {
    let mixed = (row * 7919 + column * 104_729) ^ (row * column * 31);
    (mixed.wrapping_mul(2_654_435_761) >> 7) as f32 % 997. / 997.
}

/// Sample how much of the glyph this layer covers.
struct Cover {
    /// Coverage from 0 to 1.
    share: f32,
    /// Offset in icon units.
    pull: Point2,
}

const ACROSS: usize = 3;
const DOWN: usize = 4;

/// Trace the unfinished edge.
fn line_glyph(cover: &Cover) -> char {
    let (x, y) = cover.pull;
    if x.abs() > 2.4 * y.abs() {
        '|'
    } else if y.abs() > 2.4 * x.abs() {
        match (y > 0., cover.share) {
            (true, share) if share < 0.45 => '_',
            (false, share) if share < 0.35 => '\'',
            _ => '-',
        }
    } else if x * y > 0. {
        '/'
    } else {
        '\\'
    }
}

/// Match the filled edge to the glyph's shape.
fn solid_glyph(cover: &Cover) -> char {
    let (x, y) = cover.pull;
    let small = cover.share < 0.4;
    if x.abs() > 2.4 * y.abs() {
        if small {
            '|'
        } else if x > 0. {
            '['
        } else {
            ']'
        }
    } else if y.abs() > 2.4 * x.abs() {
        match (y > 0., small) {
            (true, true) => '_',
            (true, false) => 'o',
            (false, true) => '\'',
            (false, false) => '"',
        }
    } else {
        match (x > 0., y > 0., small) {
            (true, true, true) => '.',
            (false, true, true) => '.',
            (true, false, true) => '`',
            (false, false, true) => '\'',
            (true, true, false) => 'd',
            (false, true, false) => 'b',
            (true, false, false) => 'Y',
            (false, false, false) => 'P',
        }
    }
}

/// Draw one cell. `built` fills it in.
fn picture_cell(scene: Scene, (x, y): Point2, time: f32, built: bool) -> Cell {
    let (wide, tall) = (128. / COLUMNS as f32, 128. / ROWS as f32);
    // Sample past the cell to catch edges between characters.
    let spot = |i: usize, j: usize| {
        let dx = ((i as f32 + 0.5) / ACROSS as f32 - 0.5) * wide * 1.25;
        let dy = ((j as f32 + 0.5) / DOWN as f32 - 0.5) * tall * 1.15;
        (dx, dy)
    };
    let mut inks = [[None; ACROSS]; DOWN];
    let mut counts = [0usize; PAPER + 1];
    let mut light = [0f32; PAPER + 1];
    for (j, row) in inks.iter_mut().enumerate() {
        for (i, ink) in row.iter_mut().enumerate() {
            let (dx, dy) = spot(i, j);
            *ink = sample(scene, (x + dx, y + dy), time).map(|(layer, bright)| {
                counts[layer] += 1;
                light[layer] += bright;
                layer
            });
        }
    }
    let total = ACROSS * DOWN;
    let cover = |wanted: &dyn Fn(usize) -> bool| {
        let (mut count, mut pull) = (0, (0., 0.));
        for (j, row) in inks.iter().enumerate() {
            for (i, ink) in row.iter().enumerate() {
                if ink.is_some_and(wanted) {
                    let (dx, dy) = spot(i, j);
                    count += 1;
                    pull = (pull.0 + dx, pull.1 + dy);
                }
            }
        }
        Cover {
            share: count as f32 / total as f32,
            pull,
        }
    };
    let filled: usize = counts.iter().sum();
    let main = (0..=PAPER).max_by_key(|&layer| (counts[layer], PAPER - layer))?;
    if filled == 0 {
        return None;
    }
    let tone = |layer: usize| layer + PETALS.len();
    // Sweep light across the whole scene.
    let sweep = ((x + y * 0.6) / 110. - time * 2.).rem_euclid(1.);
    let sheen = (1. - (sweep - 0.5).abs() * 7.).max(0.);
    if !built {
        // Sketch the unfinished part.
        if filled * 10 < total * 9 {
            let part = cover(&|_| true);
            return (part.share > 0.15).then(|| (line_glyph(&part), tone(main)));
        }
        let bright = light[main] / counts[main] as f32 + sheen * 0.25;
        let shade = match bright {
            b if b < 0.3 => return None,
            b if b < 0.6 => '.',
            b if b < 0.85 => ':',
            _ => '-',
        };
        return Some((shade, tone(main)));
    }
    if filled * 10 < total * 9 {
        let part = cover(&|_| true);
        return (part.share > 0.12).then(|| (solid_glyph(&part), tone(main)));
    }
    let bright = light[main] / counts[main] as f32;
    let shade = (bright + sheen * 0.22).clamp(0., 1.) * (SOLID.len() - 1) as f32;
    Some((SOLID[shade.round() as usize], tone(main)))
}

fn frame(tick: usize, stage: &Stage) -> Vec<Vec<Cell>> {
    let outlines = outlines();
    let opens: [f32; PETALS.len()] = std::array::from_fn(|layer| bloom(tick, layer));
    let time = (tick % CYCLE) as f32 / CYCLE as f32;
    let morph = stage.morph();
    // Map progress to the visible part of the square.
    let drawn = 120. - 112. * stage.fill;
    (0..ROWS)
        .map(|row| {
            (0..COLUMNS)
                .map(|column| {
                    let x = (column as f32 + 0.5) * 128. / COLUMNS as f32;
                    let y = (row as f32 + 0.5) * 128. / ROWS as f32;
                    let scene = if scatter(row, column) < morph {
                        stage.shot.scene
                    } else {
                        stage.from
                    };
                    let built = stage.fill > 0.99 || y >= drawn;
                    // Keep each scene's colors during transitions.
                    let palette = match scene {
                        Scene::Lotus => 0,
                        Scene::Done => DONE_START,
                        _ => return picture_cell(scene, (x, y), time, built),
                    };
                    // Mirror the left petal.
                    let left = (if x > 64. { 128. - x } else { x }, y);
                    let layer = (0..PETALS.len()).rev().find(|&layer| {
                        let at = if PETALS[layer].2 { left } else { (x, y) };
                        contains(&outlines[layer], unsway(at, layer, opens[layer]))
                    })?;
                    // Move the light out from the base.
                    let distance = ((x - ROOT.0).powi(2) + (y - ROOT.1).powi(2)).sqrt();
                    let wave = 0.5 + 0.5 * (distance * 0.11 - time * TAU * 2. + layer as f32).sin();
                    let range = if built { SHADES.len() } else { SKETCH };
                    let shade = (wave * range as f32) as usize;
                    Some((SHADES[shade.min(range - 1)], palette + layer))
                })
                .collect()
        })
        .collect()
}

fn color(layer: usize) -> Hsla {
    if let Some(petal) = layer.checked_sub(DONE_START) {
        return rgb(DONE_PETALS[petal]).into();
    }
    if let Some(picture) = layer.checked_sub(PETALS.len()) {
        return rgb(PICTURE[picture]).into();
    }
    let hex = PETALS[layer].0.trim_start_matches('#');
    rgb(u32::from_str_radix(hex, 16).unwrap_or(theme::TEXT_FAINT)).into()
}

/// Group adjacent characters by color.
fn line(cells: &[Cell]) -> StyledText {
    let mut text = String::with_capacity(COLUMNS);
    let mut runs: Vec<(std::ops::Range<usize>, usize)> = Vec::new();
    for cell in cells {
        let start = text.len();
        text.push(cell.map_or(' ', |(c, _)| c));
        let Some((_, layer)) = *cell else { continue };
        match runs.last_mut() {
            Some((range, last)) if *last == layer && range.end == start => range.end = text.len(),
            _ => runs.push((start..text.len(), layer)),
        }
    }
    StyledText::new(text).with_highlights(runs.into_iter().map(|(range, layer)| {
        let style = HighlightStyle {
            color: Some(color(layer)),
            ..Default::default()
        };
        (range, style)
    }))
}

/// Backdrop placement.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// No agents yet.
    Alone,
    Behind,
    Beside,
}

/// Give the text all the width the art doesn't need.
pub fn text_width(place: Place, width: f32) -> f32 {
    match place {
        Place::Beside => (width - ART_WIDTH).max(TEXT_WIDTH),
        Place::Alone | Place::Behind => width,
    }
}

/// Center the art beside `text` and let clicks pass through.
pub fn backdrop(tick: usize, stage: &Stage, place: Place, text: f32) -> impl IntoElement {
    let caption = (place == Place::Beside && !stage.shot.agent.is_empty()).then(|| {
        let agent = &stage.shot.agent;
        let doing = stage.shot.scene.label();
        match stage.shot.steps {
            Some((done, total)) => format!("{agent}  ·  {doing}  ·  {done} of {total} steps"),
            None => format!("{agent}  ·  {doing}"),
        }
    });
    let art = div()
        .overflow_hidden()
        .flex()
        .flex_col()
        .items_center()
        .opacity(match place {
            Place::Alone => OPACITY,
            Place::Behind => BEHIND_TEXT,
            Place::Beside => BESIDE_TEXT,
        })
        .font_family(theme::MONO_FONT)
        .text_size(px(FONT))
        .line_height(px(LINE))
        .children(frame(tick, stage).iter().map(|cells| {
            div()
                .flex_none()
                .h(px(LINE))
                .whitespace_nowrap()
                .child(line(cells))
        }));
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .left(px(if place == Place::Beside { text } else { 0. }))
        .overflow_hidden()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .child(art)
        .children(caption.map(|text| {
            div()
                .flex_none()
                .text_xs()
                .text_color(rgb(theme::TEXT_FAINT))
                .child(text)
        }))
}

/// Hold the lotus open for reduced motion.
pub const STILL: usize = CYCLE / 2;

#[cfg(test)]
mod tests {
    use super::{text_width, Place, ART_WIDTH, TEXT_WIDTH};
    use super::{Cell, COLUMNS, CYCLE, PETALS, ROWS, SOLID, STILL};

    #[test]
    fn text_takes_the_width_the_art_leaves() {
        assert_eq!(text_width(Place::Beside, 2400.), 2400. - ART_WIDTH);
        assert_eq!(
            text_width(Place::Beside, TEXT_WIDTH + ART_WIDTH),
            TEXT_WIDTH
        );
        assert_eq!(text_width(Place::Behind, 1500.), 1500.);
        assert_eq!(text_width(Place::Alone, 900.), 900.);
    }
    use crate::sketch::Stage;
    use store_code_agents::scene::{Scene, Shot};

    fn frame(tick: usize) -> Vec<Vec<Cell>> {
        super::frame(tick, &Stage::still(&[]))
    }

    fn picture(scene: Scene, steps: Option<(usize, usize)>, tick: usize) -> Vec<Vec<Cell>> {
        let agent = "a".into();
        let shot = Shot {
            agent,
            scene,
            steps,
        };
        super::frame(tick, &Stage::still(&[shot]))
    }

    #[test]
    fn finished_agents_use_the_same_bloom_in_cream() {
        for tick in [0, CYCLE / 4, STILL] {
            let done = picture(Scene::Done, None, tick);
            for (normal, finished) in frame(tick)
                .into_iter()
                .flatten()
                .zip(done.into_iter().flatten())
            {
                assert_eq!(
                    finished,
                    normal.map(|(c, layer)| (c, super::DONE_START + layer))
                );
            }
        }
        for (layer, hex) in super::DONE_PETALS.into_iter().enumerate() {
            let cream = super::color(super::DONE_START + layer);
            assert_eq!(cream, gpui_kit::Hsla::from(gpui_kit::rgb(hex)));
            assert_ne!(cream, super::color(layer));
            let [_, red, green, blue] = hex.to_be_bytes();
            assert!(red >= green && green > blue && blue >= 0x90);
        }
    }

    #[test]
    fn every_scene_is_visible_distinct_and_loops() {
        let mut seen = Vec::new();
        for scene in Scene::ALL {
            let art = picture(scene, None, STILL);
            let count = art.iter().flatten().flatten().count();
            assert!((400..3600).contains(&count), "{scene:?} has {count} cells");
            assert_eq!(picture(scene, None, 5), picture(scene, None, 5 + CYCLE));
            assert!(!seen.contains(&art), "{scene:?} repeats");
            seen.push(art);
        }
    }

    /// Set `ART_DUMP` to a file path and run with `--ignored` to inspect the frames.
    #[test]
    #[ignore]
    fn dump_pictures() {
        let Ok(path) = std::env::var("ART_DUMP") else {
            return;
        };
        let mut out = String::new();
        for scene in Scene::ALL {
            for (steps, tick) in [((1, 3), 0), ((2, 3), CYCLE / 3), ((3, 3), CYCLE * 2 / 3)] {
                out += &format!("= {scene:?} {} of {}\n", steps.0, steps.1);
                for row in picture(scene, Some(steps), tick) {
                    for cell in row {
                        let (c, tone) = cell.unwrap_or((' ', 0));
                        out.push(c);
                        out.push(char::from_digit(tone as u32, 16).unwrap());
                    }
                    out.push('\n');
                }
            }
        }
        for scene in [Scene::Read, Scene::Build, Scene::Debug] {
            for step in 0..12 {
                out += &format!("= Motion{scene:?} {step}\n");
                for row in picture(scene, None, CYCLE * step / 12) {
                    for cell in row {
                        let (c, tone) = cell.unwrap_or((' ', 0));
                        out.push(c);
                        out.push(char::from_digit(tone as u32, 16).unwrap());
                    }
                    out.push('\n');
                }
            }
        }
        std::fs::write(path, out).unwrap();
        for scene in Scene::ALL {
            let start = std::time::Instant::now();
            for tick in 0..CYCLE {
                std::hint::black_box(picture(scene, Some((1, 2)), tick));
            }
            println!("{scene:?} {:?} a frame", start.elapsed() / CYCLE as u32);
        }
    }

    #[test]
    fn every_scene_keeps_moving_at_any_progress() {
        for scene in Scene::ALL {
            for steps in [None, Some((0, 4)), Some((2, 4)), Some((4, 4))] {
                for tick in 0..CYCLE {
                    let still = picture(scene, steps, tick) == picture(scene, steps, tick + 3);
                    assert!(!still, "{scene:?} stops at {tick} with {steps:?}");
                }
            }
        }
    }

    #[test]
    fn finished_steps_fill_the_picture_from_the_bottom() {
        let dense = |done| {
            let art = picture(Scene::Build, Some((done, 4)), STILL);
            let row = |r: &Vec<Cell>| {
                r.iter()
                    .flatten()
                    .filter(|c| SOLID[2..].contains(&c.0) && !"-".contains(c.0))
                    .count()
            };
            let counts: Vec<_> = art.iter().map(row).collect();
            let top: usize = counts[..ROWS / 2].iter().sum();
            (top, counts.iter().sum::<usize>())
        };
        assert_eq!(dense(0).1, 0);
        assert_eq!(dense(1).0, 0);
        assert!(dense(1).1 > 0 && dense(2).1 > dense(1).1 && dense(4).1 > dense(2).1);
    }

    fn layers(tick: usize) -> Vec<Vec<Option<usize>>> {
        let petal = |cell: Cell| cell.map(|(_, layer)| layer);
        let row = |cells: Vec<Cell>| cells.into_iter().map(petal).collect();
        frame(tick).into_iter().map(row).collect()
    }

    #[test]
    fn every_petal_shows_and_the_flower_is_symmetric() {
        let open = layers(STILL);
        for layer in 0..PETALS.len() {
            let count = open.iter().flatten().filter(|c| **c == Some(layer)).count();
            assert!(count > 20, "layer {layer} has {count} cells");
        }
        for row in &open {
            let side: Vec<_> = row.iter().filter(|c| c.is_some_and(|l| l > 0)).collect();
            assert_eq!(side.len() % 2, 0);
        }
    }

    #[test]
    fn the_flower_moves_loops_and_keeps_its_size() {
        assert_ne!(frame(0), frame(CYCLE / 4));
        assert_ne!(layers(0), layers(STILL));
        assert_eq!(frame(3), frame(3 + CYCLE));
        for tick in 0..CYCLE {
            let frame = frame(tick);
            assert_eq!(frame.len(), ROWS);
            assert!(frame.iter().all(|row| row.len() == COLUMNS));
        }
    }
}
