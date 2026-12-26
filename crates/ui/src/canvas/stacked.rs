use super::*;

// Two overlapping rounded rectangles clip the inner corners as a row becomes a pill.
fn outline(factory: &ID2D1Factory, r: Rect, top: f32, bottom: f32) -> Result<ID2D1PathGeometry> {
    let (left, right, y, end) = (r.x, r.x + r.w, r.y, r.y + r.h);
    let point = |x, y| Vector2 { X: x, Y: y };
    unsafe {
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        let corner = |radius, point| {
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point,
                size: D2D_SIZE_F {
                    width: radius,
                    height: radius,
                },
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                ..Default::default()
            });
        };
        sink.BeginFigure(point(left + top, y), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(point(right - top, y));
        corner(top, point(right, y + top));
        sink.AddLine(point(right, end - bottom));
        corner(bottom, point(right - bottom, end));
        sink.AddLine(point(left + bottom, end));
        corner(bottom, point(left, end - bottom));
        sink.AddLine(point(left, y + top));
        corner(top, point(left + top, y));
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(path)
    }
}

impl Canvas {
    pub fn stacked(&self, r: Rect, top: f32, bottom: f32, fg: u32) {
        let limit = r.h.min(r.w).max(0.) * 0.5;
        let (top, bottom) = (top.min(limit), bottom.min(limit));
        if top == bottom {
            self.fill(r, top, fg);
            return;
        }
        let Ok(path) = outline(&self.factory, r, top, bottom) else {
            self.fill(r, top.min(bottom), fg);
            return;
        };
        unsafe {
            self.brush.SetColor(&color(fg));
            self.target.FillGeometry(&path, &self.brush, None);
            if let Some(brush) = self.surface_brush(fg) {
                self.target.FillGeometry(&path, brush, None);
            }
        }
    }
}
