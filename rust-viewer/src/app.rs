mod canvas;
use crate::{
    dwg,
    model::*,
    native,
    view::{self, Camera, Mark},
};
use eframe::egui::{self, Color32, Context, Key};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::Instant,
};

const BACK: Color32 = Color32::from_rgb(14, 20, 24);
const PANEL: Color32 = Color32::from_rgb(25, 34, 39);
const TEAL: Color32 = Color32::from_rgb(115, 223, 185);
const MUTED: Color32 = Color32::from_rgb(172, 190, 192);
const WARN: Color32 = Color32::from_rgb(251, 191, 126);
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Layers,
    Properties,
    Issues,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Select,
    Area,
    Distance,
    Note,
    ZoomBox,
}
struct Session {
    path: PathBuf,
    drawing: Drawing,
    index: usize,
    layer_view: LayerView,
    camera: Option<Camera>,
    views: Vec<Camera>,
    selected: Option<usize>,
    cache: Option<canvas::Frame>,
    marks: Vec<Mark>,
    redo: Vec<Mark>,
    unit: String,
    scale: f64,
}
impl Session {
    fn new(path: PathBuf, drawing: Drawing) -> Self {
        let unit = match drawing.units {
            1 => "in",
            2 => "ft",
            4 => "mm",
            5 => "cm",
            6 => "m",
            _ => "",
        }
        .into();
        Self {
            path,
            drawing,
            index: 0,
            layer_view: LayerView::default(),
            camera: None,
            views: vec![],
            selected: None,
            cache: None,
            marks: vec![],
            redo: vec![],
            unit,
            scale: 1.,
        }
    }
    fn space(&self) -> &Space {
        &self.drawing.spaces[self.index]
    }
    fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    fn fit(&mut self, size: [f32; 2]) {
        let turns = self.camera.map_or(0, |camera| camera.turns);
        if let Some(cam) = self.camera {
            self.views.push(cam);
        }
        self.camera = self
            .space()
            .bounds
            .map(|bounds| Camera::fit(bounds, size, turns));
        self.cache = None;
    }

    fn rotate(&mut self, step: Option<i8>, size: [f32; 2]) {
        let mut camera = self.camera.unwrap_or_else(|| {
            self.space()
                .bounds
                .map(|bounds| Camera::fit(bounds, size, 0))
                .unwrap_or_default()
        });
        let turns = step.map_or(0, |step| (camera.turns as i8 + step).rem_euclid(4) as u8);
        if camera.turns != turns {
            self.views.push(camera);
            camera.turns = turns;
            self.camera = Some(camera);
            self.cache = None;
        }
    }
    fn hide(&mut self, layer: usize, isolate: bool) {
        let parents: Vec<_> = if isolate {
            self.space()
                .items
                .iter()
                .filter(|p| p.layer == layer)
                .flat_map(|p| p.parents.iter().copied())
                .collect()
        } else {
            vec![]
        };
        self.layer_view
            .change(&mut self.drawing.layers, |layers, isolated| {
                layers[layer].visible = isolate;
                if isolate {
                    *isolated = Some(layer);
                    for i in parents {
                        layers[i].visible = true;
                    }
                }
            });
        self.cache = None;
    }
}
struct Loaded {
    path: PathBuf,
    time: u128,
    result: Result<Drawing, String>,
    recovering: bool,
}
struct NativeDialog {
    settings: native::setup::Settings,
    installations: Vec<native::setup::Installation>,
    status: String,
}

