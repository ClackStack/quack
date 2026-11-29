//! Custom `iced::widget::canvas` visual instruments for the Field Guide world:
//!
//! - [`PondRipple`]: subtle 1px repeating water-ripple texture layered behind pond rails.
//! - [`WelcomePond`]: the Welcome screen's radial cyan/teal pool with elliptical ripples.
//! - [`Waterline`]: the 3px context fill bar running beneath the workspace header.
//! - [`ContextGauge`]: the right rail's 12px pill gauge with a 2px dashed vermilion pruning tick.
//! - [`PlanRiver`]: the duck-on-water progress river (`_(•)>` with rippling wake and dotted water ahead).
//! - [`UsageSparkline`]: interactive per-request stacked bars (cached, fresh, output) with hover readout.

use iced::widget::canvas::{self, Action, Event, Frame, Geometry, LineDash, Path, Stroke, Text};
use iced::{
    Color, Element, Fill, Point, Rectangle, Renderer, Size, Theme, alignment, color, mouse,
};

use crate::assets::fonts;
use crate::theme::Tokens;

// ---------------------------------------------------------------------------
// Pond Water Ripple Texture (`DESIGN.md`: 1px ripples at 4px pitch)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct PondRipple {
    pub tokens: Tokens,
}

impl<Message> canvas::Program<Message> for PondRipple {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), self.tokens.cloth);

        let light = Color::from_rgba(
            1.0,
            1.0,
            1.0,
            if self.tokens.is_dark { 0.022 } else { 0.032 },
        );
        let dark = Color::from_rgba(0.0, 0.0, 0.0, if self.tokens.is_dark { 0.14 } else { 0.08 });

        let mut y = 0.0_f32;
        let mut alt = false;
        while y < bounds.height {
            frame.fill_rectangle(
                Point::new(0.0, y),
                Size::new(bounds.width, 1.0),
                if alt { light } else { dark },
            );
            y += 4.0;
            alt = !alt;
        }
        vec![frame.into_geometry()]
    }
}

pub fn pond_ripple<'a, Message: 'a>(tokens: Tokens) -> Element<'a, Message> {
    canvas::Canvas::new(PondRipple { tokens })
        .width(Fill)
        .height(Fill)
        .into()
}

// ---------------------------------------------------------------------------
// Welcome Pond (the single gradient-as-illustration exception)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct WelcomePond {
    pub dark: bool,
    pub phase: f32,
}

impl<Message> canvas::Program<Message> for WelcomePond {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;

        let (outer, mid, inner, border_col, ripple_alpha) = if self.dark {
            (
                color!(0x103f53),
                color!(0x1b617c),
                color!(0x2a83a5),
                Color::from_rgba(0.478, 0.831, 0.925, 0.30),
                0.24_f32,
            )
        } else {
            (
                color!(0x1d9ac5),
                color!(0x4ec4e9),
                color!(0x82e4fa),
                Color::from_rgba(1.0, 1.0, 1.0, 0.65),
                0.34_f32,
            )
        };

        let bg_rect = Path::rounded_rectangle(Point::ORIGIN, Size::new(w, h), 24.0.into());
        frame.fill(&bg_rect, outer);

        let center = Point::new(w * 0.42, h * 0.38);
        for (scale, col, alpha) in [(0.92, mid, 0.85), (0.68, inner, 0.72), (0.42, inner, 0.55)] {
            let mut b = canvas::path::Builder::new();
            b.ellipse(canvas::path::arc::Elliptical {
                center,
                radii: iced::Vector::new(w * 0.58 * scale, h * 0.56 * scale),
                rotation: iced::Radians(0.0),
                start_angle: iced::Radians(0.0),
                end_angle: iced::Radians(std::f32::consts::TAU),
            });
            frame.fill(&b.build(), Color { a: alpha, ..col });
        }

