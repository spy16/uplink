//! A unit's blob and a person's silhouette, both drawn from a name so they
//! look the same every time.

use std::f32::consts::TAU;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, Canvas, ElementId, PathBuilder, Pixels,
    Point, Window, canvas, div, hsla, linear_color_stop, linear_gradient, point, prelude::*, px,
    white,
};
use uplink_api::Lane;

use crate::{appearance, widgets};

const MORPH: Duration = Duration::from_millis(2600);

/// The unit's blob, which changes shape while `live` names its animation.
pub(super) fn blob(slug: &str, size: f32, live: Option<ElementId>, cx: &App) -> AnyElement {
    let shape = Blob::new(slug);
    let el = div().size(px(size)).flex_shrink_0();
    match live.filter(|_| widgets::moving(cx)) {
        Some(id) => el
            .with_animation(id, Animation::new(MORPH).repeat(), move |el, delta| {
                el.child(shape.clone().canvas((1. - (delta * TAU).cos()) / 2.))
            })
            .into_any_element(),
        None => el.child(shape.canvas(0.)).into_any_element(),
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

/// Points around the centre at seeded radii; a second set to morph towards.
#[derive(Clone)]
struct Blob {
    hue: f32,
    from: Vec<(f32, f32)>,
    to: Vec<(f32, f32)>,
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
                    let radius = 30. + 16. * rng.next();
                    (50. + radius * angle.cos(), 50. + radius * angle.sin())
                })
                .collect()
        };
        let from = ring();
        let to = ring();
        Self { hue, from, to }
    }

    /// `t` 0 draws `from`, 1 draws `to`.
    fn canvas(self, t: f32) -> Canvas<()> {
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let at = scaled(bounds);
                let pts: Vec<(f32, f32)> = (self.from.iter().zip(&self.to))
                    .map(|(a, b)| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t))
                    .collect();
                let n = pts.len();
                let mut path = PathBuilder::fill();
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
                let light = hsla(self.hue, 0.8, 0.64, 1.);
                let deep = hsla((self.hue + 55. / 360.) % 1., 0.7, 0.46, 1.);
                fill(
                    window,
                    path,
                    linear_gradient(
                        135.,
                        linear_color_stop(light, 0.),
                        linear_color_stop(deep, 1.),
                    ),
                );
                let shine: Vec<Point<Pixels>> = (0..24)
                    .map(|i| {
                        let (s, c) = (i as f32 / 24. * TAU).sin_cos();
                        let (x, y) = (10. * c, 5.5 * s);
                        let (rs, rc) = (-30f32).to_radians().sin_cos();
                        at((38. + x * rc - y * rs, 33. + x * rs + y * rc))
                    })
                    .collect();
                let mut gloss = PathBuilder::fill();
                gloss.add_polygon(&shine, true);
                fill(window, gloss, white().alpha(0.4));
            },
        )
        .size_full()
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

fn fill(window: &mut Window, path: PathBuilder, color: impl Into<gpui::Background>) {
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}
