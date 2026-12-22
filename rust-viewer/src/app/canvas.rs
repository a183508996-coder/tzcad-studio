use super::*;
use eframe::egui::{Pos2, Rect as Box2, Sense, Stroke, Vec2};

pub(super) struct Frame {
    camera: Camera,
    rect: Box2,
    light: bool,
    shapes: Vec<(Box2, egui::Shape)>,
    count: usize,
}
impl App {
    pub(super) fn canvas(&mut self, ctx: &Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BACK).inner_margin(12))
            .show(ctx, |ui| {
                if self.doc().is_none() {
                    ui.vertical_centered(|ui| {
                        ui.add_space((ui.available_height() * 0.32).max(20.));
                        ui.label(
                            egui::RichText::new("TzCAD Studio")
                                .color(TEAL)
                                .size(34.)
                                .strong(),
                        );
                        ui.label("打开 DWG / DXF，或将图纸拖到窗口。");
                        ui.add_space(8.);
                        if ui.button("打开图纸").clicked() {
                            self.browse(ctx);
                        }
                    });
                    return;
                }
                let layer = self.selected_layer();
                let issue_count = self
                    .doc()
                    .map(|d| {
                        let space = d.space();
                        (
                            space.missing,
                            space.issues.len() - space.missing,
                            d.drawing.external_refs.len(),
                            !d.drawing.warnings.is_empty(),
                        )
                    })
                    .unwrap_or_default();
                ui.horizontal_wrapped(|ui| {
                    if let Some(layer) = layer {
                        ui.label(
                            egui::RichText::new(&self.doc().unwrap().drawing.layers[layer].name)
                                .color(TEAL),
                        );
                    } else {
                        ui.weak("左键选择 · 中键平移 · 滚轮缩放");
                    }
                    if ui
                        .add_enabled(layer.is_some(), egui::Button::new("关选中层"))
                        .clicked()
                    {
                        self.layer_action(layer, false);
                    }
                    if ui
                        .add_enabled(layer.is_some(), egui::Button::new("仅此层"))
                        .clicked()
                    {
                        self.layer_action(layer, true);
                    }
                    if ui.button("恢复显隐").clicked() {
                        self.restore();
                    }
                    let (missing, notes, references, decoder_warning) = issue_count;
                    let warning = missing > 0 || references > 0 || decoder_warning;
                    if (notes > 0 || warning)
                        && ui
                            .button(
                                egui::RichText::new(format!(
                                    "{missing} 项缺失 · {references} 个外参 · {notes} 项提示"
                                ))
                                .color(if warning {
                                    WARN
                                } else {
                                    MUTED
                                }),
                            )
                            .clicked()
                    {
                        self.panel = Panel::Issues;
                        self.show_panel = true;
                    }
                });
                if self.mode == Mode::Note {
                    ui.add(egui::TextEdit::singleline(&mut self.label).hint_text("批注内容"));
                }
                let size = ui.available_size().max(Vec2::splat(28.));
                self.last_size = [size.x, size.y];
                let (response, painter) = ui.allocate_painter(size, Sense::click_and_drag());
                let rect = response.rect;
                let mode = self.mode;
                let light = self.light;
                let snap = self.snap;
                let pointer = ctx.input(|i| i.pointer.hover_pos());
                let delta = ctx.input(|i| i.pointer.delta());
                let mut layer_action = None;
                let mut completed_box = false;
                let mut next_point = None;
                let d = &mut self.docs[self.active];
                let mut camera = d.camera.unwrap_or_else(|| {
                    d.space()
                        .bounds
                        .map(|b| Camera::fit(b, self.last_size))
                        .unwrap_or_default()
                });
                let pan = response.dragged_by(egui::PointerButton::Middle)
                    || response.dragged_by(egui::PointerButton::Primary)
                        && ui.input(|i| i.key_down(Key::Space));
                let delay = std::time::Duration::from_millis(130);
                if response.hovered() {
                    let wheel = ui.input(|i| i.raw_scroll_delta.y);
                    if wheel != 0. {
                        if let Some(pos) = pointer {
                            camera.zoom((wheel as f64 * 0.003).exp().clamp(0.2, 5.), pos, rect);
                            self.nav = Some(Instant::now() + delay);
                        }
                    }
                }
                if pan && delta != Vec2::ZERO {
                    if response.drag_started() {
                        d.views.push(camera);
                    }
                    camera.pan(delta);
                    self.nav = Some(Instant::now() + delay);
                }
                if mode == Mode::ZoomBox && !pan {
                    if response.drag_started_by(egui::PointerButton::Primary) {
                        self.box_start = pointer;
                    }
                    if response.drag_stopped() {
                        if let Some((a, b)) = self.box_start.take().zip(pointer) {
                            if a.distance(b) > 8. {
                                let r = Box2::from_two_pos(a, b);
                                d.views.push(camera);
                                camera = Camera::fit(
                                    Rect {
                                        min: camera.world(r.left_bottom(), rect),
                                        max: camera.world(r.right_top(), rect),
                                    },
                                    self.last_size,
                                );
                            }
                        }
                        completed_box = true;
                    }
                }
                d.camera = Some(camera);
                if let Some(pos) = response.interact_pointer_pos() {
                    let world = camera.world(pos, rect);
                    let visible = |p: &Primitive| d.layer_view.visible(p, &d.drawing.layers);
                    if response.secondary_clicked() || response.clicked() && mode == Mode::Select {
                        d.selected = view::hit(d.space(), world, camera.scale, visible);
                        if let Some(i) = d.selected {
                            self.status = format!(
                                "选中图层  {}",
                                d.drawing.layers[d.space().items[i].layer].name
                            );
                        }
                    } else if response.clicked()
                        && matches!(mode, Mode::Area | Mode::Distance | Mode::Note)
                    {
                        let p = if snap {
                            view::snap(d.space(), world, camera.scale, visible)
                        } else {
                            world
                        };
                        if mode == Mode::Note && !self.label.trim().is_empty() {
                            d.marks.push(Mark {
                                space: d.space().name.clone(),
                                points: vec![p],
                                caption: self.label.trim().into(),
                                closed: false,
                            });
                            d.redo.clear();
                        } else if mode != Mode::Note {
                            next_point = Some(p);
                        }
                    }
                }
                response.context_menu(|menu| {
                    if let Some(layer) = d
                        .selected
                        .and_then(|i| d.space().items.get(i))
                        .map(|p| p.layer)
                    {
                        if menu
                            .button(format!("关闭图层 {}", d.drawing.layers[layer].name))
                            .clicked()
                        {
                            layer_action = Some((layer, false));
                            menu.close();
                        }
                        if menu.button("仅显示此层").clicked() {
                            layer_action = Some((layer, true));
                            menu.close();
                        }
                    }
                    if menu.button("恢复图层").clicked() {
                        if d.layer_view.restore(&mut d.drawing.layers) {
                            d.cache = None;
                        }
                        menu.close();
                    }
                });
                let fast = self.nav.is_some_and(|t| Instant::now() < t);
                if fast {
                    ctx.request_repaint_after(delay);
                }
                draw(d, &painter, camera, rect, light, fast);
                if let Some(item) = d.selected.and_then(|id| d.space().items.get(id)) {
                    painter.circle_stroke(
                        camera.screen(item.bounds.center(), rect),
                        5.,
                        Stroke::new(1.5_f32, WARN),
                    );
                }
                for mark in d.marks.iter().filter(|m| m.space == d.space().name) {
                    draw_mark(
                        &painter,
                        camera,
                        rect,
                        &mark.points,
                        mark.closed,
                        &mark.caption,
                    );
                }
                if !self.points.is_empty() {
                    let mut points = self.points.clone();
                    if let Some(mouse) = pointer.filter(|p| rect.contains(*p)) {
                        points.push(camera.world(mouse, rect));
                    }
                    draw_mark(&painter, camera, rect, &points, false, "");
                }
                if let Some((a, b)) = self.box_start.zip(pointer) {
                    painter.rect_stroke(
                        Box2::from_two_pos(a, b),
                        0.,
                        Stroke::new(1_f32, TEAL),
                        egui::StrokeKind::Inside,
                    );
                }
                let summary = if fast {
                    "导航预览".into()
                } else {
                    d.cache
                        .as_ref()
                        .map(|f| format!("{} / {} 图元", f.count, d.space().items.len()))
                        .unwrap_or_default()
                };
                painter.text(
                    rect.right_bottom() - egui::vec2(12., 8.),
                    egui::Align2::RIGHT_BOTTOM,
                    summary,
                    egui::FontId::monospace(11.),
                    if light { Color32::DARK_GRAY } else { MUTED },
                );
                if let Some((layer, isolated)) = layer_action {
                    self.layer_action(Some(layer), isolated);
                }
                if completed_box {
                    self.select_mode(Mode::Select);
                }
                if let Some(p) = next_point {
                    self.points.push(p);
                    if self.mode == Mode::Distance && self.points.len() == 2 {
                        self.measure();
                    }
                }
            });
    }
}
fn ink(rgb: [u8; 3], light: bool) -> Color32 {
    if light && rgb.iter().all(|v| *v > 220) {
        Color32::from_rgb(20, 28, 33)
    } else {
        Color32::from_rgb(rgb[0], rgb[1], rgb[2])
    }
}
fn line(mesh: &mut egui::Mesh, a: Pos2, b: Pos2, color: Color32) {
    let d = b - a;
    let len = d.length();
    if !len.is_finite() || len < 0.12 {
        return;
    }
    let normal = egui::vec2(-d.y, d.x) * (0.5 / len);
    let id = mesh.vertices.len() as u32;
    for q in [a + normal, a - normal, b + normal, b - normal] {
        mesh.colored_vertex(q, color);
    }
    mesh.indices
        .extend([id, id + 1, id + 2, id + 2, id + 1, id + 3]);
}
fn outline(
    mesh: &mut egui::Mesh,
    points: &[Pt],
    closed: bool,
    screen: impl Fn(Pt) -> Pos2,
    color: Color32,
) {
    for group in points.windows(2) {
        line(mesh, screen(group[0]), screen(group[1]), color);
    }
    if closed && points.len() > 2 {
        line(
            mesh,
            screen(points[0]),
            screen(*points.last().unwrap()),
            color,
        );
    }
}
fn draw(
    d: &mut Session,
    painter: &egui::Painter,
    camera: Camera,
    rect: Box2,
    light: bool,
    fast: bool,
) {
    painter.rect_filled(rect, 3., if light { Color32::from_gray(245) } else { BACK });
    if !fast {
        if let Some(frame) = &d.cache {
            if frame.camera == camera && frame.rect == rect && frame.light == light {
                for (clip, shape) in &frame.shapes {
                    painter.with_clip_rect(*clip).add(shape.clone());
                }
                return;
            }
        }
    }
    let mut shapes = Vec::new();
    let mut mesh = egui::Mesh::default();
    let mut count = 0;
    let mut batch = rect;
    let flush = |shapes: &mut Vec<_>, mesh: &mut egui::Mesh, clip| {
        if !mesh.indices.is_empty() {
            shapes.push((clip, egui::Shape::mesh(std::mem::take(mesh))));
        }
    };
    for id in d.space().query(camera.visible(rect)) {
        let item = &d.space().items[id];
        if !d.layer_view.visible(item, &d.drawing.layers) {
            continue;
        }
        let screen = |p| camera.screen(p, rect);
        let mut clip = rect;
        for r in &item.clips {
            clip = clip.intersect(Box2::from_two_pos(screen(r.min), screen(r.max)));
        }
        if !clip.is_positive() {
            continue;
        }
        let span = (item.bounds.max.0 - item.bounds.min.0)
            .max(item.bounds.max.1 - item.bounds.min.1)
            * camera.scale;
        if fast && span < 2. {
            continue;
        }
        if batch != clip {
            flush(&mut shapes, &mut mesh, batch);
            batch = clip;
        }
        let color = ink(item.ink, light);
        match &item.shape {
            Shape::Path {
                points,
                closed,
                filled,
            } => {
                if points.len() == 1 {
                    let p = screen(points[0]);
                    line(
                        &mut mesh,
                        p - egui::vec2(1., 0.),
                        p + egui::vec2(1., 0.),
                        color,
                    );
                } else if *filled && points.len() <= 4 && !fast {
                    let base = mesh.vertices.len() as u32;
                    for p in points {
                        mesh.colored_vertex(screen(*p), color);
                    }
                    for i in 2..points.len() as u32 {
                        mesh.indices.extend([base, base + i - 1, base + i]);
                    }
                } else {
                    outline(&mut mesh, points, *closed, screen, color);
                }
            }
            Shape::Hatch(loops) => {
                if fast {
                    for points in loops {
                        outline(&mut mesh, points, true, screen, color);
                    }
                } else {
                    hatch_mesh(&mut mesh, loops, screen, color);
                }
            }
            Shape::Text {
                at,
                value,
                height,
                angle,
                ..
            } => {
                let size = (height.abs() * camera.scale) as f32;
                if size < if fast { 7. } else { 2.5 } || size > 1400. {
                    continue;
                }
                flush(&mut shapes, &mut mesh, batch);
                let p = screen(*at);
                for (j, text) in value.lines().enumerate() {
                    let galley = painter.layout_no_wrap(
                        text.into(),
                        egui::FontId::proportional(size),
                        color,
                    );
                    let shape = egui::epaint::TextShape::new(
                        p + egui::vec2(0., (j as f32 - 0.8) * size * 1.1),
                        galley,
                        color,
                    )
                    .with_angle(-*angle as f32);
                    shapes.push((clip, egui::Shape::Text(shape)));
                }
            }
        }
        count += 1;
    }
    flush(&mut shapes, &mut mesh, batch);
    for (clip, shape) in &shapes {
        painter.with_clip_rect(*clip).add(shape.clone());
    }
    if !fast {
        d.cache = Some(Frame {
            camera,
            rect,
            light,
            shapes,
            count,
        });
    }
}
fn hatch_mesh(
    mesh: &mut egui::Mesh,
    loops: &[Vec<Pt>],
    screen: impl Fn(Pt) -> Pos2,
    color: Color32,
) {
    use lyon_tessellation::{
        BuffersBuilder, FillOptions, FillTessellator, FillVertex, VertexBuffers,
    };
    let mut builder = lyon_path::Path::builder();
    for ring in loops {
        if ring.len() < 3 {
            continue;
        }
        let p = screen(ring[0]);
        builder.begin(lyon_path::math::point(p.x, p.y));
        for p in &ring[1..] {
            let p = screen(*p);
            builder.line_to(lyon_path::math::point(p.x, p.y));
        }
        builder.end(true);
    }
    let mut output: VertexBuffers<Pos2, u32> = VertexBuffers::new();
    if FillTessellator::new()
        .tessellate_path(
            &builder.build(),
            &FillOptions::even_odd(),
            &mut BuffersBuilder::new(&mut output, |v: FillVertex| {
                egui::pos2(v.position().x, v.position().y)
            }),
        )
        .is_ok()
    {
        let base = mesh.vertices.len() as u32;
        for p in output.vertices {
            mesh.colored_vertex(p, color);
        }
        mesh.indices
            .extend(output.indices.into_iter().map(|idx| idx + base));
    }
}
fn draw_mark(
    painter: &egui::Painter,
    camera: Camera,
    rect: Box2,
    points: &[Pt],
    closed: bool,
    caption: &str,
) {
    let Some(first) = points.first() else { return };
    let p = camera.screen(*first, rect);
    let stroke = Stroke::new(1.4_f32, WARN);
    for group in points.windows(2) {
        painter.line_segment(
            [camera.screen(group[0], rect), camera.screen(group[1], rect)],
            stroke,
        );
    }
    if closed && points.len() > 2 {
        painter.line_segment([p, camera.screen(*points.last().unwrap(), rect)], stroke);
    }
    painter.text(
        p + egui::vec2(5., -6.),
        egui::Align2::LEFT_BOTTOM,
        caption,
        egui::FontId::proportional(14.),
        WARN,
    );
}