        let pulse = (self.phase.sin() * 0.5 + 0.5) * 4.0;
        let ripple_center = Point::new(w * 0.30, h * 0.64);
        for (rx, ry, alpha) in [
            (58.0 + pulse, 22.0 + pulse * 0.4, ripple_alpha),
            (94.0 + pulse * 1.4, 36.0 + pulse * 0.55, ripple_alpha * 0.55),
        ] {
            let mut b = canvas::path::Builder::new();
            b.ellipse(canvas::path::arc::Elliptical {
                center: ripple_center,
                radii: iced::Vector::new(rx, ry),
                rotation: iced::Radians(0.0),
                start_angle: iced::Radians(0.0),
                end_angle: iced::Radians(std::f32::consts::TAU),
            });
            frame.stroke(
                &b.build(),
                Stroke::default()
                    .with_width(1.5)
                    .with_color(Color::from_rgba(1.0, 1.0, 1.0, alpha)),
            );
        }

        frame.stroke(
            &bg_rect,
            Stroke::default().with_width(1.0).with_color(border_col),
        );

        vec![frame.into_geometry()]
    }
}

pub fn welcome_pond<'a, Message: 'a>(dark: bool, phase: f32) -> Element<'a, Message> {
    canvas::Canvas::new(WelcomePond { dark, phase })
        .width(Fill)
        .height(Fill)
        .into()
}

// ---------------------------------------------------------------------------
// Waterline (3px bar beneath header)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct Waterline {
    pub fill: f32,
    pub near_threshold: bool,
    pub tokens: Tokens,
}

impl<Message> canvas::Program<Message> for Waterline {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), self.tokens.bg_soft);
        let fill_w = (bounds.width * self.fill.clamp(0.0, 1.0)).max(0.0);
        if fill_w > 0.5 {
            let col = if self.near_threshold {
                self.tokens.duck
            } else {
                self.tokens.sky
            };
            frame.fill_rectangle(Point::ORIGIN, Size::new(fill_w, bounds.height), col);
        }
        vec![frame.into_geometry()]
    }
}

pub fn waterline<'a, Message: 'a>(
    fill: f32,
    near_threshold: bool,
    tokens: Tokens,
) -> Element<'a, Message> {
    canvas::Canvas::new(Waterline {
        fill,
        near_threshold,
        tokens,
    })
    .width(Fill)
    .height(3)
    .into()
}

// ---------------------------------------------------------------------------
// Context Gauge (12px pill track with dashed vermilion pruning threshold)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct ContextGauge {
    pub fill: f32,
    pub threshold: Option<f32>,
    pub near_threshold: bool,
    pub on_pond: bool,
    pub tokens: Tokens,
}

impl<Message> canvas::Program<Message> for ContextGauge {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        let radius = h / 2.0;

        let track_bg = if self.on_pond {
            self.tokens.cloth_deep
        } else {
            self.tokens.bg_soft
        };
        let track_border = if self.on_pond {
            self.tokens.pond_border()
        } else {
            self.tokens.rule
        };

        let track = Path::rounded_rectangle(Point::ORIGIN, Size::new(w, h), radius.into());
        frame.fill(&track, track_bg);

        let fill_w = (w * self.fill.clamp(0.0, 1.0)).min(w);
        if fill_w > 1.0 {
            let fill_col = if self.near_threshold {
                self.tokens.duck
            } else {
                self.tokens.sky
            };
            let bar = Path::rounded_rectangle(
                Point::new(1.0, 1.0),
                Size::new((fill_w - 2.0).max(2.0), (h - 2.0).max(2.0)),
                radius.into(),
            );
            frame.fill(&bar, fill_col);
        }

        frame.stroke(
            &track,
            Stroke::default().with_width(1.0).with_color(track_border),
        );

        if let Some(th) = self.threshold {
            let x = (w * th.clamp(0.02, 0.98)).round();
            let tick = Path::line(Point::new(x, 0.0), Point::new(x, h));
            let tick_color = if self.on_pond {
                self.tokens.cloth_fail
            } else {
                self.tokens.fail
            };
            frame.stroke(
                &tick,
                Stroke {
                    width: 2.0,
                    style: canvas::Style::Solid(tick_color),
                    line_dash: LineDash {
                        segments: &[3.0, 2.0],
                        offset: 0,
                    },
                    ..Stroke::default()
                },
            );
        }

