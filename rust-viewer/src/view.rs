use crate::model::*;
use anyhow::{Context, Result, ensure};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{fmt::Write as _, fs, path::Path};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Camera {
    pub center: Pt,
    pub scale: f64,
    pub turns: u8,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            center: Pt(0., 0.),
            scale: 1.,
            turns: 0,
        }
    }
}
impl Camera {
    pub fn fit(bounds: Rect, size: [f32; 2], turns: u8) -> Self {
        let w = (bounds.max.0 - bounds.min.0).max(1e-6);
        let h = (bounds.max.1 - bounds.min.1).max(1e-6);
        let (w, h) = if turns % 2 == 0 { (w, h) } else { (h, w) };
        Self {
            center: bounds.center(),
            scale: ((size[0] as f64 * 0.9 / w).min(size[1] as f64 * 0.9 / h)).clamp(1e-9, 1e9),
            turns,
        }
    }
    fn rotate(p: Pt, turns: u8) -> Pt {
        match turns % 4 {
            0 => p,
            1 => Pt(p.1, -p.0),
            2 => Pt(-p.0, -p.1),
            _ => Pt(-p.1, p.0),
        }
    }
    pub fn screen(self, p: Pt, r: egui::Rect) -> egui::Pos2 {
        let p = Self::rotate(Pt(p.0 - self.center.0, p.1 - self.center.1), self.turns);
        r.center() + egui::vec2((p.0 * self.scale) as f32, (-p.1 * self.scale) as f32)
    }
    pub fn screen_box(self, bounds: Rect, r: egui::Rect) -> egui::Rect {
        egui::Rect::from_two_pos(self.screen(bounds.min, r), self.screen(bounds.max, r))
    }
    fn world_delta(self, delta: egui::Vec2) -> Pt {
        Self::rotate(
            Pt(delta.x as f64 / self.scale, -delta.y as f64 / self.scale),
            4 - self.turns,
        )
    }
    pub fn world(self, p: egui::Pos2, r: egui::Rect) -> Pt {
        let delta = self.world_delta(p - r.center());
        Pt(self.center.0 + delta.0, self.center.1 + delta.1)
    }
    pub fn pan(&mut self, delta: egui::Vec2) {
        let delta = self.world_delta(delta);
        self.center.0 -= delta.0;
        self.center.1 -= delta.1;
    }
    pub fn zoom(&mut self, factor: f64, point: egui::Pos2, rect: egui::Rect) {
        let before = self.world(point, rect);
        self.scale = (self.scale * factor).clamp(1e-9, 1e9);
        let after = self.world(point, rect);
        self.center.0 += before.0 - after.0;
        self.center.1 += before.1 - after.1;
    }
    pub fn world_box(self, selection: egui::Rect, viewport: egui::Rect) -> Rect {
        Rect::point(self.world(selection.left_bottom(), viewport))
            .join(Rect::point(self.world(selection.right_top(), viewport)))
    }
    pub fn visible(self, r: egui::Rect) -> Rect {
        self.world_box(r, r)
    }
    pub fn screen_angle(self, angle: f64) -> f32 {
        (self.turns as f64 * std::f64::consts::FRAC_PI_2 - angle) as f32
    }
}

