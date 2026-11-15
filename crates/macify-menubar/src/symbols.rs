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
    Apple,
    Search,
    Switches,
    Wifi(bool),
    Globe,
    Volume(f32, bool),
    Battery(f32, bool),
    Record,
}

/// Outlines taken from the menu bar of the Tahoe design files ("Desktop Templates", the 1512 x 982 desktop):
/// the SVG path, its bounding box there (x, y, width, height) - y is measured from the top of the screen.
struct Outline {
    path: &'static str,
    bounds: [f32; 4],
}

const APPLE: Outline = Outline {
    bounds: [90.2212, 12.4763, 12.7808, 15.7038],
    path: "M99.7234 86.2647C99.8879 86.2807 100.137 86.3231 100.472 86.3921C100.806 86.4611 101.164 86.6043 101.546 86.8219C101.933 87.0394 102.281 87.3737 102.589 87.8247C102.573 87.8353 102.477 87.9043 102.302 88.0316C102.132 88.159 101.936 88.3473 101.713 88.5967C101.496 88.8408 101.305 89.1486 101.14 89.52C100.976 89.8861 100.896 90.3185 100.901 90.8173C100.907 91.4116 101.013 91.9103 101.22 92.3136C101.432 92.7168 101.673 93.0431 101.944 93.2925C102.22 93.5366 102.464 93.7144 102.676 93.8258C102.888 93.9319 102.997 93.985 103.002 93.985C102.997 94.0062 102.957 94.1256 102.883 94.3431C102.809 94.5554 102.692 94.8313 102.533 95.1708C102.379 95.5051 102.177 95.858 101.928 96.2294C101.705 96.5478 101.477 96.8502 101.244 97.1367C101.01 97.4285 100.753 97.6673 100.472 97.853C100.19 98.044 99.8693 98.1422 99.5085 98.1475C99.1583 98.1581 98.8665 98.1104 98.633 98.0042C98.3995 97.9034 98.1581 97.7973 97.9087 97.6859C97.6594 97.5798 97.333 97.5267 96.9298 97.5267C96.5265 97.5267 96.1949 97.5771 95.9349 97.6779C95.6802 97.7787 95.4361 97.8822 95.2027 97.9883C94.9692 98.0998 94.688 98.1634 94.359 98.1793C94.0141 98.19 93.6931 98.0944 93.396 97.8928C93.1042 97.6912 92.8309 97.4339 92.5762 97.1208C92.3268 96.8131 92.0934 96.4973 91.8758 96.1737C91.5416 95.6908 91.2391 95.1231 90.9685 94.4705C90.6979 93.8125 90.4936 93.1227 90.3557 92.4011C90.223 91.6742 90.1885 90.9552 90.2522 90.2442C90.3212 89.5279 90.5281 88.87 90.873 88.2704C91.2232 87.6761 91.6848 87.2039 92.2579 86.8537C92.8362 86.4982 93.457 86.3178 94.1203 86.3125C94.4652 86.3072 94.7968 86.3629 95.1151 86.4796C95.4335 86.5911 95.728 86.7051 95.9986 86.8219C96.2745 86.9386 96.5159 86.997 96.7229 86.997C96.9245 86.997 97.1765 86.9306 97.479 86.798C97.7814 86.66 98.1236 86.53 98.5057 86.408C98.8877 86.2807 99.2936 86.2329 99.7234 86.2647ZM98.9195 84.9834C98.6489 85.3123 98.304 85.5882 97.8849 85.8111C97.471 86.0286 97.0439 86.1215 96.6035 86.0896C96.5398 85.6439 96.5982 85.2009 96.7786 84.7605C96.959 84.3201 97.1739 83.954 97.4232 83.6622C97.7098 83.3332 98.0679 83.0573 98.4977 82.8344C98.9328 82.6063 99.3467 82.4869 99.7393 82.4763C99.7871 82.9379 99.7313 83.3889 99.5722 83.8293C99.413 84.2644 99.1954 84.6491 98.9195 84.9834Z",
};