        vec![frame.into_geometry()]
    }
}

pub fn context_gauge<'a, Message: 'a>(
    fill: f32,
    threshold: Option<f32>,
    near_threshold: bool,
    on_pond: bool,
    tokens: Tokens,
) -> Element<'a, Message> {
    canvas::Canvas::new(ContextGauge {
        fill,
        threshold,
        near_threshold,
        on_pond,
        tokens,
    })
    .width(Fill)
    .height(12)
    .into()
}

// ---------------------------------------------------------------------------
// Plan River (gliding duck _(•)> with wake behind and dotted water ahead)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct PlanRiver {
    pub fraction: f32,
    pub complete: bool,
    pub paddling: bool,
    pub phase: f32,
    pub compact: bool,
    pub tokens: Tokens,
}

impl<Message> canvas::Program<Message> for PlanRiver {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        let radius = h / 2.0;

        let track = Path::rounded_rectangle(Point::ORIGIN, Size::new(w, h), radius.into());
        frame.fill(&track, Color::from_rgba(0.031, 0.063, 0.094, 0.42));

        let pad_x = 8.0;
        let duck_w = if self.compact { 30.0 } else { 36.0 };
        let gap = 4.0;
        let inner_w = (w - pad_x * 2.0 - duck_w).max(0.0);
        let duck_left = pad_x + inner_w * self.fraction.clamp(0.0, 1.0);
        let duck_right = duck_left + duck_w;

        // Rippling wake behind the duck (leaves gap behind duck even at 100%).
        let wake_end = (duck_left - gap).max(pad_x);
        if wake_end > pad_x + 2.0 {
            let wake_fill = if self.complete {
                Color {
                    a: 0.22,
                    ..self.tokens.cloth_ok
                }
            } else {
                Color {
                    a: 0.24,
                    ..self.tokens.sky
                }
            };
            let wake_rect = Path::rounded_rectangle(
                Point::new(2.0, 2.0),
                Size::new((wake_end - 2.0).max(2.0), (h - 4.0).max(2.0)),
                radius.into(),
            );
            frame.fill(&wake_rect, wake_fill);

            let wave_col = if self.complete {
                Color {
                    a: 0.85,
                    ..self.tokens.cloth_ok
                }
            } else {
                Color {
                    a: 0.82,
                    ..self.tokens.sky
                }
            };
            let mut b = canvas::path::Builder::new();
            let mid_y = h * 0.56;
            let amp = 2.1;
            let step = 7.0;
            let shift = if self.paddling && !self.complete {
                (self.phase * 3.0) % (step * 2.0)
            } else {
                0.0
            };
            let mut x = pad_x - shift;
            b.move_to(Point::new(pad_x, mid_y));
            let mut up = true;
            while x + step <= wake_end {
                let next_x = (x + step).min(wake_end);
                if next_x > pad_x {
                    let ctrl_y = if up { mid_y - amp } else { mid_y + amp };
                    b.quadratic_curve_to(
                        Point::new(((x.max(pad_x)) + next_x) * 0.5, ctrl_y),
                        Point::new(next_x, mid_y),
                    );
                }
                x += step;
                up = !up;
            }
            frame.stroke(
                &b.build(),
                Stroke::default().with_width(1.3).with_color(wave_col),
            );
        }

        // Calm dotted pond water ahead of the duck (disappears at completion).
        if !self.complete {
            let dot_start = duck_right + gap;
            let dot_end = w - pad_x;
            let dot_col = Color {
                a: 0.45,
                ..self.tokens.sky
            };
            let mut x = dot_start + 3.0;
            while x <= dot_end {
                frame.fill(&Path::circle(Point::new(x, h * 0.52), 1.15), dot_col);
                x += 7.0;
            }
        }

