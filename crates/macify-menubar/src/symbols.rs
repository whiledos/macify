use windows::{
    Win32::Graphics::Direct2D::{
        Common::{D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN},
        D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND, D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND,
        D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1DeviceContext,
        ID2D1PathGeometry, ID2D1StrokeStyle,
    },
    core::Result,
};
use windows_numerics::Vector2;

use macify_glass::gfx::{Gfx, color, rect};

#[derive(Clone, Copy, PartialEq)]
pub enum Symbol {
    Search,
    Switches,
    Wifi(bool),
    Globe,
    Volume(f32, bool),
    Battery(f32, bool),
    Record,
}

impl Symbol {
    pub fn width(self) -> f32 {
        match self {
            Symbol::Record => 14.0,
            Symbol::Search => 14.5,
            Symbol::Switches => 16.0,
            Symbol::Wifi(_) => 18.0,
            Symbol::Globe => 15.0,
            Symbol::Volume(..) => 19.0,
            Symbol::Battery(..) => 25.5,
        }
    }
}

unsafe fn rounded(dc: &ID2D1DeviceContext) -> Result<ID2D1StrokeStyle> {
    unsafe {
        dc.GetFactory()?.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                ..Default::default()
            },
            None,
        )
    }
}

unsafe fn arc(dc: &ID2D1DeviceContext, middle: Vector2, radius: f32, from: f32, to: f32) -> Result<ID2D1PathGeometry> {
    unsafe {
        let at = |angle: f32| {
            let (sine, cosine) = angle.to_radians().sin_cos();
            Vector2::new(middle.X + radius * cosine, middle.Y + radius * sine)
        };
        let shape = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = shape.Open()?;
        sink.BeginFigure(at(from), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: at(to),
            size: windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F { width: radius, height: radius },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        Ok(shape)
    }
}

unsafe fn polygon(dc: &ID2D1DeviceContext, points: &[Vector2]) -> Result<ID2D1PathGeometry> {
    unsafe {
        let shape = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = shape.Open()?;
        sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&points[1..]);
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(shape)
    }
}

pub unsafe fn draw(gfx: &Gfx, dc: &ID2D1DeviceContext, symbol: Symbol, at: Vector2, s: f32, tone: f32) -> Result<()> {
    unsafe {
        let ink = |strength: f32| gfx.ink(color(tone, tone, tone, strength));
        let caps = rounded(dc)?;
        let spot = |x: f32, y: f32| Vector2::new(at.X + x * s, at.Y + y * s);
        match symbol {
            Symbol::Search => {
                dc.DrawEllipse(
                    &D2D1_ELLIPSE { point: spot(-1.4, -1.4), radiusX: 4.9 * s, radiusY: 4.9 * s },
                    ink(1.0),
                    1.55 * s,
                    None,
                );
                dc.DrawLine(spot(2.3, 2.3), spot(6.0, 6.0), ink(1.0), 1.8 * s, &caps);
            }
            Symbol::Record => {
                let red = color(1.0, 0.27, 0.23, 1.0);
                dc.FillEllipse(&D2D1_ELLIPSE { point: at, radiusX: 3.4 * s, radiusY: 3.4 * s }, gfx.ink(red));
                dc.DrawEllipse(&D2D1_ELLIPSE { point: at, radiusX: 6.1 * s, radiusY: 6.1 * s }, gfx.ink(red), 1.4 * s, None);
            }
            Symbol::Switches => {
                let (reach, knob) = (7.4 * s, 2.9 * s);
                for (row, side) in [(-4.2, -1.0), (4.2, 1.0)] {
                    let y = at.Y + row * s;
                    dc.DrawRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(at.X - reach, y - knob, at.X + reach, y + knob),
                            radiusX: knob,
                            radiusY: knob,
                        },
                        ink(1.0),
                        1.25 * s,
                        None,
                    );
                    dc.FillEllipse(
                        &D2D1_ELLIPSE { point: Vector2::new(at.X + side * (reach - knob), y), radiusX: knob, radiusY: knob },
                        ink(1.0),
                    );
                }
            }
            Symbol::Wifi(online) => {
                let strength = if online { 1.0 } else { 0.38 };
                let root = spot(0.0, 5.4);
                dc.FillEllipse(&D2D1_ELLIPSE { point: spot(0.0, 4.6), radiusX: 1.45 * s, radiusY: 1.45 * s }, ink(strength));
                for radius in [5.0, 8.6] {
                    dc.DrawGeometry(&arc(dc, root, radius * s, 225.0, 315.0)?, ink(strength), 1.9 * s, &caps);
                }
                if !online {
                    dc.DrawLine(spot(-7.0, -5.5), spot(7.0, 6.5), ink(1.0), 1.5 * s, &caps);
                }
            }
            Symbol::Globe => {
                for reach in [6.6, 2.9] {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE { point: at, radiusX: reach * s, radiusY: 6.6 * s },
                        ink(1.0),
                        1.25 * s,
                        None,
                    );
                }
                dc.DrawLine(spot(-6.6, 0.0), spot(6.6, 0.0), ink(1.0), 1.25 * s, None);
            }
            Symbol::Volume(level, muted) => {
                let body = [
                    spot(-8.6, -2.3),
                    spot(-5.9, -2.3),
                    spot(-2.3, -5.6),
                    spot(-2.3, 5.6),
                    spot(-5.9, 2.3),
                    spot(-8.6, 2.3),
                ];
                let speaker = polygon(dc, &body)?;
                dc.FillGeometry(&speaker, ink(1.0), None);
                dc.DrawGeometry(&speaker, ink(1.0), 1.2 * s, &caps);
                if muted {
                    dc.DrawLine(spot(1.4, -2.6), spot(6.6, 2.6), ink(1.0), 1.5 * s, &caps);
                    dc.DrawLine(spot(6.6, -2.6), spot(1.4, 2.6), ink(1.0), 1.5 * s, &caps);
                } else {
                    let waves = (level * 3.0).ceil() as usize;
                    for (index, radius) in [3.3, 6.3, 9.3].into_iter().enumerate() {
                        let strength = if index < waves { 1.0 } else { 0.3 };
                        dc.DrawGeometry(&arc(dc, spot(-2.0, 0.0), radius * s, -42.0, 42.0)?, ink(strength), 1.5 * s, &caps);
                    }
                }
            }
            Symbol::Battery(level, charging) => {
                let shell = rect(at.X - 12.2 * s, at.Y - 5.4 * s, at.X + 9.8 * s, at.Y + 5.4 * s);
                dc.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT { rect: shell, radiusX: 3.3 * s, radiusY: 3.3 * s },
                    ink(0.5),
                    1.1 * s,
                    None,
                );
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(at.X + 11.0 * s, at.Y - 2.0 * s, at.X + 12.6 * s, at.Y + 2.0 * s),
                        radiusX: 0.8 * s,
                        radiusY: 0.8 * s,
                    },
                    ink(0.5),
                );
                let span = (shell.right - shell.left - 4.0 * s) * level.clamp(0.06, 1.0);
                let charge = if charging { gfx.ink(color(0.2, 0.84, 0.29, 1.0)) } else { ink(1.0) };
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(shell.left + 2.0 * s, shell.top + 2.0 * s, shell.left + 2.0 * s + span, shell.bottom - 2.0 * s),
                        radiusX: 1.7 * s,
                        radiusY: 1.7 * s,
                    },
                    charge,
                );
            }
        }
        ink(1.0);
        Ok(())
    }
}