const WIFI: Outline = Outline {
    bounds: [1336.3464, 16.0, 16.5022, 12.0],
    path: "M1336.7 90.6448C1337.12 91.0653 1337.76 90.9952 1338.28 90.5347C1340.02 89.0031 1342.19 88.2023 1344.6 88.2023C1347.01 88.2023 1349.19 89.0131 1350.91 90.5347C1351.43 91.0052 1352.07 91.0553 1352.5 90.6448C1352.93 90.2144 1352.98 89.5637 1352.55 89.1132C1350.72 87.2813 1347.72 86 1344.6 86C1341.48 86 1338.47 87.2813 1336.66 89.1132C1336.21 89.5537 1336.26 90.2044 1336.71 90.6448H1336.7ZM1339.72 93.648C1340.19 94.1084 1340.8 94.0584 1341.34 93.6279C1342.22 92.9372 1343.4 92.4767 1344.6 92.4868C1345.8 92.4868 1346.97 92.9472 1347.86 93.638C1348.39 94.0684 1349.04 94.0884 1349.49 93.638C1349.95 93.1775 1350.03 92.4868 1349.54 92.0563C1348.36 91.0052 1346.57 90.2745 1344.6 90.2745C1342.63 90.2745 1340.84 91.0152 1339.66 92.0563C1339.24 92.4367 1339.16 93.0974 1339.72 93.658V93.648ZM1343.79 97.6321C1344.32 98.1226 1344.86 98.1226 1345.4 97.6321L1346.38 96.6911C1346.92 96.1906 1347.02 95.5499 1346.42 95.1195C1345.93 94.7791 1345.29 94.5389 1344.6 94.5389C1343.9 94.5389 1343.26 94.7691 1342.77 95.1195C1342.18 95.5399 1342.29 96.1806 1342.82 96.6811L1343.79 97.6221V97.6321Z",
};

const SEARCH: Outline = Outline {
    bounds: [1372.53, 16.0503, 12.64, 12.7397],
    path: "M1372.53 91.2871C1372.53 90.5677 1372.67 89.8906 1372.94 89.2559C1373.21 88.6211 1373.59 88.0646 1374.07 87.5864C1374.55 87.104 1375.11 86.7274 1375.74 86.4565C1376.37 86.1857 1377.05 86.0503 1377.78 86.0503C1378.5 86.0503 1379.18 86.1857 1379.81 86.4565C1380.44 86.7274 1381 87.104 1381.48 87.5864C1381.97 88.0646 1382.34 88.6211 1382.61 89.2559C1382.88 89.8906 1383.02 90.5677 1383.02 91.2871C1383.02 91.8288 1382.94 92.3451 1382.78 92.8359C1382.62 93.3268 1382.4 93.7775 1382.12 94.188L1384.85 96.9365C1384.96 97.0423 1385.03 97.1587 1385.08 97.2856C1385.14 97.4168 1385.17 97.5565 1385.17 97.7046C1385.17 97.9077 1385.12 98.0918 1385.03 98.2568C1384.93 98.4219 1384.81 98.5509 1384.65 98.644C1384.48 98.7414 1384.3 98.79 1384.09 98.79C1383.94 98.79 1383.8 98.7646 1383.67 98.7139C1383.53 98.6631 1383.41 98.5848 1383.31 98.479L1380.54 95.7178C1380.15 95.9717 1379.71 96.1727 1379.24 96.3208C1378.78 96.4647 1378.29 96.5366 1377.78 96.5366C1377.05 96.5366 1376.37 96.4012 1375.74 96.1304C1375.11 95.8595 1374.55 95.4829 1374.07 95.0005C1373.59 94.5181 1373.21 93.9595 1372.94 93.3247C1372.67 92.6899 1372.53 92.0107 1372.53 91.2871ZM1374.03 91.2871C1374.03 91.8076 1374.13 92.2943 1374.32 92.7471C1374.51 93.1999 1374.78 93.5977 1375.12 93.9404C1375.47 94.2832 1375.87 94.5519 1376.32 94.7466C1376.78 94.9412 1377.26 95.0386 1377.78 95.0386C1378.29 95.0386 1378.78 94.9412 1379.23 94.7466C1379.68 94.5519 1380.08 94.2832 1380.42 93.9404C1380.77 93.5977 1381.04 93.1999 1381.23 92.7471C1381.42 92.2943 1381.52 91.8076 1381.52 91.2871C1381.52 90.7708 1381.42 90.2884 1381.23 89.8398C1381.04 89.387 1380.77 88.9893 1380.42 88.6465C1380.08 88.2995 1379.68 88.0286 1379.23 87.834C1378.78 87.6393 1378.29 87.542 1377.78 87.542C1377.26 87.542 1376.78 87.6393 1376.32 87.834C1375.87 88.0286 1375.47 88.2995 1375.12 88.6465C1374.78 88.9893 1374.51 89.387 1374.32 89.8398C1374.13 90.2884 1374.03 90.7708 1374.03 91.2871Z",
};

