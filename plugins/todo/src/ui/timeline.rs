//! The timeline's arithmetic and its drawing: a window of time around now,
//! where a todo's bar lies in it, and the axis above the rows.

use gpui::{App, Div, Hsla, div, linear_color_stop, linear_gradient, prelude::*, px, relative};
use uplink_api::core::time;
use uplink_ui::{appearance, fmt};

use crate::api::{Owner, Todo};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
/// The window reaches back from now by this part of what it shows ahead.
const BEHIND: i64 = 12;
/// How far a bar with no end runs before it has faded out, in window widths.
const OPEN: f64 = 0.1;
/// A tick this close to now, in window widths, gives its label up to now's.
const CROWDED: f32 = 0.055;
const AXIS: f32 = 30.;
const LANE: f32 = 8.;
const BAR: f32 = 6.;
/// A later time of a repeating todo.
const MARK: f32 = 4.;
/// More later times than this in view are drawn as one band.
pub const DENSE: usize = 48;

pub const RANGES: [Range; 5] = [
    Range::new("12 hours", 12 * HOUR, HOUR),
    Range::new("24 hours", DAY, 3 * HOUR),
    Range::new("3 days", 3 * DAY, 12 * HOUR),
    Range::new("7 days", 7 * DAY, DAY),
    Range::new("30 days", 30 * DAY, 7 * DAY),
];
/// The range the timeline opens on.
pub const USUAL: usize = 1;

/// How much time the timeline shows.
pub struct Range {
    pub label: &'static str,
    /// From now to the right edge.
    ahead: i64,
    /// Between two ticks of the axis.
    step: i64,
}

/// The time the timeline shows, now a twelfth of the way in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub start: i64,
    pub end: i64,
    pub now: i64,
}

/// Where a todo's bar lies, in parts of the track's width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub left: f32,
    pub width: f32,
    pub tone: Tone,
    /// It has no end, and fades out.
    pub fades: bool,
}

/// What a row's lane shows at the todo's next time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mark {
    /// The window the person has.
    Bar(Bar),
    /// The moment uplink does it, and whether that failed.
    Point(f32, bool),
    /// It starts past the right edge.
    Off,
}

/// A repeating todo's times after its next, in parts of the track's width.
#[derive(Debug, Clone, PartialEq)]
pub enum Later {
    Points(Vec<f32>),
    /// Too many to tell apart: a band from here to the right edge.
    Band(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// From its deadline to now.
    Late,
    /// It can be done now.
    Open,
    /// It cannot be started yet.
    Ahead,
}

impl Range {
    const fn new(label: &'static str, ahead: i64, step: i64) -> Self {
        Self { label, ahead, step }
    }

    pub fn span(&self, now: i64) -> Span {
        Span {
            start: now - self.ahead / BEHIND,
            end: now + self.ahead,
            now,
        }
    }

    /// The axis's ticks inside `span`, on the local clock: weeks from Monday,
    /// anything shorter from midnight.
    fn ticks(&self, span: Span) -> Vec<i64> {
        let first = if self.step > DAY {
            time::week_start_local(span.start)
        } else {
            time::day_start_local(span.start)
        };
        (0..)
            .map(|i| first + i * self.step)
            .skip_while(|t| *t < span.start)
            .take_while(|t| *t < span.end)
            .collect()
    }
}

impl Span {
    /// Where `at` is, 0 at the left edge and 1 at the right.
    pub fn part(&self, at: i64) -> f32 {
        ((at - self.start) as f64 / (self.end - self.start) as f64) as f32
    }

    /// What the todo's lane shows.
    pub fn mark(&self, todo: &Todo) -> Mark {
        match (todo.owner(), todo.after) {
            (Owner::You, _) => self.bar(todo).map_or(Mark::Off, Mark::Bar),
            (_, Some(at)) if at < self.end => Mark::Point(self.part(at).max(0.), todo.failed),
            _ => Mark::Off,
        }
    }

    /// The person's bar, to when they are late with it; none when it starts
    /// past the right edge.
    pub fn bar(&self, todo: &Todo) -> Option<Bar> {
        let open = ((self.end - self.start) as f64 * OPEN) as i64;
        let (from, to, tone) = match (todo.after, todo.late_at()) {
            (_, Some(late)) if late <= self.now => (late, Some(self.now), Tone::Late),
            (Some(after), late) if after > self.now => (after, late, Tone::Ahead),
            (_, late) => (self.now, late, Tone::Open),
        };
        if from >= self.end {
            return None;
        }
        let left = self.part(from).max(0.);
        let right = self.part(to.unwrap_or(from + open)).min(1.);
        Some(Bar {
            left,
            width: right - left,
            tone,
            fades: to.is_none(),
        })
    }