        // Duck glyphs: `_(•)` in duck yellow + `>` beak in beak orange (subtle bob when paddling).
        let bob = if self.paddling && !self.complete {
            (self.phase * 2.0).sin() * 1.1
        } else {
            0.0
        };
        let font_size = if self.compact { 10.0 } else { 11.5 };
        frame.fill_text(Text {
            content: "_(•)".to_owned(),
            position: Point::new(duck_left + duck_w * 0.40, h * 0.50 + bob),
            color: self.tokens.duck,
            size: font_size.into(),
            font: fonts::MONO_BOLD,
            align_x: alignment::Horizontal::Center.into(),
            align_y: alignment::Vertical::Center,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: ">".to_owned(),
            position: Point::new(duck_left + duck_w * 0.86, h * 0.50 + bob),
            color: self.tokens.beak,
            size: font_size.into(),
            font: fonts::MONO_BOLD,
            align_x: alignment::Horizontal::Center.into(),
            align_y: alignment::Vertical::Center,
            ..Text::default()
        });

        let border_col = if self.complete {
            Color {
                a: 0.62,
                ..self.tokens.cloth_ok
            }
        } else {
            self.tokens.pond_border()
        };
        frame.stroke(
            &track,
            Stroke::default().with_width(1.0).with_color(border_col),
        );

        vec![frame.into_geometry()]
    }
}

pub fn plan_river<'a, Message: 'a>(
    fraction: f32,
    complete: bool,
    paddling: bool,
    phase: f32,
    compact: bool,
    tokens: Tokens,
) -> Element<'a, Message> {
    canvas::Canvas::new(PlanRiver {
        fraction,
        complete,
        paddling,
        phase,
        compact,
        tokens,
    })
    .width(Fill)
    .height(if compact { 18 } else { 22 })
    .into()
}

// ---------------------------------------------------------------------------
// Usage Sparkline (interactive 3-band stacked bars with hover index callback)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct SparkBar {
    pub cached_frac: f32,
    pub fresh_frac: f32,
    pub output_frac: f32,
}

#[derive(Debug)]
pub struct UsageSparkline<F> {
    pub bars: Vec<SparkBar>,
    pub hovered: Option<usize>,
    pub on_pond: bool,
    pub tokens: Tokens,
    pub on_hover: F,
}

impl<F> UsageSparkline<F> {
    fn bar_geometry(&self, width: f32) -> (f32, f32, f32) {
        let n = self.bars.len().max(1);
        let gap = 2.0_f32;
        let bar_w = ((width - gap * (n.saturating_sub(1) as f32)) / n as f32).clamp(4.0, 18.0);
        let total_w = bar_w * n as f32 + gap * (n.saturating_sub(1) as f32);
        let start_x = (width - total_w).max(0.0);
        (start_x, bar_w, gap)
    }

    fn hit_bar(&self, bounds: Rectangle, pos: Point) -> Option<usize> {
        if self.bars.is_empty() {
            return None;
        }
        let (start_x, bar_w, gap) = self.bar_geometry(bounds.width);
        let rel_x = pos.x - start_x;
        if rel_x < 0.0 {
            return None;
        }
        let stride = bar_w + gap;
        let idx = (rel_x / stride).floor() as usize;
        (idx < self.bars.len()).then_some(idx)
    }
}