pub fn hit(
    space: &Space,
    p: Pt,
    scale: f64,
    visible: impl Fn(&Primitive) -> bool,
) -> Option<usize> {
    let tol = 6. / scale;
    let view = Rect {
        min: Pt(p.0 - tol, p.1 - tol),
        max: Pt(p.0 + tol, p.1 + tol),
    };
    let path_hit = |points: &[Pt], closed: bool| {
        if points.len() == 1 {
            return p.distance(points[0]) <= tol;
        }
        points
            .windows(2)
            .any(|q| segment_distance(p, q[0], q[1]) <= tol)
            || closed
                && points.len() > 2
                && segment_distance(p, points[0], *points.last().unwrap()) <= tol
    };
    space.query(view).into_iter().rev().find(|&id| {
        let item = &space.items[id];
        if !visible(item) || item.clips.iter().any(|r| !r.intersects(Rect::point(p))) {
            return false;
        }
        match &item.shape {
            Shape::Path {
                points,
                closed,
                filled,
            } => path_hit(points, *closed) || *filled && inside(points, p),
            Shape::Hatch(loops) => {
                loops.iter().any(|q| path_hit(q, true))
                    || loops.iter().filter(|q| inside(q, p)).count() % 2 == 1
            }
            Shape::Text {
                at,
                height,
                value,
                angle,
                width,
            } => {
                let (sin, cos) = angle.sin_cos();
                let dx = p.0 - at.0;
                let dy = p.1 - at.1;
                let x = dx * cos + dy * sin;
                let y = -dx * sin + dy * cos;
                let lines = value.lines().count().max(1);
                let max_width = value.lines().map(|v| v.chars().count()).max().unwrap_or(1) as f64
                    * height.abs()
                    * width.abs().max(0.2)
                    * 0.75;
                x >= -tol
                    && x <= max_width + tol
                    && y >= -(lines as f64 - 1.) * height.abs() * 1.15 - tol
                    && y <= height.abs() + tol
            }
        }
    })
}
fn inside(points: &[Pt], p: Pt) -> bool {
    let mut hit = false;
    if points.len() < 3 {
        return false;
    }
    for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            hit = !hit;
        }
    }
    hit
}
pub fn snap(space: &Space, p: Pt, scale: f64, visible: impl Fn(&Primitive) -> bool) -> Pt {
    let tol = 10. / scale;
    let view = Rect {
        min: Pt(p.0 - tol, p.1 - tol),
        max: Pt(p.0 + tol, p.1 + tol),
    };
    let mut nearest = (tol, p);
    for id in space.query(view) {
        let item = &space.items[id];
        if !visible(item) {
            continue;
        }
        // Only explicit LINE endpoints and true POINT positions qualify, not curve tessellation samples.
        if matches!(item.kind.as_str(), "LINE" | "POINT") {
            if let Shape::Path { points, .. } = &item.shape {
                for q in points.iter().copied().chain(
                    points
                        .windows(2)
                        .map(|v| Pt((v[0].0 + v[1].0) * 0.5, (v[0].1 + v[1].1) * 0.5)),
                ) {
                    let d = q.distance(p);
                    if d < nearest.0 && item.clips.iter().all(|r| r.intersects(Rect::point(q))) {
                        nearest = (d, q);
                    }
                }
            }
        }
    }
    nearest.1
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Mark {
    pub space: String,
    pub points: Vec<Pt>,
    pub caption: String,
    pub closed: bool,
}
#[derive(Serialize, Deserialize)]
struct Review {
    schema: u32,
    source_sha256: String,
    unit: String,
    scale: f64,
    marks: Vec<Mark>,
}
pub fn save_review(
    path: &Path,
    drawing: &Drawing,
    unit: &str,
    scale: f64,
    marks: &[Mark],
) -> Result<()> {
    let data = Review {
        schema: 1,
        source_sha256: drawing.sha256.clone(),
        unit: unit.into(),
        scale,
        marks: marks.to_vec(),
    };
    fs::write(path, serde_json::to_vec_pretty(&data)?)?;
    Ok(())
}
pub fn load_review(path: &Path, drawing: &Drawing) -> Result<(String, f64, Vec<Mark>)> {
    ensure!(fs::metadata(path)?.len() < 16 * 1024 * 1024, "批注文件过大");
    let data: Review = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        data.schema == 1 && data.source_sha256 == drawing.sha256,
        "批注文件与本图不匹配"
    );
    ensure!(
        data.scale.is_finite()
            && data.scale > 0.
            && data
                .marks
                .iter()
                .all(|m| m.points.iter().all(|p| p.finite())
                    && drawing.spaces.iter().any(|s| s.name == m.space)),
        "批注比例、坐标或图纸空间无效"
    );
    Ok((data.unit, data.scale, data.marks))
}
fn xml(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn svg_path(out: &mut String, points: &[Pt], closed: bool, screen: impl Fn(Pt) -> (f64, f64)) {
    for (i, p) in points.iter().enumerate() {
        let (x, y) = screen(*p);
        let _ = write!(out, "{}{x:.3} {y:.3}", if i == 0 { 'M' } else { 'L' });
    }
    if closed && !points.is_empty() {
        out.push('Z');
    }
}
pub fn svg(
    drawing: &Drawing,
    space: &Space,
    layer_view: &LayerView,
    marks: &[Mark],
) -> Result<String> {
    let bounds = space
        .items
        .iter()
        .filter(|p| layer_view.visible(p, &drawing.layers))
        .map(|item| item.bounds)
        .reduce(Rect::join)
        .context("当前没有可导出的可见图元")?;
    let cam = Camera::fit(bounds, [2400., 1490.], 0);
    let screen = |p: Pt| {
        (
            1200. + (p.0 - cam.center.0) * cam.scale,
            745. + (cam.center.1 - p.1) * cam.scale,
        )
    };
    let mut out = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="2400" height="1600" viewBox="0 0 2400 1600"><rect width="2400" height="1600" fill="white"/><g font-family="Microsoft YaHei, Noto Sans CJK SC, sans-serif">"#,
    );
    for (i, item) in space
        .items
        .iter()
        .enumerate()
        .filter(|(_, p)| layer_view.visible(p, &drawing.layers))
    {
        let mut clips = 0;
        for c in &item.clips {
            let (x, y) = screen(Pt(c.min.0, c.max.1));
            let (x2, y2) = screen(Pt(c.max.0, c.min.1));
            let _ = write!(
                out,
                r#"<defs><clipPath id="c{i}_{clips}"><rect x="{x:.3}" y="{y:.3}" width="{:.3}" height="{:.3}"/></clipPath></defs><g clip-path="url(#c{i}_{clips})">"#,
                x2 - x,
                y2 - y
            );
            clips += 1;
        }
        let [r, g, b] = if item.ink.iter().all(|v| *v > 220) {
            [23, 31, 35]
        } else {
            item.ink
        };
        let color = format!("#{r:02x}{g:02x}{b:02x}");
        match &item.shape {
            Shape::Path {
                points,
                closed,
                filled,
            } => {
                if points.len() == 1 {
                    let (x, y) = screen(points[0]);
                    let _ = write!(
                        out,
                        r#"<circle cx="{x:.3}" cy="{y:.3}" r="1" fill="{color}"/>"#
                    );
                } else {
                    let _ = write!(
                        out,
                        r#"<path stroke="{color}" stroke-width="0.75" fill="{}" d=""#,
                        if *filled { &color } else { "none" }
                    );
                    svg_path(&mut out, points, *closed, screen);
                    out.push_str("\"/>");
                }
            }
            Shape::Hatch(loops) => {
                let _ = write!(out, r#"<path fill="{color}" fill-rule="evenodd" d=""#);
                for pts in loops {
                    svg_path(&mut out, pts, true, screen);
                }
                out.push_str("\"/>");
            }
            Shape::Text {
                at,
                value,
                height,
                angle,
                width,
            } => {
                let (x, y) = screen(*at);
                let size = (height * cam.scale).abs();
                if size >= 0.4 {
                    let _ = write!(
                        out,
                        r#"<g transform="translate({x:.3} {y:.3}) rotate({:.3}) scale({:.4} 1)">"#,
                        -angle.to_degrees(),
                        width.clamp(0.1, 20.)
                    );
                    for (j, line) in value.lines().enumerate() {
                        let _ = write!(
                            out,
                            r#"<text x="0" y="{:.3}" fill="{color}" font-size="{size:.3}">{}</text>"#,
                            j as f64 * size * 1.1,
                            xml(line)
                        );
                    }
                    out.push_str("</g>");
                }
            }
        }
        for _ in 0..clips {
            out.push_str("</g>");
        }
    }
    for mark in marks
        .iter()
        .filter(|m| m.space == space.name && !m.points.is_empty())
    {
        out.push_str(r##"<path stroke="#a35708" stroke-width="1.5" fill="none" d=""##);
        svg_path(&mut out, &mark.points, mark.closed, screen);
        out.push_str("\"/>");
        let (x, y) = screen(mark.points[0]);
        let _ = write!(
            out,
            r##"<text x="{:.3}" y="{:.3}" fill="#a35708" font-size="16">{}</text>"##,
            x + 6.,
            y - 6.,
            xml(&mark.caption)
        );
    }
    let missing = space.issues.iter().filter(|i| i.missing).count();
    let _ = write!(
        out,
        r##"<text x="28" y="1555" fill="#364344" font-size="20">TzCAD · 参考图 / Reference · Missing: {missing}</text></g></svg>"##
    );
    Ok(out)
}
pub fn export(path: &Path, format: &str, svg: &str, issues: &[Issue]) -> Result<()> {
    if format == "svg" {
        fs::write(path, svg)?;
    } else {
        let mut options = resvg::usvg::Options::default();
        options.fontdb_mut().load_system_fonts();
        let tree = resvg::usvg::Tree::from_str(svg, &options).context("输出图形无法转换")?;
        match format {
            "png" => {
                let size = tree.size().to_int_size();
                let mut p = resvg::tiny_skia::Pixmap::new(size.width(), size.height())
                    .context("无法分配 PNG 画布")?;
                resvg::render(
                    &tree,
                    resvg::tiny_skia::Transform::identity(),
                    &mut p.as_mut(),
                );
                p.save_png(path)?;
            }
            "pdf" => fs::write(
                path,
                svg2pdf::to_pdf(
                    &tree,
                    svg2pdf::ConversionOptions::default(),
                    svg2pdf::PageOptions::default(),
                )
                .map_err(|error| anyhow::anyhow!("PDF: {error:?}"))?,
            )?,
            _ => anyhow::bail!("不支持的导出格式"),
        }
    }
    let mut report = path.as_os_str().to_owned();
    report.push(".compatibility.json");
    fs::write(Path::new(&report), serde_json::to_vec_pretty(issues)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarter_turns_keep_picking_clips_and_pan_in_world_coordinates() {
        let rect = egui::Rect::from_min_size(egui::pos2(10., 20.), egui::vec2(500., 300.));
        let bounds = Rect {
            min: Pt(-10., -5.),
            max: Pt(10., 5.),
        };
        let point = Pt(8., 3.);
        for turns in 0..4 {
            let mut camera = Camera::fit(bounds, [500., 300.], turns);
            let screen = camera.screen(point, rect);
            assert!(camera.world(screen, rect).distance(point) < 1e-6);
            let clip = camera.screen_box(bounds, rect);
            assert!(clip.contains(screen));
            let zoom_box = camera.world_box(clip, rect);
            assert!(zoom_box.min.distance(bounds.min) < 1e-6);
            assert!(zoom_box.max.distance(bounds.max) < 1e-6);
            let delta = egui::vec2(30., -10.);
            camera.pan(delta);
            assert!(camera.screen(point, rect).distance(screen + delta) < 0.001);
        }
        let camera = Camera::fit(bounds, [500., 300.], 1);
        assert!(camera.screen(Pt(1., 0.), rect).y > rect.center().y);
    }

    #[test]
    fn zoom_keeps_anchor() {
        let r = egui::Rect::from_min_size(egui::pos2(20., 10.), egui::vec2(500., 400.));
        let cursor = egui::pos2(140., 179.);
        let mut cam = Camera {
            center: Pt(1e8, 2e8),
            scale: 0.02,
            turns: 1,
        };
        let before = cam.world(cursor, r);
        cam.zoom(1.4, cursor, r);
        assert!(cam.world(cursor, r).distance(before) < 1e-6);
    }
    #[test]
    fn pick_visibility_and_restore() {
        let layers = vec![
            Layer {
                name: "设备".into(),
                color: [255, 0, 0],
                visible: true,
            },
            Layer {
                name: "块".into(),
                color: [255, 255, 255],
                visible: true,
            },
        ];
        let mut drawing = Drawing {
            spaces: vec![Space::new(
                "模型".into(),
                1,
                1,
                vec![Primitive {
                    shape: Shape::Path {
                        points: vec![Pt(0., 0.), Pt(20., 0.)],
                        closed: false,
                        filled: false,
                    },
                    bounds: Rect {
                        min: Pt(0., 0.),
                        max: Pt(20., 0.),
                    },
                    layer: 0,
                    parents: vec![1],
                    clips: vec![],
                    ink: [255, 0, 0],
                    kind: "LINE".into(),
                    handle: "A".into(),
                }],
                vec![],
            )],
            layers,
            units: 4,
            sha256: "fixture".into(),
            external_refs: vec![],
            warnings: vec![],
        };
        let mut state = LayerView::default();
        let found = |drawing: &Drawing, state: &LayerView| {
            hit(&drawing.spaces[0], Pt(10., 0.), 1., |p| {
                state.visible(p, &drawing.layers)
            })
        };
        assert_eq!(found(&drawing, &state), Some(0));
        state.change(&mut drawing.layers, |l, _| l[1].visible = false);
        assert_eq!(found(&drawing, &state), None);
        assert!(state.restore(&mut drawing.layers));
        assert_eq!(found(&drawing, &state), Some(0));
        state.change(&mut drawing.layers, |_, i| *i = Some(1));
        assert_eq!(found(&drawing, &state), None);
        state.restore(&mut drawing.layers);
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("review.json");
        let marks = vec![Mark {
            space: "模型".into(),
            points: vec![Pt(0., 0.), Pt(3., 4.)],
            caption: "5 mm".into(),
            closed: false,
        }];
        save_review(&base, &drawing, "mm", 1., &marks).unwrap();
        assert_eq!(
            load_review(&base, &drawing).unwrap().2[0].points[0].distance(marks[0].points[1]),
            5.
        );
        let svg = svg(&drawing, &drawing.spaces[0], &state, &marks).unwrap();
        for kind in ["svg", "png", "pdf"] {
            let output = temp.path().join(format!("fixture.{kind}"));
            export(&output, kind, &svg, &[]).unwrap();
            let bytes = fs::read(output).unwrap();
            assert!(bytes.starts_with(match kind {
                "png" => b"\x89PNG",
                "pdf" => b"%PDF",
                _ => b"<svg",
            }));
        }
        drawing.sha256 = "other".into();
        assert!(load_review(&base, &drawing).is_err());
    }
}