    /// Where `times`, in order, fall in view.
    pub fn later(&self, times: &[i64]) -> Later {
        let seen: Vec<f32> = times
            .iter()
            .take_while(|t| **t < self.end)
            .map(|t| self.part(*t))
            .collect();
        match seen.first() {
            Some(first) if seen.len() > DENSE => Later::Band(*first),
            _ => Later::Points(seen),
        }
    }

    /// Where the todo's title starts: at its bar, or at the right edge for
    /// one past it.
    pub fn title_at(&self, todo: &Todo) -> f32 {
        let from = todo.after.unwrap_or(self.now).max(self.now);
        self.part(from).min(1.)
    }
}

/// The axis over the rows: a label at each tick, and the time at now.
pub fn axis(range: &Range, span: Span, inset: f32, cx: &App) -> Div {
    let a = appearance::get(cx);
    let now = span.part(span.now);
    let label = |at: f32, color: Hsla, text: String| {
        a.text(div(), &a.base.text_style.mono_meta)
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(at))
            .pl(px(6.))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .text_color(color)
            .child(text)
    };
    let ticks = range
        .ticks(span)
        .into_iter()
        .map(|t| (span.part(t), t))
        // A label runs right of its tick, so one before now needs more room.
        .filter(|(at, _)| (at - now).abs() > CROWDED && *at < 1. - CROWDED)
        .filter(|(at, _)| *at > now || now - at > 2. * CROWDED)
        .map(|(at, t)| label(at, a.base.text.tertiary.0, tick_label(t)));
    div()
        .h(px(AXIS))
        .flex_shrink_0()
        .px(px(inset))
        .border_b_1()
        .border_color(a.frame.panel.hairline.0)
        .child(div().relative().size_full().children(ticks).child(label(
            now,
            a.accent.accent,
            clock(span.now),
        )))
}

/// The tick lines and the now line, drawn under the rows.
pub fn grid(range: &Range, span: Span, inset: f32, cx: &App) -> Div {
    let a = appearance::get(cx);
    let line = |at: f32, width: f32, color: Hsla| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(at))
            .w(px(width))
            .bg(color)
    };
    let hairline = a.frame.panel.hairline.0;
    let ticks = range
        .ticks(span)
        .into_iter()
        .map(|t| line(span.part(t), 1., hairline));
    div().absolute().inset_0().px(px(inset)).child(
        div().relative().size_full().children(ticks).child(line(
            span.part(span.now),
            2.,
            a.accent.line,
        )),
    )
}

/// A row's lane: its mark, and the later times after it.
pub fn lane(mark: Mark, later: &Later, cx: &App) -> Div {
    let a = appearance::get(cx);
    let faint = a.base.text.tertiary.alpha(0.45);
    let at = |left: f32, size: f32| {
        div()
            .absolute()
            .top(px((LANE - size) / 2.))
            .h(px(size))
            .left(relative(left))
            .rounded_full()
    };
    let lane = div().relative().h(px(LANE)).w_full();
    let lane = match later {
        Later::Points(points) => {
            lane.children(points.iter().map(|p| at(*p, MARK).w(px(MARK)).bg(faint)))
        }
        Later::Band(from) => lane.child(at(*from, 2.).right_0().rounded_r_none().bg(faint)),
    };
    match mark {
        Mark::Off => lane,
        Mark::Point(left, failed) => lane.child(at(left, LANE).w(px(LANE)).bg(if failed {
            a.base.status.danger.color.0
        } else {
            a.base.text.secondary.0
        })),
        Mark::Bar(bar) => {
            let color = match bar.tone {
                Tone::Late => a.base.status.danger.color.0,
                Tone::Open => a.accent.accent,
                Tone::Ahead => a.base.text.tertiary.0,
            };
            lane.child(
                at(bar.left, BAR)
                    .w(relative(bar.width))
                    .min_w(px(BAR))
                    .when(bar.left <= 0., |el| el.rounded_l_none())
                    .when(bar.left + bar.width >= 1., |el| el.rounded_r_none())
                    .map(|el| {
                        if bar.fades {
                            el.bg(linear_gradient(
                                90.,
                                linear_color_stop(color, 0.),
                                linear_color_stop(color.alpha(0.), 1.),
                            ))
                        } else {
                            el.bg(color)
                        }
                    }),
            )
        }
    }
}

/// `Fri 24 Oct` at a midnight, else `09:00`.
fn tick_label(at: i64) -> String {
    let full = fmt::at(at);
    let (day, clock) = full.split_once(", ").unwrap_or((&full, ""));
    if time::day_start_local(at) == at {
        day.to_string()
    } else {
        clock.to_string()
    }
}