impl<Message, F> canvas::Program<Message> for UsageSparkline<F>
where
    F: Fn(Option<usize>) -> Message,
{
    type State = Option<usize>;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        if let Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) = event {
            let next = cursor
                .position_in(bounds)
                .and_then(|pos| self.hit_bar(bounds, pos));
            if *state != next {
                *state = next;
                return Some(Action::publish((self.on_hover)(next)));
            }
        }
        None
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        if self.bars.is_empty() {
            return vec![frame.into_geometry()];
        }
        let h = bounds.height;
        let (start_x, bar_w, gap) = self.bar_geometry(bounds.width);

        let cached_col = if self.on_pond {
            Color {
                a: 0.48,
                ..self.tokens.cloth_mut
            }
        } else {
            self.tokens.sky
        };
        let fresh_col = self.tokens.duck;
        let out_col = if self.on_pond {
            self.tokens.cloth_ok
        } else {
            self.tokens.ok
        };

        for (i, bar) in self.bars.iter().enumerate() {
            let x = start_x + i as f32 * (bar_w + gap);
            let active = self.hovered == Some(i);
            let dim_alpha = if self.hovered.is_some() && !active {
                0.55
            } else {
                1.0
            };

            let cached_h = (bar.cached_frac.clamp(0.0, 1.0) * (h - 2.0)).max(0.0);
            let fresh_h = (bar.fresh_frac.clamp(0.0, 1.0) * (h - 2.0)).max(0.0);
            let out_h = (bar.output_frac.clamp(0.0, 1.0) * (h - 2.0)).max(0.0);

            if active {
                frame.fill_rectangle(
                    Point::new(x - 1.0, 0.0),
                    Size::new(bar_w + 2.0, h),
                    Color {
                        a: 0.14,
                        ..self.tokens.duck
                    },
                );
            }

            let mut cur_y = h;
            if cached_h > 0.5 {
                cur_y -= cached_h;
                frame.fill_rectangle(
                    Point::new(x, cur_y),
                    Size::new(bar_w, cached_h),
                    Color {
                        a: cached_col.a * dim_alpha,
                        ..cached_col
                    },
                );
            }
            if fresh_h > 0.5 {
                cur_y = (cur_y - fresh_h).max(0.0);
                frame.fill_rectangle(
                    Point::new(x, cur_y),
                    Size::new(bar_w, fresh_h),
                    Color {
                        a: fresh_col.a * dim_alpha,
                        ..fresh_col
                    },
                );
            }
            if out_h > 0.5 {
                cur_y = (cur_y - out_h).max(0.0);
                frame.fill_rectangle(
                    Point::new(x, cur_y),
                    Size::new(bar_w, out_h),
                    Color {
                        a: out_col.a * dim_alpha,
                        ..out_col
                    },
                );
            }
        }

        vec![frame.into_geometry()]
    }
}

pub fn usage_sparkline<'a, Message: 'a>(
    bars: Vec<SparkBar>,
    hovered: Option<usize>,
    on_pond: bool,
    height: f32,
    tokens: Tokens,
    on_hover: impl Fn(Option<usize>) -> Message + 'a,
) -> Element<'a, Message> {
    canvas::Canvas::new(UsageSparkline {
        bars,
        hovered,
        on_pond,
        tokens,
        on_hover,
    })
    .width(Fill)
    .height(height)
    .into()
}

// ---------------------------------------------------------------------------
// Proportional Horizontal Meter Bar (for Stats time breakdown & tool counts)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct MeterBar {
    pub fraction: f32,
    pub fill_color: Color,
    pub track_color: Color,
}

impl<Message> canvas::Program<Message> for MeterBar {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let r = (bounds.height / 2.0).into();
        let track = Path::rounded_rectangle(Point::ORIGIN, bounds.size(), r);
        frame.fill(&track, self.track_color);
        let fill_w = (bounds.width * self.fraction.clamp(0.0, 1.0)).max(0.0);
        if fill_w > 1.0 {
            let fill = Path::rounded_rectangle(Point::ORIGIN, Size::new(fill_w, bounds.height), r);
            frame.fill(&fill, self.fill_color);
        }
        vec![frame.into_geometry()]
    }
}

pub fn meter_bar<'a, Message: 'a>(
    fraction: f32,
    fill_color: Color,
    track_color: Color,
    height: f32,
) -> Element<'a, Message> {
    canvas::Canvas::new(MeterBar {
        fraction,
        fill_color,
        track_color,
    })
    .width(Fill)
    .height(height)
    .into()
}
