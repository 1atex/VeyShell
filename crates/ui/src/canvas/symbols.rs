use super::*;
const SPRITE: &str = include_str!("../../../../design/assets/symbols.js");

const BRAND: &str = include_str!("../../../../design/assets/veyra.svg");

// The bundled rounded Material Symbols use only closed lines and quadratic curves.
fn geometry(factory: &ID2D1Factory, name: &str) -> Option<ID2D1PathGeometry> {
    let sprite = if name.starts_with("veyra-") {
        BRAND
    } else {
        SPRITE
    };
    let mut d = sprite
        .split_once(&format!("id=\"i-{name}\""))?
        .1
        .split_once("<path d=\"")?
        .1
        .split('"')
        .next()?;
    let (mut x, mut y) = (0., 0.);
    let mut start = (0., 0.);
    let mut reflect = None;
    let mut cmd = 'M';
    let point = |x, y| Vector2 { X: x, Y: y };
    unsafe {
        let shape = factory.CreatePathGeometry().ok()?;
        let sink = shape.Open().ok()?;
        while !d.trim().is_empty() {
            d = d.trim_start();
            let c = d.chars().next()?;
            if c.is_ascii_alphabetic() {
                cmd = c;
                d = &d[1..]
            }
            let mut num = || {
                d = d.trim_start_matches([' ', ',']);
                let mut dot = false;
                let n = d
                    .bytes()
                    .enumerate()
                    .take_while(|&(i, b)| {
                        b.is_ascii_digit()
                            || (b == b'.' && !std::mem::replace(&mut dot, true))
                            || (b == b'-' && i == 0)
                    })
                    .count();
                let f = d[..n].parse::<f32>().ok()?;
                d = &d[n..];
                Some(f)
            };
            let (ox, oy) = if cmd.is_ascii_lowercase() {
                (x, y)
            } else {
                (0., 0.)
            };
            let last = reflect.take();
            match cmd.to_ascii_uppercase() {
                'M' => {
                    x = ox + num()?;
                    y = oy + num()?;
                    start = (x, y);
                    sink.BeginFigure(point(x, y), D2D1_FIGURE_BEGIN_FILLED);
                    cmd = if cmd == 'M' { 'L' } else { 'l' }
                }
                'L' | 'H' | 'V' => {
                    if !cmd.eq_ignore_ascii_case(&'V') {
                        x = ox + num()?
                    }
                    if !cmd.eq_ignore_ascii_case(&'H') {
                        y = oy + num()?
                    }
                    sink.AddLine(point(x, y))
                }
                'T' | 'Q' => {
                    let (a, b) = if cmd.eq_ignore_ascii_case(&'Q') {
                        (ox + num()?, oy + num()?)
                    } else {
                        last.unwrap_or((x, y))
                    };
                    x = ox + num()?;
                    y = oy + num()?;
                    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                        point1: point(a, b),
                        point2: point(x, y),
                    });
                    reflect = Some((2. * x - a, 2. * y - b))
                }
                'Z' => {
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    (x, y) = start;
                    cmd = 'M'
                }
                _ => return None,
            }
        }
        sink.Close().ok()?;
        Some(shape)
    }
}
impl Canvas {
    pub fn symbol(&self, name: &'static str, r: Rect, size: f32, fg: u32) {
        if name == "chevron_left" {
            self.rotate(r, 180.);
            self.symbol("chevron_right", r, size, fg);
            self.reset_transform();
            return;
        }
        let mut cache = self.icons.borrow_mut();
        if let std::collections::hash_map::Entry::Vacant(slot) = cache.entry(name) {
            let Some(g) = geometry(&self.factory, name) else {
                return;
            };
            slot.insert(g);
        }
        let translate = Matrix3x2::translation(r.x + (r.w - size) / 2., r.y + (r.h + size) / 2.);
        let scale = Matrix3x2::scale(size / 960., size / 960.);
        unsafe {
            let mut old = Matrix3x2::identity();
            self.target.GetTransform(&mut old);
            self.target.SetTransform(&(scale * translate * old));
            self.brush.SetColor(&color(fg));
            self.target.FillGeometry(&cache[name], &self.brush, None);
            self.target.SetTransform(&old);
        }
    }
    pub fn polygon(&self, p: &[Vector2], fg: u32) {
        if p.is_empty() {
            return;
        }
        unsafe {
            let Ok(g) = self.factory.CreatePathGeometry() else {
                return;
            };
            let Ok(s) = g.Open() else { return };
            s.BeginFigure(p[0], D2D1_FIGURE_BEGIN_FILLED);
            s.AddLines(&p[1..]);
            s.EndFigure(D2D1_FIGURE_END_CLOSED);
            if s.Close().is_ok() {
                self.brush.SetColor(&color(fg));
                self.target.FillGeometry(&g, &self.brush, None)
            }
        }
    }
    pub fn shape(&self, r: Rect, from: usize, to: usize, t: f32, color: u32) {
        let points: [Vector2; 144] = std::array::from_fn(|i| {
            let a = i as f32 * std::f32::consts::TAU / 144.;
            let (y, x) = a.sin_cos();
            let square = |n: f32| (x.abs().powf(n) + y.abs().powf(n)).powf(-1. / n);
            let radius = |id| match id {
                1 => square(4.5),
                2 => 0.81 + 0.18 * (8. * a).cos(),
                3 => 0.946 + 0.052 * (12. * a).cos(),
                4 => square(1.32),
                5 => 0.88 + 0.11 * (18. * a).cos(),
                6 => 0.84 - 0.15 * (4. * a).cos(),
                7 if y >= 0. => square(9.),
                _ => 1.,
            };
            let v = radius(from) * (1. - t) + radius(to) * t;
            Vector2 {
                X: r.x + r.w * (0.5 + x * v * 0.49),
                Y: r.y + r.h * (0.5 + y * v * 0.49),
            }
        });
        self.polygon(&points, color)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_bundled_symbols_parse() {
        let f: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap() };
        for sym in [SPRITE, BRAND]
            .into_iter()
            .flat_map(|data| data.split("id=\"i-").skip(1))
        {
            let name = sym.split('"').next().unwrap();
            assert!(geometry(&f, name).is_some(), "{name}");
        }
    }
}