fn clock(at: i64) -> String {
    let (.., h, m) = time::civil_local(at);
    format!("{h:02}:{m:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noon today, so nothing here crosses midnight unasked.
    fn noon() -> i64 {
        time::day_start_local(time::now_ms()) + 12 * HOUR
    }

    fn todo(after: Option<i64>, before: Option<i64>) -> Todo {
        Todo {
            after,
            before,
            ..Todo::default()
        }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn now_is_a_thirteenth_of_the_way_in() {
        let now = noon();
        let span = RANGES[0].span(now);
        assert_eq!((span.start, span.end), (now - HOUR, now + 12 * HOUR));
        assert!(near(span.part(span.start), 0.));
        assert!(near(span.part(now), 1. / 13.));
        assert!(near(span.part(span.end), 1.));
    }

    #[test]
    fn a_bar_runs_from_when_it_can_start_to_when_it_is_late() {
        let now = noon();
        let span = RANGES[0].span(now);
        let at = |h: i64| span.part(now + h * HOUR);
        let bar = |after: Option<i64>, before: Option<i64>| {
            let after = after.map(|h| now + h * HOUR);
            let before = before.map(|h| now + h * HOUR);
            span.bar(&todo(after, before))
        };

        let b = bar(Some(2), Some(5)).unwrap();
        assert!(near(b.left, at(2)) && near(b.width, at(5) - at(2)));
        assert_eq!((b.tone, b.fades), (Tone::Ahead, false));

        // Started already: it runs from now.
        let b = bar(Some(-3), Some(4)).unwrap();
        assert!(near(b.left, at(0)) && near(b.width, at(4) - at(0)));
        assert_eq!(b.tone, Tone::Open);

        // No end: it fades out a tenth of the window on.
        let b = bar(None, None).unwrap();
        assert!(near(b.left, at(0)) && near(b.width, 0.1));
        assert!(b.fades);

        // Late: from the deadline to now, cut at the left edge.
        let b = bar(None, Some(-6)).unwrap();
        assert!(near(b.left, 0.) && near(b.width, at(0)));
        assert_eq!(b.tone, Tone::Late);

        // Past the right edge it is cut there, or is not drawn at all.
        let b = bar(Some(10), Some(40)).unwrap();
        assert!(near(b.left + b.width, 1.));
        assert_eq!(bar(Some(13), None), None);

        // A start alone runs to the end of its day.
        let b = bar(Some(2), None).unwrap();
        assert!(near(b.left + b.width, at(12)) && !b.fades);
        assert!(near(span.title_at(&todo(Some(now + 13 * HOUR), None)), 1.));
        assert!(near(span.title_at(&todo(Some(now - HOUR), None)), at(0)));
    }

    #[test]
    fn what_uplink_does_is_a_point_and_its_later_times_marks() {
        let now = noon();
        let span = RANGES[0].span(now);
        let run = |at: i64| Todo {
            run: Some("true".into()),
            after: Some(at),
            ..Todo::default()
        };
        assert_eq!(
            span.mark(&run(now + 2 * HOUR)),
            Mark::Point(span.part(now + 2 * HOUR), false)
        );
        // One that failed before the window began sits at its left edge.
        let mut failed = run(now - 5 * HOUR);
        failed.failed = true;
        assert_eq!(span.mark(&failed), Mark::Point(0., true));
        assert_eq!(span.mark(&run(now + 13 * HOUR)), Mark::Off);

        let hourly: Vec<i64> = (3..20).map(|h| now + h * HOUR).collect();
        let Later::Points(points) = span.later(&hourly) else {
            panic!("nine marks are few enough to draw");
        };
        assert_eq!(points.len(), 9);
        assert!(near(points[0], span.part(now + 3 * HOUR)));

        let minutes: Vec<i64> = (1..=DENSE as i64 + 1)
            .map(|m| now + m * 5 * 60_000)
            .collect();
        assert_eq!(span.later(&minutes), Later::Band(span.part(minutes[0])));
    }

    #[test]
    fn ticks_sit_on_the_local_clock() {
        let now = noon() + 20 * 60_000;
        let hours = RANGES[0].ticks(RANGES[0].span(now));
        assert_eq!(hours.len(), 13);
        assert_eq!(hours[0], now - 20 * 60_000);
        assert_eq!(hours[1] - hours[0], HOUR);

        let days = RANGES[3].ticks(RANGES[3].span(now));
        assert_eq!(days.len(), 8);
        assert!(days.iter().all(|t| time::day_start_local(*t) == *t));

        let weeks = RANGES[4].ticks(RANGES[4].span(now));
        assert!(weeks.iter().all(|t| time::week_start_local(*t) == *t));
    }
}
