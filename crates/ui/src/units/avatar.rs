//! A unit's creature and a person's silhouette, both drawn from a name so they
//! look the same every time.

use std::f32::consts::TAU;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, Canvas, ElementId, Hsla, PathBuilder, Pixels,
    Point, Window, canvas, div, hsla, linear_color_stop, linear_gradient, point, prelude::*, px,
    white,
};
use uplink_api::Lane;

use crate::{appearance, widgets};

const MORPH: Duration = Duration::from_millis(1800);

/// The unit's creature. While `live` names its animation and gives the
/// colour of its outline, it changes shape, hops, looks around and glows.
/// `asleep`, and still, it shuts its eyes, snores and drools.
pub(super) fn blob(
    slug: &str,
    size: f32,
    live: Option<(ElementId, Hsla)>,
    asleep: bool,
    cx: &App,
) -> AnyElement {
    let shape = Blob::new(slug);
    let el = div().size(px(size)).flex_shrink_0();
    match live.filter(|_| widgets::moving(cx)) {
        Some((id, ring)) => el
            .with_animation(id, Animation::new(MORPH).repeat(), move |el, delta| {
                el.child(shape.clone().canvas(delta, Some(ring), false))
            })
            .into_any_element(),
        None => el.child(shape.canvas(0., None, asleep)).into_any_element(),
    }
}

/// Head and shoulders in the person's colour on a disc of it.
pub(super) fn person(who: &str, cx: &App) -> Canvas<()> {
    let color = match who {
        "you" => appearance::get(cx).lane(Lane::YourTurn),
        _ => hsla((250. + (fnv(who) % 60) as f32) / 360., 0.5, 0.5, 1.),
    };
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let at = scaled(bounds);
            fill(window, circle(&at, (50., 50.), 50.), color.alpha(0.22));
            fill(window, circle(&at, (50., 38.), 17.), color);
            let mut body = PathBuilder::fill();
            body.move_to(at((9., 78.7)));
            body.cubic_bezier_to(at((50., 60.)), at((16., 64.)), at((32., 60.)));
            body.cubic_bezier_to(at((91., 78.7)), at((68., 60.)), at((84., 64.)));
            let r = at((50., 50.)) - at((0., 0.));
            body.arc_to(r, px(0.), false, true, at((9., 78.7)));
            body.close();
            fill(window, body, color);
        },
    )
    .size_full()
}

/// Points around the centre at seeded radii, a second set to morph towards,
/// and a seeded face.
#[derive(Clone)]
struct Blob {
    hue: f32,
    from: Vec<(f32, f32)>,
    to: Vec<(f32, f32)>,
    eye_y: f32,
    eye_dx: f32,
    eye_r: f32,
    /// Where each pupil looks, in turns.
    looks: [f32; 2],
    mouth: Mouth,
    mouth_y: f32,
    mouth_w: f32,
}

#[derive(Clone, Copy)]
enum Mouth {
    Smile,
    Oh,
    Flat,
    Wavy,
    Grin,
}

impl Blob {
    fn new(key: &str) -> Self {
        let mut rng = Rng(fnv(key));
        let hue = rng.next();
        let n = 5 + (rng.next() * 3.) as usize;
        let mut ring = || -> Vec<(f32, f32)> {
            (0..n)
                .map(|i| {
                    let angle = i as f32 / n as f32 * TAU;
                    let radius = 32. + 14. * rng.next();
                    (50. + radius * angle.cos(), 50. + radius * angle.sin())
                })
                .collect()
        };
        let from = ring();
        let to = ring();
        Self {
            hue,
            from,
            to,
            eye_y: 38. + 6. * rng.next(),
            eye_dx: 12. + 5. * rng.next(),
            eye_r: 8. + 4. * rng.next(),
            looks: [rng.next(), rng.next()],
            mouth: [
                Mouth::Smile,
                Mouth::Oh,
                Mouth::Flat,
                Mouth::Wavy,
                Mouth::Grin,
            ][(rng.next() * 5.) as usize % 5],
            mouth_y: 64. + 5. * rng.next(),
            mouth_w: 12. + 10. * rng.next(),
        }
    }