pub struct App {
    native_dialog: Option<NativeDialog>,
    docs: Vec<Session>,
    active: usize,
    panel: Panel,
    show_panel: bool,
    filter: String,
    query: String,
    command: String,
    status: String,
    mode: Mode,
    points: Vec<Pt>,
    label: String,
    tx: mpsc::Sender<Loaded>,
    rx: mpsc::Receiver<Loaded>,
    pending: usize,
    opening: Vec<PathBuf>,
    snap: bool,
    light: bool,
    last_size: [f32; 2],
    box_start: Option<egui::Pos2>,
    export_status: Option<mpsc::Receiver<Result<PathBuf, String>>>,
    print: bool,
    recent: Vec<PathBuf>,
    nav: Option<Instant>,
    fullscreen: bool,
}
impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, paths: Vec<PathBuf>) -> Self {
        let ctx = &cc.egui_ctx;
        ctx.set_theme(egui::Theme::Dark);
        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = egui::vec2(8., 7.);
        style.visuals.panel_fill = PANEL;
        style.visuals.window_fill = PANEL;
        style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(30, 43, 48);
        style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(38, 69, 66);
        style.visuals.selection.bg_fill = Color32::from_rgb(29, 79, 67);
        ctx.set_style(style);
        let mut fonts = egui::FontDefinitions::default();
        for candidate in [
            r"C:\Windows\Fonts\msyh.ttc",
            r"C:\Windows\Fonts\simsun.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        ] {
            if let Ok(data) = std::fs::read(candidate) {
                fonts
                    .font_data
                    .insert("local-cjk".into(), egui::FontData::from_owned(data).into());
                for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                    fonts
                        .families
                        .entry(family)
                        .or_default()
                        .push("local-cjk".into());
                }
                break;
            }
        }
        ctx.set_fonts(fonts);
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            native_dialog: None,
            docs: vec![],
            active: 0,
            panel: Panel::Layers,
            show_panel: true,
            filter: String::new(),
            query: String::new(),
            command: String::new(),
            status: "就绪".into(),
            mode: Mode::Select,
            points: vec![],
            label: String::new(),
            tx,
            rx,
            pending: 0,
            opening: vec![],
            snap: true,
            light: false,
            last_size: [1000., 650.],
            box_start: None,
            export_status: None,
            print: false,
            recent: vec![],
            nav: None,
            fullscreen: false,
        };
        for file in paths {
            app.open(file, ctx);
        }
        app
    }
    fn doc(&self) -> Option<&Session> {
        self.docs.get(self.active)
    }
    fn doc_mut(&mut self) -> Option<&mut Session> {
        self.docs.get_mut(self.active)
    }
    fn open(&mut self, path: PathBuf, ctx: &Context) {
        if let Some(i) = self.docs.iter().position(|d| d.path == path) {
            self.active = i;
            return;
        }
        if self.opening.contains(&path) {
            return;
        }
        self.opening.push(path.clone());
        self.pending += 1;
        self.status = format!(
            "正在读取 {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let timer = Instant::now();
            let result = dwg::open(&path, None).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Loaded {
                path,
                time: timer.elapsed().as_millis(),
                result,
                recovering: false,
            });
            ctx.request_repaint();
        });
    }
    fn recover(&mut self, ctx: &Context) {
        let Some(doc) = self.doc() else { return };
        let path = doc.path.clone();
        if self.opening.contains(&path) {
            return;
        }
        self.opening.push(path.clone());
        self.pending += 1;
        self.status = "天正正在处理临时副本。请查看 AutoCAD 是否有待确认提示。".into();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let timer = Instant::now();
            let result = (|| {
                let drawing = dwg::open_baseline(&path, None)?;
                native::recover(&path, &drawing)?;
                dwg::open(&path, None)
            })()
            .map_err(|e: anyhow::Error| format!("{e:#}"));
            let _ = tx.send(Loaded {
                path,
                time: timer.elapsed().as_millis(),
                result,
                recovering: true,
            });
            ctx.request_repaint();
        });
    }
    fn browse(&mut self, ctx: &Context) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter("CAD 图纸", &["dwg", "dxf"])
            .pick_files()
        {
            for p in paths {
                self.open(p, ctx);
            }
        }
    }
    fn close(&mut self) {
        if self.active < self.docs.len() {
            self.docs.remove(self.active);
            self.active = self.active.min(self.docs.len().saturating_sub(1));
            self.select_mode(Mode::Select);
        }
    }
    fn select_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.points.clear();
        self.box_start = None;
        self.status = match mode {
            Mode::Select => "左键点选，右键控制图层",
            Mode::Area => "点选顶点，按 Enter 完成",
            Mode::Distance => "点选两个端点",
            Mode::Note => "输入批注内容后点击放置",
            Mode::ZoomBox => "拖动矩形以框选放大",
        }
        .into();
    }
    fn process(&mut self) {
        for msg in self.rx.try_iter() {
            self.pending = self.pending.saturating_sub(1);
            self.opening.retain(|p| p != &msg.path);
            match msg.result {
                Ok(data) if msg.recovering => {
                    if let Some(doc) = self
                        .docs
                        .iter_mut()
                        .find(|d| d.path == msg.path && d.drawing.sha256 == data.sha256)
                    {
                        let before = doc.space().missing;
                        let old_layer = doc
                            .drawing
                            .layers
                            .iter()
                            .map(|l| (l.name.as_str(), l.visible))
                            .collect::<std::collections::HashMap<_, _>>();
                        doc.drawing = Drawing {
                            layers: data
                                .layers
                                .into_iter()
                                .map(|mut layer| {
                                    if let Some(on) = old_layer.get(layer.name.as_str()) {
                                        layer.visible = *on;
                                    }
                                    layer
                                })
                                .collect(),
                            ..data
                        };
                        doc.index = doc.index.min(doc.drawing.spaces.len() - 1);
                        doc.layer_view = LayerView::default();
                        doc.selected = None;
                        doc.cache = None;
                        self.status =
                            format!("天正处理结束 · 缺失记录 {before} → {}", doc.space().missing);
                    }
                }
                Ok(data) => {
                    self.recent.retain(|x| x != &msg.path);
                    self.recent.insert(0, msg.path.clone());
                    self.recent.truncate(10);
                    let doc = Session::new(msg.path, data);
                    self.status =
                        format!("已打开 {} · {:.2} 秒", doc.name(), msg.time as f64 / 1000.);
                    self.docs.push(doc);
                    self.active = self.docs.len() - 1;
                    self.points.clear();
                }
                Err(e) => self.status = e,
            }
        }
        if let Some(r) = self.export_status.as_ref().and_then(|r| r.try_recv().ok()) {
            self.export_status = None;
            match r {
                Ok(p) => {
                    if self.print {
                        open_default(&p);
                    }
                    self.status = format!("已保存 {}", p.display());
                }
                Err(e) => self.status = e,
            }
        }
    }
    fn selected_layer(&self) -> Option<usize> {
        let d = self.doc()?;
        d.selected
            .and_then(|i| d.space().items.get(i))
            .map(|p| p.layer)
    }
    fn layer_action(&mut self, layer: Option<usize>, isolate: bool) {
        if let (Some(doc), Some(layer)) = (self.doc_mut(), layer) {
            let name = doc.drawing.layers[layer].name.clone();
            doc.hide(layer, isolate);
            self.status = format!("{} {name}", if isolate { "仅显示" } else { "已关闭" });
        }
    }
    fn restore(&mut self) {
        if let Some(d) = self.doc_mut() {
            if d.layer_view.restore(&mut d.drawing.layers) {
                d.cache = None;
                self.status = "已恢复图层显隐".into();
            }
        }
    }
    fn find(&mut self) {
        let query = self.query.trim().to_lowercase();
        if query.is_empty() {
            return;
        }
        let size = self.last_size;
        if let Some(d) = self.doc_mut() {
            let start = d.selected.map_or(0, |i| i + 1);
            let items = &d.space().items;
            let n = items.len();
            if let Some(i)=(0..n).map(|i|(start+i)%n).find(|&i|{
                let p=&items[i];p.handle.eq_ignore_ascii_case(&query)||matches!(&p.shape, Shape::Text{value,..} if value.to_lowercase().contains(&query))
            }){
                let b=items[i].bounds;d.selected=Some(i);
                if let Some(cam)=d.camera{d.views.push(cam);}
                d.camera=Some(Camera::fit(Rect{min:Pt(b.min.0-2.,b.min.1-2.),max:Pt(b.max.0+2.,b.max.1+2.)},size,d.camera.map_or(0, |camera| camera.turns)));
                self.status="已定位匹配对象".into();return
            }
        }
        self.status = "没有匹配的可读图元".into()
    }
    fn measure(&mut self) {
        let area = self.mode == Mode::Area;
        let points = std::mem::take(&mut self.points);
        if points.len() < if area { 3 } else { 2 } {
            self.points = points;
            return;
        }
        if let Some(d) = self.doc_mut() {
            if d.unit.is_empty() || !d.scale.is_finite() || d.scale <= 0. {
                self.points = points;
                self.status = "请在测量菜单设置单位及比例".into();
                return;
            }
            if area && self_crosses(&points) {
                self.status = "面积轮廓有交叉，请按边界顺序重新点选。".into();
                return;
            }
            let value = if area {
                polygon_area(&points) * d.scale * d.scale
            } else {
                points[0].distance(points[1]) * d.scale
            };
            let caption = format!("{value:.3} {}{}", d.unit, if area { "²" } else { "" });
            d.marks.push(Mark {
                space: d.space().name.clone(),
                points,
                caption: caption.clone(),
                closed: area,
            });
            d.redo.clear();
            self.status = caption;
        }
    }
    fn review_change(&mut self, redo: bool) {
        if let Some(d) = self.doc_mut() {
            if redo {
                if let Some(m) = d.redo.pop() {
                    d.marks.push(m);
                }
            } else if let Some(m) = d.marks.pop() {
                d.redo.push(m);
            }
        }
    }
    fn review_file(&mut self, save: bool) {
        let Some(d) = self.doc_mut() else { return };
        let dlg = rfd::FileDialog::new().add_filter("Rust 版独立批注", &["json"]);
        let result = if save {
            let Some(path) = dlg.set_file_name("review.tzreview.json").save_file() else {
                return;
            };
            view::save_review(&path, &d.drawing, &d.unit, d.scale, &d.marks)
        } else {
            let Some(path) = dlg.pick_file() else { return };
            view::load_review(&path, &d.drawing).map(|(unit, scale, marks)| {
                d.unit = unit;
                d.scale = scale;
                d.marks = marks;
                d.redo.clear();
            })
        };
        self.status = match result {
            Ok(()) => if save {
                "已保存独立批注"
            } else {
                "已读取独立批注"
            }
            .into(),
            Err(e) => e.to_string(),
        };
    }
    fn export(&mut self, ctx: &Context, format: &str, print: bool) {
        if self.export_status.is_some() {
            return;
        }
        let Some(d) = self.doc() else { return };
        let Some(path) = rfd::FileDialog::new()
            .add_filter(format, &[format])
            .set_file_name(format!("reference.{format}"))
            .save_file()
        else {
            return;
        };
        if std::fs::canonicalize(&path)
            .ok()
            .zip(std::fs::canonicalize(&d.path).ok())
            .is_some_and(|(a, b)| a == b)
        {
            self.status = "请选择独立的导出路径".into();
            return;
        }
        let svg = match view::svg(&d.drawing, d.space(), &d.layer_view, &d.marks) {
            Ok(s) => s,
            Err(e) => {
                self.status = e.to_string();
                return;
            }
        };
        let issues = d.space().issues.clone();
        let (tx, rx) = mpsc::channel();
        self.export_status = Some(rx);
        self.print = print;
        self.status = "正在生成参考图…".into();
        let ctx = ctx.clone();
        let format = format.to_string();
        std::thread::spawn(move || {
            let result = view::export(&path, &format, &svg, &issues)
                .map(|_| path)
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    fn execute(&mut self, ctx: &Context) {
        let size = self.last_size;
        let text = std::mem::take(&mut self.command);
        let text = text.trim();
        match text.to_ascii_uppercase().as_str() {
            "OPEN" => self.browse(ctx),
            "FIT" | "ZOOM E" => {
                if let Some(d) = self.doc_mut() {
                    d.fit(size);
                }
            }
            "DIST" => self.select_mode(Mode::Distance),
            "AREA" => self.select_mode(Mode::Area),
            "TEXT" => self.select_mode(Mode::Note),
            "LAYOFF" => self.layer_action(self.selected_layer(), false),
            "LAYISO" => self.layer_action(self.selected_layer(), true),
            "LAYUNISO" => self.restore(),
            "UNDO" => self.review_change(false),
            "REDO" => self.review_change(true),
            "PNG" => self.export(ctx, "png", false),
            "PDF" => self.export(ctx, "pdf", false),
            _ => {
                if text
                    .get(..5)
                    .is_some_and(|s| s.eq_ignore_ascii_case("find "))
                {
                    self.query = text[5..].to_owned();
                    self.find();
                } else if !text.is_empty() {
                    self.status="命令可用：OPEN / FIT / DIST / AREA / TEXT / FIND / LAYOFF / LAYISO / LAYUNISO / PNG / PDF".into();
                }
            }
        }
    }
    fn toggle_fullscreen(&mut self, ctx: &Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    fn top(&mut self, ctx: &Context) {
        let size = self.last_size;
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.add_space(4.);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("TzCAD").size(24.).color(TEAL).strong());
                ui.add_space(9.);
                if ui.button("打开").on_hover_text("Ctrl+O").clicked() {
                    self.browse(ctx);
                }
                ui.menu_button("最近", |ui| {
                    for path in self.recent.clone() {
                        if ui
                            .button(path.file_name().unwrap_or_default().to_string_lossy())
                            .clicked()
                        {
                            ui.close();
                            self.open(path, ctx);
                        }
                    }
                });
                if ui.button("关闭").clicked() {
                    self.close();
                }
                ui.separator();
                if ui.button("全图").clicked() {
                    if let Some(d) = self.doc_mut() {
                        d.fit(size);
                    }
                }
                if ui.button("框选").clicked() {
                    self.select_mode(Mode::ZoomBox);
                }
                if ui.button("上一视图").clicked() {
                    if let Some(d) = self.doc_mut() {
                        if let Some(cam) = d.views.pop() {
                            d.camera = Some(cam);
                        }
                    }
                }
                ui.separator();
                let turns = self.doc().and_then(|d| d.camera).map_or(0, |c| c.turns);
                ui.add_enabled_ui(self.doc().is_some(), |ui| {
                    ui.menu_button(format!("旋转 {}°", u16::from(turns) * 90), |menu| {
                        for (label, step) in [
                            ("顺时针 90° · E", Some(1)),
                            ("逆时针 90° · Q", Some(-1)),
                            ("恢复 0°", None),
                        ] {
                            if menu.button(label).clicked() {
                                if let Some(d) = self.doc_mut() {
                                    d.rotate(step, size);
                                }
                                menu.close();
                            }
                        }
                    });
                });
                if ui
                    .button(if self.fullscreen {
                        "退出全屏"
                    } else {
                        "全屏"
                    })
                    .on_hover_text("F11 切换全屏 · Esc 退出")
                    .clicked()
                {
                    self.toggle_fullscreen(ctx);
                }
                ui.separator();
                ui.menu_button("测量与批注", |ui| {
                    if ui.button("测距").clicked() {
                        self.select_mode(Mode::Distance);
                        ui.close();
                    }
                    if ui.button("面积").clicked() {
                        self.select_mode(Mode::Area);
                        ui.close();
                    }
                    if ui.button("文字批注").clicked() {
                        self.select_mode(Mode::Note);
                        ui.close();
                    }
                    ui.checkbox(&mut self.snap, "捕捉线端点和中点");
                    if ui.button("撤销批注").clicked() {
                        self.review_change(false);
                    }
                    if ui.button("重做批注").clicked() {
                        self.review_change(true);
                    }
                    if ui.button("保存批注").clicked() {
                        self.review_file(true);
                    }
                    if ui.button("加载批注").clicked() {
                        self.review_file(false);
                    }
                    if let Some(doc) = self.doc_mut() {
                        ui.separator();
                        ui.label("图纸单位与比例");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut doc.unit)
                                    .desired_width(48.)
                                    .hint_text("mm"),
                            );
                            ui.add(
                                egui::DragValue::new(&mut doc.scale)
                                    .range(1e-9..=1e9)
                                    .speed(0.05),
                            );
                        });
                    }
                });
                ui.menu_button("导出", |ui| {
                    for (label, format, print) in [
                        ("参考图 PNG", "png", false),
                        ("矢量 PDF", "pdf", false),
                        ("矢量 SVG", "svg", false),
                        ("保存 PDF 并打开打印", "pdf", true),
                    ] {
                        if ui.button(label).clicked() {
                            ui.close();
                            self.export(ctx, format, print);
                        }
                    }
                    if ui.button("兼容性 JSON").clicked() {
                        if let Some(d) = self.doc() {
                            if let Some(p) = rfd::FileDialog::new()
                                .set_file_name("compatibility.json")
                                .save_file()
                            {
                                self.status = serde_json::to_vec_pretty(&d.space().issues)
                                    .map_err(|e| e.to_string())
                                    .and_then(|v| std::fs::write(p, v).map_err(|e| e.to_string()))
                                    .map_or_else(|e| e, |_| "已保存兼容性报告".into());
                            }
                        }
                        ui.close();
                    }
                });
                if self.doc().is_some_and(|d| {
                    d.space()
                        .issues
                        .iter()
                        .any(|i| i.missing && i.kind.starts_with("TCH_"))
                }) && ui
                    .button("天正补全")
                    .on_hover_text("使用本机 AutoCAD 2023 和天正 T30")
                    .clicked()
                {
                    self.recover(ctx);
                }
                ui.separator();
                if ui.small_button("天正设置").clicked() {
                    self.native_dialog = Some(NativeDialog {
                        settings: native::setup::Settings::load(),
                        installations: native::setup::installed(),
                        status: String::new(),
                    });
                }
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .desired_width(138.)
                        .hint_text("文字或句柄")
                        .id_salt("search"),
                );
                if ui.button("查找").clicked()
                    || field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
                {
                    self.find();
                }
                if ui.button("侧栏").on_hover_text("F4").clicked() {
                    self.show_panel = !self.show_panel;
                }
                if ui
                    .small_button(if self.light {
                        "深色画布"
                    } else {
                        "浅色画布"
                    })
                    .clicked()
                {
                    self.light = !self.light;
                }
            });
            ui.add_space(4.);
            if !self.docs.is_empty() {
                egui::ScrollArea::horizontal()
                    .id_salt("docs")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (i, d) in self.docs.iter().enumerate() {
                                if ui
                                    .selectable_label(i == self.active, d.name())
                                    .on_hover_text(d.path.display().to_string())
                                    .clicked()
                                {
                                    self.active = i;
                                    self.points.clear();
                                }
                            }
                        });
                    });
            }
        });
    }

    fn native_settings(&mut self, ctx: &Context) {
        let Some(dialog) = self.native_dialog.as_mut() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        egui::Window::new("天正设置")
            .open(&mut open)
            .collapsible(false)
            .default_width(575.)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("重新检测").clicked() {
                        dialog.installations = native::setup::installed();
                    }
                    if ui.button("使用自动识别").clicked() {
                        dialog.settings.acad.clear();
                        dialog.settings.profile.clear();
                    }
                });
                egui::ComboBox::from_id_salt("installed-cad")
                    .selected_text(format!(
                        "检测到 {} 项 AutoCAD / 天正配置",
                        dialog.installations.len()
                    ))
                    .show_ui(ui, |ui| {
                        for item in &dialog.installations {
                            if ui
                                .button(format!("{}  ·  {}", item.profile, item.exe.display()))
                                .clicked()
                            {
                                dialog.settings.acad = item.exe.to_string_lossy().into_owned();
                                dialog.settings.profile.clone_from(&item.profile);
                            }
                        }
                    });
                ui.separator();
                ui.label("AutoCAD 程序");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut dialog.settings.acad)
                            .desired_width(430.)
                            .hint_text("自动识别或选择 acad.exe"),
                    );
                    if ui.button("选择").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Windows 程序", &["exe"])
                            .pick_file()
                        {
                            dialog.settings.acad = path.to_string_lossy().into_owned();
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("天正配置");
                    ui.add(
                        egui::TextEdit::singleline(&mut dialog.settings.profile)
                            .hint_text("自动识别，例如 TArch30V2"),
                    );
                });
                ui.separator();
                ui.label("天正启动器");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut dialog.settings.launcher)
                            .desired_width(430.)
                            .hint_text("可选，选择天正安装目录下的 TGStart.exe"),
                    );
                    if ui.button("选择").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Windows 程序", &["exe"])
                            .pick_file()
                        {
                            dialog.settings.launcher = path.to_string_lossy().into_owned();
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("检查配置").clicked() {
                        dialog.status = match dialog.settings.resolve(&dialog.installations) {
                            Ok((exe, profile)) => format!("可用配置：{profile}\n{}", exe.display()),
                            Err(error) => error.to_string(),
                        };
                    }
                    if ui
                        .add_enabled(
                            !dialog.settings.launcher.trim().is_empty(),
                            egui::Button::new("启动天正"),
                        )
                        .clicked()
                    {
                        dialog.status = dialog.settings.start_launcher().map_or_else(
                            |error| error.to_string(),
                            |_| "已启动天正。配置完成后请重新检测。".into(),
                        );
                    }
                    if ui.button("保存").clicked() {
                        match dialog.settings.save() {
                            Ok(()) => {
                                self.status = "已保存本机天正设置。".into();
                                close = true;
                            }
                            Err(error) => dialog.status = error.to_string(),
                        }
                    }
                });
                if !dialog.status.is_empty() {
                    ui.label(&dialog.status);
                }
            });
        if close || !open {
            self.native_dialog = None;
        }
    }

    fn side(&mut self, ctx: &Context) {
        if !self.show_panel {
            return;
        }
        egui::SidePanel::right("inspection")
            .default_width(305.)
            .min_width(220.)
            .resizable(true)
            .show(ctx, |ui| {
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.panel, Panel::Layers, "图层");
                    ui.selectable_value(&mut self.panel, Panel::Properties, "属性");
                    ui.selectable_value(&mut self.panel, Panel::Issues, "兼容性");
                });
                ui.separator();
                if self.doc().is_none() {
                    ui.weak("打开图纸后在这里检查内容");
                    return;
                }
                match self.panel {
                    Panel::Layers => {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.filter)
                                .hint_text("搜索图层")
                                .desired_width(f32::INFINITY),
                        );
                        let filter = self.filter.to_lowercase();
                        let d = &mut self.docs[self.active];
                        let selected = d
                            .selected
                            .and_then(|id| d.space().items.get(id))
                            .map(|p| p.layer);
                        ui.horizontal(|ui| {
                            for (label, kind) in [("全开", 0), ("全关", 1), ("反选", 2)] {
                                if ui.button(label).clicked() {
                                    d.layer_view.change(&mut d.drawing.layers, |layers, iso| {
                                        *iso = None;
                                        for l in layers {
                                            l.visible = match kind {
                                                0 => true,
                                                1 => false,
                                                _ => !l.visible,
                                            };
                                        }
                                    });
                                    d.cache = None;
                                }
                            }
                            ui.label(format!("{} 层", d.drawing.layers.len()));
                        });
                        let ids: Vec<_> = d
                            .drawing
                            .layers
                            .iter()
                            .enumerate()
                            .filter(|(_, l)| {
                                filter.is_empty() || l.name.to_lowercase().contains(&filter)
                            })
                            .map(|(i, _)| i)
                            .collect();
                        let action = egui::ScrollArea::vertical()
                            .id_salt("layers")
                            .show_rows(ui, 25., ids.len(), |ui, rows| {
                                let mut action = None;
                                for i in rows {
                                    let id = ids[i];
                                    let layer = &d.drawing.layers[id];
                                    let mut visible = layer.visible;
                                    ui.horizontal(|ui| {
                                        if ui.checkbox(&mut visible, "").changed() {
                                            action = Some((id, visible));
                                        }
                                        let [r, g, b] = layer.color;
                                        ui.colored_label(Color32::from_rgb(r, g, b), "■");
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&layer.name).color(
                                                    if Some(id) == selected { TEAL } else { MUTED },
                                                ),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&layer.name);
                                    });
                                }
                                action
                            })
                            .inner;
                        if let Some((id, on)) = action {
                            d.layer_view
                                .change(&mut d.drawing.layers, |layers, _| layers[id].visible = on);
                            d.cache = None;
                        }
                    }
                    Panel::Properties => {
                        let d = self.doc().unwrap();
                        let space = d.space();
                        if let Some(p) = d.selected.and_then(|i| space.items.get(i)) {
                            ui.heading(&p.kind);
                            ui.label(format!("句柄  {}", p.handle));
                            ui.label(format!("图层  {}", d.drawing.layers[p.layer].name));
                            if let Shape::Text { value, .. } = &p.shape {
                                ui.label(value);
                            }
                        } else {
                            ui.heading(d.name());
                            ui.label(format!("当前空间  {}", space.name));
                            ui.label(format!("顶层实体  {}", space.roots));
                            ui.label(format!("绘制图元  {}", space.items.len()));
                            ui.label(format!("外部参照  {}", d.drawing.external_refs.len()));
                        }
                    }
                    Panel::Issues => {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.filter)
                                .hint_text("筛选类型、图层或句柄")
                                .desired_width(f32::INFINITY),
                        );
                        let d = self.doc().unwrap();
                        let space = d.space();
                        let filter = self.filter.to_lowercase();
                        for w in &d.drawing.warnings {
                            ui.colored_label(WARN, w);
                        }
                        if !d.drawing.external_refs.is_empty() {
                            ui.colored_label(WARN, "外部参照需在原生 CAD 绑定后核对。");
                        }
                        for (kind, count) in missing_by_type(&space.issues).iter().take(6) {
                            ui.label(format!("{kind}  {count}"));
                        }
                        ui.separator();
                        let issues: Vec<_> = space
                            .issues
                            .iter()
                            .filter(|v| {
                                filter.is_empty()
                                    || v.kind.to_lowercase().contains(&filter)
                                    || v.layer.to_lowercase().contains(&filter)
                                    || v.handle.to_lowercase().contains(&filter)
                            })
                            .collect();
                        let show = egui::ScrollArea::vertical()
                            .id_salt("issues")
                            .show_rows(ui, 26., issues.len(), |ui, rows| {
                                let mut selected = None;
                                for i in rows {
                                    let v = issues[i];
                                    let text = format!(
                                        "{}  {}  {}",
                                        if v.missing { "缺失" } else { "提示" },
                                        v.kind,
                                        v.handle
                                    );
                                    let item = ui
                                        .add(
                                            egui::Label::new(
                                                egui::RichText::new(text).color(if v.missing {
                                                    WARN
                                                } else {
                                                    MUTED
                                                }),
                                            )
                                            .truncate()
                                            .sense(egui::Sense::click()),
                                        )
                                        .on_hover_text(format!("{}\n{}", v.layer, v.message));
                                    if item.double_clicked() && !v.handle.is_empty() {
                                        selected = Some(v.handle.clone());
                                    }
                                }
                                selected
                            })
                            .inner;
                        if let Some(h) = show {
                            self.query = h;
                            self.find();
                        }
                    }
                }
            });
    }
    fn bottom(&mut self, ctx: &Context) {
        egui::TopBottomPanel::bottom("footer").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if let Some(d) = self.doc_mut() {
                    let mut i = d.index;
                    egui::ComboBox::from_id_salt("space")
                        .selected_text(&d.space().name)
                        .show_ui(ui, |ui| {
                            for (n, space) in d.drawing.spaces.iter().enumerate() {
                                ui.selectable_value(&mut i, n, &space.name);
                            }
                        });
                    if i != d.index {
                        d.index = i;
                        d.selected = None;
                        d.cache = None;
                        d.camera = None;
                        self.points.clear();
                    }
                }
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.command)
                        .desired_width(178.)
                        .hint_text("输入命令"),
                );
                if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    self.execute(ctx);
                }
                if self.pending > 0 || self.export_status.is_some() {
                    ui.spinner();
                }
                ui.add(egui::Label::new(&self.status).truncate())
                    .on_hover_text(&self.status);
            });
        });
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.process();
        for f in ctx.input(|i| i.raw.dropped_files.clone()) {
            if let Some(path) = f.path {
                self.open(path, ctx);
            }
        }
        let keys = ctx.input(|i| {
            (
                i.modifiers.ctrl && i.key_pressed(Key::O),
                i.modifiers.ctrl && i.key_pressed(Key::Z),
                i.modifiers.ctrl && i.key_pressed(Key::Y),
                i.key_pressed(Key::F4),
                i.key_pressed(Key::Home),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::Enter),
            )
        });
        if keys.0 {
            self.browse(ctx);
        }
        let size = self.last_size;
        if ctx.input(|i| i.key_pressed(Key::F11)) {
            self.toggle_fullscreen(ctx);
        }
        if !ctx.wants_keyboard_input() {
            let turn = ctx.input(|i| match (i.key_pressed(Key::Q), i.key_pressed(Key::E)) {
                (true, false) => Some(-1),
                (false, true) => Some(1),
                _ => None,
            });
            if let Some(step) = turn {
                if let Some(d) = self.doc_mut() {
                    d.rotate(Some(step), size);
                }
            }
            if keys.1 {
                self.review_change(false);
            }
            if keys.2 {
                self.review_change(true);
            }
            if keys.4 {
                if let Some(d) = self.doc_mut() {
                    d.fit(size);
                }
            }
            if keys.6 && self.mode == Mode::Area {
                self.measure();
            }
        }
        if keys.3 {
            self.show_panel = !self.show_panel;
        }
        if keys.5 && self.fullscreen && !ctx.wants_keyboard_input() {
            self.toggle_fullscreen(ctx);
        } else if keys.5 {
            self.select_mode(Mode::Select);
        }
        self.top(ctx);
        self.bottom(ctx);
        self.side(ctx);
        self.canvas(ctx);
        self.native_settings(ctx);
    }
}
fn self_crosses(points: &[Pt]) -> bool {
    let direction = |a: Pt, b: Pt, c: Pt| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    for i in 0..points.len() {
        for j in i + 2..points.len() {
            let end = (j + 1) % points.len();
            if end == i {
                continue;
            }
            let [a, b, c, d] = [
                points[i],
                points[(i + 1) % points.len()],
                points[j],
                points[end],
            ];
            if direction(a, b, c) * direction(a, b, d) < 0.
                && direction(c, d, a) * direction(c, d, b) < 0.
            {
                return true;
            }
        }
    }
    false
}
fn open_default(path: &Path) {
    #[cfg(target_os = "windows")]
    let program = "explorer.exe";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let program = "xdg-open";
    let _ = std::process::Command::new(program).arg(path).spawn();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn area_behaviour() {
        assert!(self_crosses(&[
            Pt(0., 0.),
            Pt(2., 2.),
            Pt(0., 2.),
            Pt(2., 0.)
        ]));
        let rectangle = [Pt(0., 0.), Pt(4., 0.), Pt(4., 3.), Pt(0., 3.)];
        assert!(!self_crosses(&rectangle));
        assert_eq!(polygon_area(&rectangle) * 2_f64.powi(2), 48.);
    }
}
