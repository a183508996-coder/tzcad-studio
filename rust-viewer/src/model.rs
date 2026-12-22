use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Pt(pub f64, pub f64);
impl Pt {
    pub fn distance(self, b: Self) -> f64 {
        (self.0 - b.0).hypot(self.1 - b.1)
    }
    pub fn finite(self) -> bool {
        self.0.is_finite() && self.1.is_finite()
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub min: Pt,
    pub max: Pt,
}
impl Rect {
    pub fn point(p: Pt) -> Self {
        Self { min: p, max: p }
    }
    pub fn join(self, b: Self) -> Self {
        Self {
            min: Pt(self.min.0.min(b.min.0), self.min.1.min(b.min.1)),
            max: Pt(self.max.0.max(b.max.0), self.max.1.max(b.max.1)),
        }
    }
    pub fn intersects(self, b: Self) -> bool {
        self.max.0 >= b.min.0
            && self.min.0 <= b.max.0
            && self.max.1 >= b.min.1
            && self.min.1 <= b.max.1
    }
    pub fn center(self) -> Pt {
        Pt(
            (self.max.0 + self.min.0) * 0.5,
            (self.max.1 + self.min.1) * 0.5,
        )
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Transform(pub f64, pub f64, pub f64, pub f64, pub f64, pub f64);
impl Transform {
    pub const ID: Self = Self(1., 0., 0., 1., 0., 0.);
    pub fn map(self, p: Pt) -> Pt {
        Pt(
            self.0 * p.0 + self.2 * p.1 + self.4,
            self.1 * p.0 + self.3 * p.1 + self.5,
        )
    }
    pub fn then(self, b: Self) -> Self {
        let p = self.map(Pt(b.4, b.5));
        Self(
            self.0 * b.0 + self.2 * b.1,
            self.1 * b.0 + self.3 * b.1,
            self.0 * b.2 + self.2 * b.3,
            self.1 * b.2 + self.3 * b.3,
            p.0,
            p.1,
        )
    }
}
pub type Rgb = [u8; 3];
pub fn aci(index: i32) -> Rgb {
    const BASE: [Rgb; 10] = [
        [219, 227, 230],
        [255, 0, 0],
        [255, 255, 0],
        [0, 255, 0],
        [0, 255, 255],
        [0, 0, 255],
        [255, 0, 255],
        [255, 255, 255],
        [128, 128, 128],
        [192, 192, 192],
    ];
    match index {
        0..=9 => BASE[index as usize],
        10..=249 => {
            let hue = (index - 10) / 10;
            let value = [255, 204, 153, 127, 76][((index - 10) % 10 / 2) as usize] as f32;
            let sat = if index % 2 == 0 { 1. } else { 0.5 };
            let f = (hue % 4) as f32 / 4.;
            let p = value * (1. - sat);
            let q = value * (1. - f * sat);
            let t = value * (1. - (1. - f) * sat);
            match hue / 4 {
                0 => [value, t, p],
                1 => [q, value, p],
                2 => [p, value, t],
                3 => [p, q, value],
                4 => [t, p, value],
                _ => [value, p, q],
            }
            .map(|v| v.round() as u8)
        }
        250..=255 => {
            [[51; 3], [80; 3], [105; 3], [130; 3], [190; 3], [255; 3]][(index - 250) as usize]
        }
        _ => BASE[7],
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Ink {
    Layer,
    Block,
    Fixed(Rgb),
}
#[derive(Clone, Debug)]
pub struct Layer {
    pub name: String,
    pub color: Rgb,
    pub visible: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct Issue {
    pub missing: bool,
    pub kind: String,
    pub handle: String,
    pub layer: String,
    pub message: String,
}
#[derive(Clone, Debug)]
pub enum Shape {
    Path {
        points: Vec<Pt>,
        closed: bool,
        filled: bool,
    },
    Text {
        at: Pt,
        value: String,
        height: f64,
        angle: f64,
        width: f64,
    },
    Hatch(Vec<Vec<Pt>>),
}
impl Shape {
    pub fn bounds(&self) -> Option<Rect> {
        let points: Box<dyn Iterator<Item = Pt> + '_> = match self {
            Shape::Path { points, .. } => Box::new(points.iter().copied()),
            Shape::Hatch(loops) => Box::new(loops.iter().flatten().copied()),
            Shape::Text {
                at, value, height, ..
            } => {
                let r = height.abs() * (1 + value.chars().count().min(2048)) as f64;
                return at.finite().then_some(Rect {
                    min: Pt(at.0 - r, at.1 - r),
                    max: Pt(at.0 + r, at.1 + r),
                });
            }
        };
        points
            .filter(|p| p.finite())
            .map(Rect::point)
            .reduce(Rect::join)
    }
    pub fn mapped(&self, m: Transform) -> Self {
        match self {
            Self::Path {
                points,
                closed,
                filled,
            } => Self::Path {
                points: points.iter().map(|p| m.map(*p)).collect(),
                closed: *closed,
                filled: *filled,
            },
            Self::Hatch(loops) => Self::Hatch(
                loops
                    .iter()
                    .map(|r| r.iter().map(|p| m.map(*p)).collect())
                    .collect(),
            ),
            Self::Text {
                at,
                value,
                height,
                angle,
                width,
            } => {
                let o = m.map(*at);
                let (sin, cos) = angle.sin_cos();
                let x = m.map(Pt(at.0 + cos, at.1 + sin));
                let y = m.map(Pt(at.0 - sin, at.1 + cos));
                let sy = o.distance(y);
                Self::Text {
                    at: o,
                    value: value.clone(),
                    height: height * sy,
                    angle: (x.1 - o.1).atan2(x.0 - o.0),
                    width: width * o.distance(x) / sy.max(1e-9),
                }
            }
        }
    }
}
#[derive(Clone, Debug)]
pub struct Primitive {
    pub shape: Shape,
    pub bounds: Rect,
    pub layer: usize,
    pub parents: Vec<usize>,
    pub clips: Vec<Rect>,
    pub ink: Rgb,
    pub handle: String,
    pub kind: String,
}
struct Node {
    bounds: Rect,
    kind: NodeKind,
}
enum NodeKind {
    Leaf(Vec<usize>),
    Split(Box<Node>, Box<Node>),
}
impl Node {
    fn build(items: &[Primitive], mut ids: Vec<usize>) -> Option<Self> {
        let bounds = ids.iter().map(|&i| items[i].bounds).reduce(Rect::join)?;
        if ids.len() <= 32 {
            return Some(Self {
                bounds,
                kind: NodeKind::Leaf(ids),
            });
        }
        let x = bounds.max.0 - bounds.min.0 > bounds.max.1 - bounds.min.1;
        let mid = ids.len() / 2;
        ids.select_nth_unstable_by(mid, |&a, &b| {
            let a = items[a].bounds.center();
            let b = items[b].bounds.center();
            if x {
                a.0.total_cmp(&b.0)
            } else {
                a.1.total_cmp(&b.1)
            }
        });
        let right = ids.split_off(mid);
        Some(Self {
            bounds,
            kind: NodeKind::Split(
                Box::new(Self::build(items, ids)?),
                Box::new(Self::build(items, right)?),
            ),
        })
    }
    fn find(&self, items: &[Primitive], view: Rect, output: &mut Vec<usize>) {
        if !self.bounds.intersects(view) {
            return;
        }
        match &self.kind {
            NodeKind::Leaf(ids) => output.extend(
                ids.iter()
                    .copied()
                    .filter(|&i| items[i].bounds.intersects(view)),
            ),
            NodeKind::Split(a, b) => {
                a.find(items, view, output);
                b.find(items, view, output)
            }
        }
    }
}
pub struct Space {
    pub name: String,
    pub roots: usize,
    pub handles: usize,
    pub items: Vec<Primitive>,
    pub issues: Vec<Issue>,
    pub missing: usize,
    pub bounds: Option<Rect>,
    index: Option<Node>,
}
impl Space {
    pub fn new(
        name: String,
        roots: usize,
        handles: usize,
        items: Vec<Primitive>,
        issues: Vec<Issue>,
    ) -> Self {
        let index = Node::build(&items, (0..items.len()).collect());
        let bounds = index.as_ref().map(|n| n.bounds);
        let missing = issues.iter().filter(|issue| issue.missing).count();
        Self {
            name,
            roots,
            handles,
            items,
            issues,
            missing,
            bounds,
            index,
        }
    }
    pub fn query(&self, view: Rect) -> Vec<usize> {
        let mut ids = Vec::new();
        if let Some(root) = &self.index {
            root.find(&self.items, view, &mut ids)
        }
        ids.sort_unstable();
        ids
    }
}
pub struct Drawing {
    pub spaces: Vec<Space>,
    pub layers: Vec<Layer>,
    pub units: i32,
    pub sha256: String,
    pub external_refs: Vec<String>,
    pub warnings: Vec<String>,
}
#[derive(Default)]
pub struct LayerView {
    pub isolated: Option<usize>,
    undo: Vec<(Vec<bool>, Option<usize>)>,
}
impl LayerView {
    pub fn visible(&self, p: &Primitive, layers: &[Layer]) -> bool {
        self.isolated.is_none_or(|l| l == p.layer)
            && layers[p.layer].visible
            && p.parents.iter().all(|i| layers[*i].visible)
    }
    pub fn change(
        &mut self,
        layers: &mut [Layer],
        apply: impl FnOnce(&mut [Layer], &mut Option<usize>),
    ) {
        self.undo
            .push((layers.iter().map(|l| l.visible).collect(), self.isolated));
        if self.undo.len() > 64 {
            self.undo.remove(0);
        }
        apply(layers, &mut self.isolated);
    }
    pub fn restore(&mut self, layers: &mut [Layer]) -> bool {
        let Some((state, isolated)) = self.undo.pop() else {
            return false;
        };
        for (layer, on) in layers.iter_mut().zip(state) {
            layer.visible = on
        }
        self.isolated = isolated;
        true
    }
}
pub fn segment_distance(p: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx * dx + dy * dy;
    if l == 0. {
        return p.distance(a);
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l).clamp(0., 1.);
    p.distance(Pt(a.0 + t * dx, a.1 + t * dy))
}
pub fn polygon_area(points: &[Pt]) -> f64 {
    if points.len() < 3 {
        return 0.;
    }
    let o = points[0];
    points
        .windows(2)
        .map(|p| (p[0].0 - o.0) * (p[1].1 - o.1) - (p[1].0 - o.0) * (p[0].1 - o.1))
        .sum::<f64>()
        .abs()
        * 0.5
}
pub fn arc(center: Pt, x: Pt, ratio: f64, start: f64, sweep: f64) -> Vec<Pt> {
    let n = ((sweep.abs() * 20.).ceil() as usize).clamp(8, 256);
    (0..=n)
        .map(|i| {
            let t = start + sweep * i as f64 / n as f64;
            Pt(
                center.0 + x.0 * t.cos() - x.1 * ratio * t.sin(),
                center.1 + x.1 * t.cos() + x.0 * ratio * t.sin(),
            )
        })
        .collect()
}
pub fn polyline(points: &[Pt], bulges: &[f64], closed: bool) -> Vec<Pt> {
    if points.len() < 2 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(points.len());
    for i in 0..points.len() - usize::from(!closed) {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        let k = bulges.get(i).copied().unwrap_or(0.);
        out.push(a);
        let d = a.distance(b);
        if k.abs() < 1e-10 || !k.is_finite() || d < 1e-10 {
            continue;
        }
        let dx = (b.0 - a.0) / d;
        let dy = (b.1 - a.1) / d;
        let offset = d * (1. - k * k) / (4. * k);
        let center = Pt(
            (a.0 + b.0) * 0.5 - dy * offset,
            (a.1 + b.1) * 0.5 + dx * offset,
        );
        let line = arc(
            center,
            Pt(a.0 - center.0, a.1 - center.1),
            1.,
            0.,
            4. * k.atan(),
        );
        out.extend(line.iter().skip(1).take(line.len() - 2).copied());
    }
    if !closed {
        out.push(*points.last().unwrap())
    }
    out
}
pub fn missing_by_type(issues: &[Issue]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for issue in issues.iter().filter(|i| i.missing) {
        *counts.entry(issue.kind.clone()).or_default() += 1;
    }
    counts
}