    /// `delta` runs 0 to 1 over one animation cycle; `ring` outlines the body.
    fn canvas(self, delta: f32, ring: Option<Hsla>, asleep: bool) -> Canvas<()> {
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let hop = if ring.is_some() {
                    -6. * (delta * TAU * 2.).sin().abs()
                } else {
                    0.
                };
                let scale = scaled(bounds);
                let at = |(x, y): (f32, f32)| scale((x, y + hop));
                let unit = f32::from(bounds.size.width) / 100.;
                let t = (1. - (delta * TAU).cos()) / 2.;
                let pts: Vec<(f32, f32)> = (self.from.iter().zip(&self.to))
                    .map(|(a, b)| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t))
                    .collect();
                let light = hsla(self.hue, 0.8, 0.64, 1.);
                let deep = hsla((self.hue + 55. / 360.) % 1., 0.7, 0.46, 1.);
                fill(
                    window,
                    outline(&at, &pts, PathBuilder::fill()),
                    linear_gradient(
                        135.,
                        linear_color_stop(light, 0.),
                        linear_color_stop(deep, 1.),
                    ),
                );
                if let Some(ring) = ring {
                    for (width, alpha) in [(18., 0.3 * t), (7., 0.5 + 0.5 * t)] {
                        let width = px((width * unit).max(2.));
                        fill(
                            window,
                            outline(&at, &pts, PathBuilder::stroke(width)),
                            ring.alpha(alpha),
                        );
                    }
                }
                let ink = hsla(self.hue, 0.5, 0.14, 1.);
                let stroke = |w: f32| PathBuilder::stroke(px((w * unit).max(1.)));
                if asleep {
                    sleep(window, &at, &stroke, &self, ink);
                    return;
                }
                for (side, look) in [(-1., self.looks[0]), (1., self.looks[1])] {
                    let centre = (50. + side * self.eye_dx, self.eye_y);
                    fill(window, circle(&at, centre, self.eye_r), white());
                    let spin = if ring.is_some() { delta * side } else { 0. };
                    let (sin, cos) = ((look + spin) * TAU).sin_cos();
                    let reach = self.eye_r * 0.45;
                    let pupil = (centre.0 + reach * cos, centre.1 + reach * sin);
                    fill(window, circle(&at, pupil, self.eye_r * 0.5), ink);
                }
                let (y, half) = (self.mouth_y, self.mouth_w / 2.);
                let stroke = || stroke(4.);
                let mouth = match self.mouth {
                    Mouth::Oh => circle(&at, (50., y + 2.), 4. + half / 4.),
                    Mouth::Smile => {
                        let mut path = stroke();
                        path.move_to(at((50. - half, y)));
                        path.curve_to(at((50. + half, y)), at((50., y + 10.)));
                        path
                    }
                    Mouth::Flat => {
                        let mut path = stroke();
                        path.move_to(at((50. - half, y + 2.)));
                        path.line_to(at((50. + half, y + 2.)));
                        path
                    }
                    Mouth::Wavy => {
                        let mut path = stroke();
                        let step = self.mouth_w / 4.;
                        path.move_to(at((50. - half, y + 2.)));
                        for i in 1..=4 {
                            let x = 50. - half + step * i as f32;
                            let dip = if i % 2 == 0 { -4. } else { 4. };
                            path.curve_to(at((x, y + 2.)), at((x - step / 2., y + 2. + dip)));
                        }
                        path
                    }
                    Mouth::Grin => {
                        let mut path = PathBuilder::fill();
                        path.move_to(at((50. - half, y)));
                        path.curve_to(at((50. + half, y)), at((50., y + 18.)));
                        path.close();
                        path
                    }
                };
                fill(window, mouth, ink);
            },
        )
        .size_full()
    }
}

/// Shut eyes, a small open mouth with a drop of drool, and zzz off the top
/// right.
fn sleep(
    window: &mut Window,
    at: &impl Fn((f32, f32)) -> Point<Pixels>,
    stroke: &impl Fn(f32) -> PathBuilder,
    b: &Blob,
    ink: Hsla,
) {
    for side in [-1., 1.] {
        let (x, y, r) = (50. + side * b.eye_dx, b.eye_y, b.eye_r);
        let mut lid = stroke(4.);
        lid.move_to(at((x - r, y)));
        lid.curve_to(at((x + r, y)), at((x, y + r)));
        fill(window, lid, ink);
    }
    let y = b.mouth_y + 2.;
    fill(window, circle(at, (50., y), 4.), ink);
    let drool = hsla(0.55, 0.85, 0.78, 1.);
    let mut drip = stroke(2.5);
    drip.move_to(at((52.5, y + 2.)));
    drip.line_to(at((54., y + 10.)));
    fill(window, drip, drool);
    fill(window, circle(at, (54., y + 12.), 3.), drool);
    for (x, y, s) in [(60., 30., 7.), (71., 17., 9.), (84., 1., 11.)] {
        for (w, color) in [(5.5, white()), (2.5, ink)] {
            let mut z = stroke(w);
            z.move_to(at((x, y)));
            z.line_to(at((x + s, y)));
            z.line_to(at((x, y + s)));
            z.line_to(at((x + s, y + s)));
            fill(window, z, color);
        }
    }
}

/// mulberry32: small, seeded, and the same on every machine.
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let a = self.0;
        let mut t = (a ^ (a >> 15)).wrapping_mul(1 | a);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        ((t ^ (t >> 14)) as f64 / 4_294_967_296.) as f32
    }
}

fn fnv(s: &str) -> u32 {
    s.bytes().fold(2_166_136_261, |h, b| {
        (h ^ b as u32).wrapping_mul(16_777_619)
    })
}

/// Maps a 100×100 drawing onto `bounds`.
fn scaled(bounds: Bounds<Pixels>) -> impl Fn((f32, f32)) -> Point<Pixels> {
    let s = f32::from(bounds.size.width) / 100.;
    move |(x, y)| bounds.origin + point(px(x * s), px(y * s))
}

fn circle(at: &impl Fn((f32, f32)) -> Point<Pixels>, (x, y): (f32, f32), r: f32) -> PathBuilder {
    let radii = at((r, r)) - at((0., 0.));
    let mut path = PathBuilder::fill();
    path.move_to(at((x - r, y)));
    path.arc_to(radii, px(0.), false, true, at((x + r, y)));
    path.arc_to(radii, px(0.), false, true, at((x - r, y)));
    path.close();
    path
}

/// A smooth closed curve through `pts`.
fn outline(
    at: &impl Fn((f32, f32)) -> Point<Pixels>,
    pts: &[(f32, f32)],
    mut path: PathBuilder,
) -> PathBuilder {
    let n = pts.len();
    path.move_to(at(pts[0]));
    for i in 0..n {
        let (p0, p1, p2, p3) = (
            pts[(i + n - 1) % n],
            pts[i],
            pts[(i + 1) % n],
            pts[(i + 2) % n],
        );
        path.cubic_bezier_to(
            at(p2),
            at((p1.0 + (p2.0 - p0.0) / 6., p1.1 + (p2.1 - p0.1) / 6.)),
            at((p2.0 - (p3.0 - p1.0) / 6., p2.1 - (p3.1 - p1.1) / 6.)),
        );
    }
    path.close();
    path
}

fn fill(window: &mut Window, path: PathBuilder, color: impl Into<gpui::Background>) {
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}