const SWITCHES: Outline = Outline {
    bounds: [1404.85, 15.2949, 13.15, 13.4102],
    path: "M1414.94 92.8154C1416.65 92.8154 1418 94.0149 1418 95.7549C1418 97.4949 1416.65 98.7051 1414.94 98.7051H1407.91C1406.2 98.7049 1404.85 97.4847 1404.85 95.7549C1404.85 94.0251 1406.2 92.8156 1407.91 92.8154H1414.94ZM1413.03 94.1553C1412.11 94.1554 1411.38 94.815 1411.38 95.7549C1411.38 96.6948 1412.11 97.3543 1413.03 97.3545H1415.05C1415.97 97.3544 1416.7 96.6948 1416.7 95.7549C1416.7 94.815 1415.97 94.1554 1415.05 94.1553H1413.03ZM1414.64 85.2949C1416.54 85.2949 1417.99 86.5952 1417.99 88.5352C1417.99 90.475 1416.54 91.7754 1414.64 91.7754H1408.2C1406.3 91.7752 1404.85 90.4749 1404.85 88.5352C1404.85 86.5953 1406.3 85.2951 1408.2 85.2949H1414.64ZM1408.2 86.665C1407.11 86.6652 1406.26 87.4251 1406.26 88.5449C1406.26 89.6648 1407.11 90.4246 1408.2 90.4248H1414.64C1415.73 90.4248 1416.58 89.6649 1416.58 88.5449C1416.58 87.4249 1415.73 86.6651 1414.64 86.665H1408.2ZM1410.11 87.0752C1410.95 87.0752 1411.62 87.6752 1411.62 88.5352C1411.62 89.395 1410.95 89.9951 1410.11 89.9951H1408.2C1407.36 89.9949 1406.69 89.3949 1406.69 88.5352C1406.69 87.6753 1407.36 87.0754 1408.2 87.0752H1410.11Z",
};

/// The SVGs place the desktop at y = 70; the outlines' y values are relative to the screen top.
const TEMPLATE_TOP: f32 = 70.0;

impl Symbol {
    /// Ink width, points: the template's for the outlined symbols.
    pub fn width(self) -> f32 {
        match self {
            Symbol::Apple => APPLE.bounds[2],
            Symbol::Record => 14.0,
            Symbol::Search => SEARCH.bounds[2],
            Symbol::Switches => SWITCHES.bounds[2],
            Symbol::Wifi(true) => WIFI.bounds[2],
            Symbol::Wifi(false) => 18.0,
            Symbol::Globe => 15.0,
            Symbol::Volume(..) => 19.0,
            Symbol::Battery(..) => 25.5,
        }
    }

    fn outline(self) -> Option<&'static Outline> {
        match self {
            Symbol::Apple => Some(&APPLE),
            Symbol::Search => Some(&SEARCH),
            Symbol::Switches => Some(&SWITCHES),
            Symbol::Wifi(true) => Some(&WIFI),
            _ => None,
        }
    }
}

/// Split an SVG path into commands and numbers. Only the absolute M L H V C Z the templates use.
fn tokens(path: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut number = String::new();
    let flush = |number: &mut String, out: &mut Vec<Token>| {
        if !number.is_empty() {
            out.push(Token::Number(number.parse().unwrap_or(0.0)));
            number.clear();
        }
    };
    for c in path.chars() {
        match c {
            'M' | 'L' | 'H' | 'V' | 'C' | 'Z' => {
                flush(&mut number, &mut out);
                out.push(Token::Command(c));
            }
            '-' if !number.is_empty() && !number.ends_with('e') => {
                flush(&mut number, &mut out);
                number.push(c);
            }
            '0'..='9' | '.' | '-' | 'e' => number.push(c),
            _ => flush(&mut number, &mut out),
        }
    }
    flush(&mut number, &mut out);
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Command(char),
    Number(f32),
}

/// The figures of an SVG path as polylines/curves: (start, segments); a segment is a line (one point) or a
/// cubic (three points). Pure, so it can be tested.
type Figure = (Vector2, Vec<Vec<Vector2>>);

fn figures(path: &str) -> Vec<Figure> {
    let tokens = tokens(path);
    let mut figures: Vec<Figure> = Vec::new();
    let (mut i, mut command, mut at) = (0, 'M', Vector2::new(0.0, 0.0));
    let number = |i: &mut usize| -> f32 {
        let value = match tokens.get(*i) { Some(Token::Number(n)) => *n, _ => 0.0 };
        *i += 1;
        value
    };
    while i < tokens.len() {
        if let Token::Command(c) = tokens[i] {
            command = c;
            i += 1;
            if c == 'Z' {
                continue;
            }
        }
        match command {
            'M' => {
                at = Vector2::new(number(&mut i), number(&mut i));
                figures.push((at, Vec::new()));
                command = 'L';
            }
            'L' => {
                at = Vector2::new(number(&mut i), number(&mut i));
                if let Some(figure) = figures.last_mut() { figure.1.push(vec![at]) }
            }
            'H' => {
                at = Vector2::new(number(&mut i), at.Y);
                if let Some(figure) = figures.last_mut() { figure.1.push(vec![at]) }
            }
            'V' => {
                at = Vector2::new(at.X, number(&mut i));
                if let Some(figure) = figures.last_mut() { figure.1.push(vec![at]) }
            }
            'C' => {
                let a = Vector2::new(number(&mut i), number(&mut i));
                let b = Vector2::new(number(&mut i), number(&mut i));
                at = Vector2::new(number(&mut i), number(&mut i));
                if let Some(figure) = figures.last_mut() { figure.1.push(vec![a, b, at]) }
            }
            _ => i += 1,
        }
    }
    figures
}

/// Fill a template outline with its top-left at `left`, `top` (pixels), `s` pixels per point.
unsafe fn fill_outline(dc: &ID2D1DeviceContext, outline: &Outline, left: f32, top: f32, s: f32, ink: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush) -> Result<()> {
    unsafe {
        let map = |p: Vector2| {
            Vector2::new(left + (p.X - outline.bounds[0]) * s, top + (p.Y - TEMPLATE_TOP - outline.bounds[1]) * s)
        };
        let shape = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = shape.Open()?;
        for (start, segments) in figures(outline.path) {
            sink.BeginFigure(map(start), D2D1_FIGURE_BEGIN_FILLED);
            for segment in segments {
                if let [a, b, c] = segment[..] {
                    sink.AddBezier(&windows::Win32::Graphics::Direct2D::Common::D2D1_BEZIER_SEGMENT {
                        point1: map(a),
                        point2: map(b),
                        point3: map(c),
                    });
                } else {
                    sink.AddLine(map(segment[0]));
                }
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }
        sink.Close()?;
        dc.FillGeometry(&shape, ink, None);
        Ok(())
    }
}

/// Where the template puts a symbol's middle, points below the top of the menu bar (`None`: not outlined).
pub fn template_middle(symbol: Symbol) -> Option<f32> {
    symbol.outline().map(|outline| outline.bounds[1] + outline.bounds[3] / 2.0)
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

pub unsafe fn draw(gfx: &Gfx, dc: &ID2D1DeviceContext, symbol: Symbol, at: Vector2, s: f32, tone: f32, alpha: f32) -> Result<()> {
    unsafe {
        let ink = |strength: f32| gfx.ink(color(tone, tone, tone, strength * alpha));
        let caps = rounded(dc)?;
        let spot = |x: f32, y: f32| Vector2::new(at.X + x * s, at.Y + y * s);
        if let Some(outline) = symbol.outline() {
            // the template's own outline, centred on `at`
            let (w, h) = (outline.bounds[2] * s, outline.bounds[3] * s);
            return fill_outline(dc, outline, at.X - w / 2.0, at.Y - h / 2.0, s, ink(1.0));
        }
        match symbol {
            Symbol::Apple => {}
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_paths_parse_into_closed_figures_inside_their_bounds() {
        for (name, outline) in [("apple", &APPLE), ("wifi", &WIFI), ("search", &SEARCH), ("switches", &SWITCHES)] {
            let figures = figures(outline.path);
            assert!(!figures.is_empty(), "{name}");
            let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
            for (start, segments) in &figures {
                for p in std::iter::once(start).chain(segments.iter().map(|s| s.last().unwrap())) {
                    lo = (lo.0.min(p.X), lo.1.min(p.Y - TEMPLATE_TOP));
                    hi = (hi.0.max(p.X), hi.1.max(p.Y - TEMPLATE_TOP));
                }
            }
            let [x, y, w, h] = outline.bounds;
            assert!((lo.0 - x).abs() < 0.6 && (lo.1 - y).abs() < 0.6, "{name}: starts at {lo:?}, bounds {x} {y}");
            assert!((hi.0 - (x + w)).abs() < 0.6 && (hi.1 - (y + h)).abs() < 0.6, "{name}: ends at {hi:?}");
        }
    }

    #[test]
    fn the_search_glass_has_a_hole() {
        // outer ring and inner ring: two figures, filled with the alternate rule
        assert_eq!(figures(SEARCH.path).len(), 2);
        assert_eq!(figures(WIFI.path).len(), 3, "three bars of the Wi-Fi fan");
    }

    #[test]
    fn numbers_glued_to_commands_and_minus_signs_split() {
        assert_eq!(tokens("M1 -2.5L3-4Z"), vec![
            Token::Command('M'), Token::Number(1.0), Token::Number(-2.5),
            Token::Command('L'), Token::Number(3.0), Token::Number(-4.0), Token::Command('Z'),
        ]);
    }
}