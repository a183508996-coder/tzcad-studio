use crate::model::*;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    env, fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
struct AcisOutline {
    lines: Vec<Vec<[f64; 2]>>,
    incomplete: bool,
}

type Outlines = HashMap<i64, AcisOutline>;

struct ReadDrawing {
    bytes: Vec<u8>,
    hash: String,
    exit: Option<i32>,
    outlines: Outlines,
    acis_warning: Option<String>,
}

fn acis_outlines(copy: &Path) -> Result<Outlines> {
    let configured = env::var_os("TZCAD_ACIS_EXE");
    let helper = configured.as_ref().map(PathBuf::from).or_else(|| {
        let exe = env::current_exe().ok()?;
        Some(exe.with_file_name(format!("tzcad-acis{}", env::consts::EXE_SUFFIX)))
    });
    let Some(helper) = helper else {
        return Ok(Outlines::new());
    };
    if !helper.is_file() && configured.is_none() {
        return Ok(Outlines::new());
    }
    ensure!(
        helper.is_absolute() && helper.is_file(),
        "找不到配置的 ACIS 读取工具"
    );
    let output = copy.with_file_name("acis.json");
    let mut command = Command::new(helper);
    command
        .arg(copy)
        .arg(&output)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command.spawn().context("无法启动 ACIS 读取工具")?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "ACIS 读取工具未成功完成");
            break;
        }
        if start.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("ACIS 读取超时");
        }
        thread::sleep(Duration::from_millis(30));
    }
    ensure!(
        fs::metadata(&output)?.len() <= 64 * 1024 * 1024,
        "ACIS 轮廓数据超过读取上限"
    );
    Ok(serde_json::from_reader(fs::File::open(output)?)?)
}

pub fn open(path: &Path, supplied: Option<&Path>) -> Result<Drawing> {
    open_with_cache(path, supplied, true)
}

pub fn open_baseline(path: &Path, supplied: Option<&Path>) -> Result<Drawing> {
    open_with_cache(path, supplied, false)
}

fn open_with_cache(path: &Path, supplied: Option<&Path>, use_cache: bool) -> Result<Drawing> {
    let input = read_json(path, supplied, true)?;
    let mut warning = None;
    let parts = if use_cache {
        match crate::native::cached(&input.hash).and_then(|job| {
            job.map(|(output, mapping)| native_shapes(&output, supplied, &mapping))
                .transpose()
        }) {
            Ok(cached) => cached.unwrap_or_default(),
            Err(error) => {
                warning = Some(format!("天正缓存无法读取：{error}"));
                HashMap::new()
            }
        }
    } else {
        HashMap::new()
    };
    let mut drawing = decode_internal(&input.bytes, input.hash, &parts, &input.outlines, None)?;
    drawing.warnings.extend(warning);
    drawing.warnings.extend(input.acis_warning);
    if let Some(code) = input.exit {
        drawing
            .warnings
            .push(format!("LibreDWG 退出码 {code}，请核对读取范围。"));
    }
    Ok(drawing)
}

fn read_json(path: &Path, supplied: Option<&Path>, read_acis: bool) -> Result<ReadDrawing> {
    let input = fs::canonicalize(path).with_context(|| format!("无法打开 {}", path.display()))?;
    let suffix = path
        .extension()
        .and_then(|o| o.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    ensure!(
        matches!(suffix.as_str(), "dwg" | "dxf"),
        "请选择 DWG 或 DXF"
    );
    let hash = hash_file(&input)?;
    let tool = find_tool(
        if suffix == "dwg" {
            "dwgread"
        } else {
            "dxfread"
        },
        supplied,
    )?;
    let job = tempfile::tempdir().context("无法创建本地读取目录")?;
    // LibreDWG builds can have trouble with non-ASCII input paths on Windows.
    let copy = job.path().join(format!("drawing.{suffix}"));
    let output = job.path().join("drawing.json");
    fs::copy(&input, &copy)?;
    ensure!(hash_file(&copy)? == hash, "复制时原图发生了变化");
    if suffix == "dxf" && fs::metadata(&copy)?.len() < 512 {
        let data = fs::read(&copy)?;
        if !data.starts_with(b"AutoCAD Binary DXF") && !data.starts_with(b"\xef\xbb\xbf") {
            // LibreDWG rejects very short ASCII DXF streams. DXF comment groups are ignored.
            let mut padded = b"999\r\nTzCAD ASCII DXF padding\r\n".repeat(20);
            padded.extend_from_slice(&data);
            fs::write(&copy, padded)?;
        }
    }
    let mut cmd = Command::new(tool);
    if suffix == "dwg" {
        cmd.args(["-O", "JSON"]);
    } else {
        cmd.arg("-j");
    }
    cmd.arg("-o")
        .arg("drawing.json")
        .arg(copy.file_name().unwrap())
        .current_dir(job.path())
        .stdout(Stdio::null())
        .stderr(fs::File::create(job.path().join("decoder.log"))?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn().context("无法启动本地 LibreDWG 工具")?;
    let begin = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if begin.elapsed() > Duration::from_secs(180) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("LibreDWG 读取超时")
        }
        thread::sleep(Duration::from_millis(30));
    };
    let size = fs::metadata(&output).map(|m| m.len()).unwrap_or(0);
    ensure!(
        size > 0 && size <= 600 * 1024 * 1024,
        "LibreDWG 未输出有效 JSON（退出码 {:?}，{} 字节）",
        status.code(),
        size
    );
    let (outlines, acis_warning) = if read_acis && suffix == "dwg" {
        match acis_outlines(&copy) {
            Ok(outlines) => (outlines, None),
            Err(error) => (Outlines::new(), Some(format!("ACIS 边界无法读取：{error}"))),
        }
    } else {
        (Outlines::new(), None)
    };
    Ok(ReadDrawing {
        bytes: fs::read(output)?,
        hash,
        exit: (!status.success()).then(|| status.code().unwrap_or(-1)),
        outlines,
        acis_warning,
    })
}

pub fn hash_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut sha = Sha256::new();
    io::copy(&mut file, &mut sha)?;
    Ok(hex::encode(sha.finalize()))
}

fn find_tool(name: &str, supplied: Option<&Path>) -> Result<PathBuf> {
    let executable = format!("{name}{}", env::consts::EXE_SUFFIX);
    let mut paths = Vec::new();
    if let Some(path) = supplied {
        paths.push(path.to_path_buf());
    }
    if let Some(path) = env::var_os("TZCAD_LIBREDWG") {
        paths.push(path.into());
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.join("libredwg"));
            paths.push(dir.to_path_buf());
        }
    }
    if let Some(path) = env::var_os("PATH") {
        paths.extend(env::split_paths(&path));
    }
    paths
        .into_iter()
        .map(|dir| dir.join(&executable))
        .find(|file| file.is_file())
        .with_context(|| {
            format!("找不到 {executable}。请安装 GNU LibreDWG 或设置 TZCAD_LIBREDWG。")
        })
}

#[derive(Deserialize)]
struct JsonDrawing<'a> {
    #[serde(rename = "OBJECTS", borrow)]
    objects: Vec<&'a RawValue>,
    #[serde(rename = "CLASSES", default)]
    classes: Vec<Value>,
    #[serde(rename = "HEADER", default)]
    header: Value,
}
#[derive(Deserialize)]
struct Meta<'a> {
    #[serde(default, borrow)]
    entity: Option<&'a str>,
    #[serde(default, borrow)]
    object: Option<&'a str>,
    #[serde(default)]
    handle: Vec<i64>,
}
fn number(v: &Value, fallback: f64) -> f64 {
    v.as_f64().filter(|n| n.is_finite()).unwrap_or(fallback)
}
fn n(v: &Value, k: &str, def: f64) -> f64 {
    number(&v[k], def)
}
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn a<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn pt(v: &Value) -> Pt {
    Pt(number(&v[0], 0.), number(&v[1], 0.))
}
fn p(v: &Value, k: &str) -> Pt {
    pt(&v[k])
}
fn reference(v: &Value) -> i64 {
    if let Some(arr) = v.as_array() {
        arr.get(if arr.len() > 3 { 3 } else { 2 })
            .and_then(Value::as_i64)
            .unwrap_or(0)
    } else {
        0
    }
}
fn h(v: &Value, k: &str) -> i64 {
    reference(&v[k])
}
fn flag(v: &Value, k: &str) -> bool {
    v[k].as_bool().unwrap_or_else(|| n(v, k, 0.) != 0.)
}
fn ink(v: &Value) -> Ink {
    let rgb = s(v, "rgb");
    if rgb.starts_with("c2") && rgb.len() == 8 {
        if let Ok(data) = u32::from_str_radix(&rgb[2..], 16) {
            return Ink::Fixed([(data >> 16) as u8, (data >> 8) as u8, data as u8]);
        }
    }
    match n(v, "index", number(v, 256.)) as i32 {
        0 => Ink::Block,
        256 => Ink::Layer,
        x => Ink::Fixed(aci(x)),
    }
}
fn path(points: Vec<Pt>, closed: bool, filled: bool) -> Shape {
    Shape::Path {
        points,
        closed,
        filled,
    }
}
fn read_text(text: &str) -> String {
    let text = text
        .replace("%%d", "°")
        .replace("%%D", "°")
        .replace("%%p", "±")
        .replace("%%P", "±")
        .replace("%%c", "Ø")
        .replace("%%C", "Ø");
    let mut result = String::with_capacity(text.len());
    let mut input = text.chars().peekable();
    while let Some(c) = input.next() {
        if c == '{' || c == '}' {
            continue;
        }
        if c != '\\' {
            result.push(c);
            continue;
        }
        match input.peek().copied() {
            Some('P') => {
                input.next();
                result.push('\n');
            }
            Some('~') => {
                input.next();
                result.push(' ');
            }
            Some('U') => {
                let mut trial = input.clone();
                trial.next();
                let digits: String = if trial.next() == Some('+') {
                    trial.by_ref().take(4).collect()
                } else {
                    String::new()
                };
                if digits.len() == 4 {
                    if let Some(unicode) = u32::from_str_radix(&digits, 16)
                        .ok()
                        .and_then(char::from_u32)
                    {
                        result.push(unicode);
                        input = trial;
                        continue;
                    }
                }
                result.push(c);
            }
            Some('L' | 'l' | 'O' | 'o' | 'K' | 'k') => {
                input.next();
            }
            Some(
                'A' | 'a' | 'C' | 'c' | 'F' | 'f' | 'H' | 'h' | 'Q' | 'q' | 'T' | 't' | 'W' | 'w'
                | 'S',
            ) => {
                let mut trial = input.clone();
                let stacked = trial.next() == Some('S');
                let mut value = String::new();
                let mut matched = false;
                for n in trial.by_ref().take(1024) {
                    if n == ';' {
                        matched = true;
                        break;
                    }
                    if stacked {
                        value.push(if n == '^' || n == '#' { '/' } else { n });
                    }
                }
                if matched {
                    result.push_str(&value);
                    input = trial;
                } else {
                    result.push(c);
                }
            }
            Some('\\' | '{' | '}') => result.push(input.next().unwrap()),
            _ => result.push(c),
        }
    }
    result
}
fn matrix(v: &Value, kind: &str) -> Transform {
    if !matches!(
        kind,
        "LWPOLYLINE"
            | "POLYLINE_2D"
            | "CIRCLE"
            | "ARC"
            | "TEXT"
            | "ATTDEF"
            | "ATTRIB"
            | "INSERT"
            | "MINSERT"
            | "SOLID"
            | "TRACE"
            | "HATCH"
    ) {
        return Transform::ID;
    }
    let normal = &v["extrusion"];
    let (mut x, mut y, mut z) = (
        number(&normal[0], 0.),
        number(&normal[1], 0.),
        number(&normal[2], 1.),
    );
    let len = x.hypot(y).hypot(z);
    if len < 1e-10 || (x.abs() + y.abs() < 1e-10 && z > 0.) {
        return Transform::ID;
    }
    x /= len;
    y /= len;
    z /= len;
    let (mut ax, mut ay, mut az) = if x.abs() < 1. / 64. && y.abs() < 1. / 64. {
        (z, 0., -x)
    } else {
        (-y, x, 0.)
    };
    let len = ax.hypot(ay).hypot(az);
    ax /= len;
    ay /= len;
    az /= len;
    let elev = n(
        v,
        "elevation",
        number(
            &v[if matches!(kind, "ARC" | "CIRCLE") {
                "center"
            } else {
                "ins_pt"
            }][2],
            0.,
        ),
    );
    Transform(ax, ay, y * az - z * ay, z * ax - x * az, x * elev, y * elev)
}
#[derive(Clone)]
enum Content {
    Parts(Vec<(Ink, Shape)>),
    Insert {
        block: i64,
        position: Pt,
        angle: f64,
        scale: Pt,
        rows: usize,
        cols: usize,
        spacing: Pt,
        attributes: Vec<i64>,
        clip: Vec<Pt>,
    },
    None,
}
#[derive(Clone)]
struct Entity {
    kind: String,
    layer: usize,
    ink: Ink,
    ocs: Transform,
    invisible: bool,
    constant: bool,
    content: Content,
    issues: Vec<(bool, String)>,
}
struct Block {
    name: String,
    base: Pt,
    ids: Vec<i64>,
    layout: i64,
}
#[derive(Default)]
struct Recovered {
    parts: Vec<(Ink, Shape)>,
    complete: bool,
}
struct Decoder<'a> {
    recovered: &'a HashMap<i64, Recovered>,
    outlines: &'a Outlines,
    raw: HashMap<i64, &'a RawValue>,
    classes: HashMap<i64, String>,
    layers: Vec<Layer>,
    layer_handles: HashMap<i64, usize>,
    blocks: HashMap<i64, Block>,
    parsed: HashMap<i64, std::sync::Arc<Entity>>,
}
struct Scene {
    items: Vec<Primitive>,
    issues: Vec<Issue>,
    visited: HashSet<i64>,
    stack: HashSet<i64>,
    limit_hit: bool,
    native_root: Option<i64>,
}
impl Scene {
    fn new() -> Self {
        Self {
            items: Vec::new(),
            issues: Vec::new(),
            visited: HashSet::new(),
            stack: HashSet::new(),
            limit_hit: false,
            native_root: None,
        }
    }
}
#[cfg(test)]
pub fn decode(bytes: &[u8], sha256: String) -> Result<Drawing> {
    decode_internal(bytes, sha256, &HashMap::new(), &Outlines::new(), None)
}

fn native_shapes(
    output: &Path,
    supplied: Option<&Path>,
    mapping: &crate::native::Mapping,
) -> Result<HashMap<i64, Recovered>> {
    if mapping.is_empty() {
        return Ok(HashMap::new());
    }
    let ids: HashSet<_> = mapping.values().flatten().copied().collect();
    let input = read_json(output, supplied, false)?;
    let drawing = decode_internal(
        &input.bytes,
        input.hash,
        &HashMap::new(),
        &input.outlines,
        Some(&ids),
    )?;
    let model = drawing.spaces.first().context("天正副本没有模型空间")?;
    let missing: HashSet<_> = model
        .issues
        .iter()
        .filter(|i| i.missing)
        .map(|i| i.handle.as_str())
        .collect();
    let mut shapes = HashMap::<i64, Vec<(Ink, Shape)>>::new();
    for item in &model.items {
        if let Ok(id) = i64::from_str_radix(&item.handle, 16) {
            shapes
                .entry(id)
                .or_default()
                .push((Ink::Block, item.shape.clone()));
        }
    }
    Ok(mapping
        .iter()
        .filter_map(|(&original, ids)| {
            let parts: Vec<_> = ids
                .iter()
                .filter_map(|id| shapes.get(id))
                .flatten()
                .cloned()
                .collect();
            let complete = ids
                .iter()
                .all(|id| shapes.contains_key(id) && !missing.contains(format!("{id:X}").as_str()));
            (!parts.is_empty()).then_some((original, Recovered { parts, complete }))
        })
        .collect())
}

fn decode_internal(
    bytes: &[u8],
    sha256: String,
    recovered: &HashMap<i64, Recovered>,
    outlines: &Outlines,
    only_roots: Option<&HashSet<i64>>,
) -> Result<Drawing> {
    // LibreDWG can emit bare nan/inf in numeric fields and invalid UTF-8 in legacy text.
    let mut data = String::from_utf8_lossy(bytes).into_owned().into_bytes();
    let mut quoted = false;
    let mut escape = false;
    for i in 0..data.len() {
        if quoted {
            if escape {
                escape = false;
            } else if data[i] == b'\\' {
                escape = true;
            } else if data[i] == b'"' {
                quoted = false;
            }
        } else if data[i] == b'"' {
            quoted = true
        } else if i + 3 <= data.len() && matches!(&data[i..i + 3], b"nan" | b"inf") {
            data[i..i + 3].copy_from_slice(b"0  ");
        }
    }
    let json: JsonDrawing = serde_json::from_slice(&data).context("读图器 JSON 无法识别")?;
    let mut d = Decoder {
        recovered,
        outlines,
        raw: HashMap::with_capacity(json.objects.len()),
        classes: json
            .classes
            .iter()
            .map(|o| (n(o, "number", 0.) as i64, s(o, "dxfname").to_owned()))
            .collect(),
        layers: Vec::new(),
        layer_handles: HashMap::new(),
        blocks: HashMap::new(),
        parsed: HashMap::new(),
    };
    let mut external_refs = Vec::new();
    let mut warnings = Vec::new();
    for raw in json.objects {
        let meta: Meta = serde_json::from_str(raw.get()).context("DWG 对象索引读取失败")?;
        let Some(&id) = meta.handle.get(2) else {
            continue;
        };
        if d.raw.insert(id, raw).is_some() {
            warnings.push("存在重复的 DWG 句柄。".into());
        }
        if meta.entity.is_some() {
            continue;
        }
        match meta.object.unwrap_or("") {
            "LAYER" => {
                let o: Value = serde_json::from_str(raw.get())?;
                let color = &o["color"];
                let ci = n(color, "index", number(color, 7.)) as i32;
                let mut rgb = aci(ci.abs());
                let value = s(color, "rgb");
                if value.len() == 8 && value.starts_with("c3") {
                    if let Ok(c) = i32::from_str_radix(&value[2..], 16) {
                        rgb = aci(c);
                    }
                }
                if let Ink::Fixed(true_color) = ink(color) {
                    if value.starts_with("c2") {
                        rgb = true_color;
                    }
                }
                d.layer_handles.insert(id, d.layers.len());
                d.layers.push(Layer {
                    name: s(&o, "name").into(),
                    color: rgb,
                    visible: ci >= 0 && !flag(&o, "off") && (n(&o, "flag0", 0.) as i32 & 1) == 0,
                });
            }
            "BLOCK_HEADER" => {
                let o: Value = serde_json::from_str(raw.get())?;
                if !s(&o, "xref_pname").is_empty() {
                    external_refs.push(s(&o, "xref_pname").to_owned());
                }
                d.blocks.insert(
                    id,
                    Block {
                        name: s(&o, "name").into(),
                        base: p(&o, "base_pt"),
                        ids: a(&o, "entities").iter().map(reference).collect(),
                        layout: h(&o, "layout"),
                    },
                );
            }
            _ => {}
        }
    }
    // Old DWG versions and some DXF decoders describe block contents as a handle chain.
    let legacy_blocks: Vec<_> = d
        .blocks
        .iter()
        .filter(|(_, block)| block.ids.is_empty())
        .map(|(&id, _)| id)
        .collect();
    for id in legacy_blocks {
        let info = d.value(id);
        let mut current = h(&info, "first_entity");
        let last = h(&info, "last_entity");
        let mut seen = HashSet::new();
        let mut ids = Vec::new();
        while current != 0 && seen.insert(current) {
            let entity = d.value(current);
            if s(&entity, "entity").is_empty() {
                break;
            }
            ids.push(current);
            if current == last {
                break;
            }
            current = h(&entity, "next_entity");
        }
        if !ids.is_empty() && ids.last().copied() != Some(last) {
            warnings.push("旧格式块的图元链接不完整。".into());
        }
        d.blocks.get_mut(&id).unwrap().ids = ids;
    }
    if !d.layers.iter().any(|l| l.name == "0") {
        d.layers.insert(
            0,
            Layer {
                name: "0".into(),
                color: aci(7),
                visible: true,
            },
        );
        for idx in d.layer_handles.values_mut() {
            *idx += 1;
        }
    }
    let mut spaces: Vec<_> = d
        .blocks
        .iter()
        .filter(|(_, b)| {
            b.name.eq_ignore_ascii_case("*Model_Space")
                || b.name.to_ascii_lowercase().starts_with("*paper_space")
        })
        .map(|(&i, b)| (i, b.name.clone()))
        .collect();
    spaces.sort_by_key(|(id, name)| (!name.eq_ignore_ascii_case("*Model_Space"), *id));
    ensure!(!spaces.is_empty(), "DWG/DXF 中没有可识别的模型或布局空间");
    let zero = d.layers.iter().position(|l| l.name == "0").unwrap_or(0);
    let mut out = Vec::new();
    for (id, name) in spaces {
        let b = &d.blocks[&id];
        let roots: Vec<_> = b
            .ids
            .iter()
            .copied()
            .filter(|id| only_roots.is_none_or(|ids| ids.contains(id)))
            .collect();
        let layout = if name.eq_ignore_ascii_case("*Model_Space") {
            "模型".to_owned()
        } else {
            let o = d.value(b.layout);
            [s(&o, "layout_name"), s(&o, "name"), &name]
                .into_iter()
                .find(|x| !x.is_empty())
                .unwrap()
                .to_owned()
        };
        let mut scene = Scene::new();
        let handles = roots.iter().filter(|r| d.raw.contains_key(r)).count();
        for &entity in &roots {
            if only_roots.is_some() {
                scene.native_root = Some(entity);
                scene.visited.clear();
            }
            d.flatten(entity, Transform::ID, zero, aci(7), &[], &[], &mut scene, 0);
        }
        if scene.limit_hit {
            scene.issues.push(Issue {
                missing: true,
                kind: "场景上限".into(),
                handle: String::new(),
                layer: String::new(),
                message: "部分块超出展开上限或存在循环引用。".into(),
            });
        }
        out.push(Space::new(
            layout,
            roots.len(),
            handles,
            scene.items,
            scene.issues,
        ));
    }
    Ok(Drawing {
        spaces: out,
        layers: d.layers,
        units: n(&json.header, "INSUNITS", 0.) as i32,
        sha256,
        external_refs,
        warnings,
    })
}
impl Decoder<'_> {
    fn value(&self, id: i64) -> Value {
        self.raw
            .get(&id)
            .and_then(|o| serde_json::from_str(o.get()).ok())
            .unwrap_or(Value::Null)
    }
    fn clip(&self, v: &Value) -> Vec<Pt> {
        fn refs(v: &Value) -> Vec<i64> {
            match &v["items"] {
                Value::Object(x) => x.values().map(reference).collect(),
                Value::Array(x) => x.iter().map(|r| h(r, "itemhandle")).collect(),
                _ => vec![],
            }
        }
        for nested in refs(&self.value(h(v, "xdicobjhandle"))) {
            for id in refs(&self.value(nested)) {
                let o = self.value(id);
                if s(&o, "object") != "SPATIAL_FILTER" || !flag(&o, "display_boundary_on") {
                    continue;
                }
                let mut pts: Vec<_> = a(&o, "clip_verts").iter().map(pt).collect();
                let matrix = a(&o, "inverse_transform");
                if matrix.len() >= 8 {
                    let m: Vec<_> = matrix.iter().map(|v| number(v, 0.)).collect();
                    for p in &mut pts {
                        *p = Pt(
                            m[0] * p.0 + m[1] * p.1 + m[3],
                            m[4] * p.0 + m[5] * p.1 + m[7],
                        );
                    }
                }
                if pts.len() == 2 {
                    let (a, b) = (pts[0], pts[1]);
                    pts = vec![a, Pt(b.0, a.1), b, Pt(a.0, b.1)];
                }
                return pts;
            }
        }
        vec![]
    }
    fn parse(&mut self, id: i64) -> Option<std::sync::Arc<Entity>> {
        if let Some(x) = self.parsed.get(&id) {
            return Some(x.clone());
        }
        let o = self.value(id);
        let kind = s(&o, "entity");
        if kind.is_empty() {
            return None;
        }
        let id_type = n(&o, "type", 0.) as i64;
        let name = self
            .classes
            .get(&id_type)
            .filter(|v| !v.is_empty())
            .map(String::as_str)
            .unwrap_or(kind);
        let mut issues = Vec::new();
        let mut parts = Vec::new();
        let mut content = Content::None;
        let push = |parts: &mut Vec<(Ink, Shape)>, shape| parts.push((Ink::Block, shape));
        match kind {
            "LINE" => push(
                &mut parts,
                path(vec![p(&o, "start"), p(&o, "end")], false, false),
            ),
            "POINT" => push(
                &mut parts,
                path(vec![Pt(n(&o, "x", 0.), n(&o, "y", 0.))], false, false),
            ),
            "CIRCLE" | "ARC" | "ELLIPSE" => {
                let start = n(&o, "start_angle", 0.);
                let end = n(&o, "end_angle", std::f64::consts::TAU);
                let sweep = if end < start {
                    (end - start).rem_euclid(std::f64::consts::TAU)
                } else {
                    end - start
                };
                let x = if kind == "ELLIPSE" {
                    p(&o, "sm_axis")
                } else {
                    Pt(n(&o, "radius", 0.), 0.)
                };
                push(
                    &mut parts,
                    path(
                        arc(p(&o, "center"), x, n(&o, "axis_ratio", 1.), start, sweep),
                        kind == "CIRCLE",
                        false,
                    ),
                );
            }
            "LWPOLYLINE" | "POLYLINE_2D" | "POLYLINE_3D" | "LEADER" => {
                let vertices = a(&o, "vertex");
                let (pts, bulges): (Vec<_>, Vec<_>) = if vertices.is_empty() {
                    (
                        a(&o, "points").iter().map(pt).collect(),
                        a(&o, "bulges").iter().map(|b| number(b, 0.)).collect(),
                    )
                } else {
                    vertices
                        .iter()
                        .map(|r| {
                            let v = self.value(reference(r));
                            (p(&v, "point"), n(&v, "bulge", 0.))
                        })
                        .unzip()
                };
                let closed = n(&o, "flag", 0.) as i64
                    & if kind == "LWPOLYLINE" {
                        512
                    } else if kind == "LEADER" {
                        0
                    } else {
                        1
                    }
                    != 0;
                if kind == "LEADER" {
                    issues.push((false, "引线以折线显示，端部样式需要复核。".into()));
                }
                push(
                    &mut parts,
                    path(polyline(&pts, &bulges, closed), closed, false),
                );
            }
            "TEXT" | "ATTRIB" | "ATTDEF" | "MTEXT" => {
                let multi = kind == "MTEXT";
                let dir = p(&o, "x_axis_dir");
                let v = s(&o, if multi { "text" } else { "text_value" });
                let mut at = p(&o, "ins_pt");
                if !multi
                    && (n(&o, "horiz_alignment", 0.) != 0. || n(&o, "vert_alignment", 0.) != 0.)
                    && o["alignment_pt"].is_array()
                {
                    at = p(&o, "alignment_pt");
                    issues.push((false, "文字对齐及字宽为近似。".into()));
                }
                if multi {
                    issues.push((
                        false,
                        "多行文字以基本换行显示，原生富文本和自动行宽需要复核。".into(),
                    ));
                }
                push(
                    &mut parts,
                    Shape::Text {
                        at,
                        value: read_text(v),
                        height: n(&o, if multi { "text_height" } else { "height" }, 2.5),
                        angle: if multi {
                            dir.1.atan2(dir.0)
                        } else {
                            n(&o, "rotation", 0.)
                        },
                        width: n(&o, "width_factor", 1.),
                    },
                );
            }
            "SOLID" | "TRACE" | "3DFACE" => push(
                &mut parts,
                path(
                    ["corner1", "corner2", "corner4", "corner3"]
                        .map(|k| p(&o, k))
                        .to_vec(),
                    true,
                    kind != "3DFACE",
                ),
            ),
            "SPLINE" => {
                let ctrl: Vec<_> = a(&o, "ctrl_pts")
                    .iter()
                    .map(|v| {
                        if v.is_object() {
                            Pt(n(v, "x", 0.), n(v, "y", 0.))
                        } else {
                            pt(v)
                        }
                    })
                    .collect();
                let weights: Vec<_> = a(&o, "ctrl_pts")
                    .iter()
                    .map(|v| n(v, "w", n(v, "weight", 1.)))
                    .collect();
                let knots: Vec<_> = a(&o, "knots").iter().map(|v| number(v, 0.)).collect();
                let degree = n(&o, "degree", 3.) as usize;
                let mut points = spline(&ctrl, &weights, &knots, degree);
                if points.is_empty() {
                    points = a(&o, "fit_pts").iter().map(pt).collect();
                    issues.push((false, "样条用拟合点折线近似。".into()));
                }
                push(
                    &mut parts,
                    path(points, (n(&o, "splineflags", 0.) as i32 & 1) != 0, false),
                );
            }
            "HATCH" => {
                let loops = hatch(&o);
                if s(&o, "name").eq_ignore_ascii_case("SOLID") || flag(&o, "is_solid_fill") {
                    push(&mut parts, Shape::Hatch(loops));
                } else {
                    for points in loops {
                        push(&mut parts, path(points, true, false));
                    }
                    issues.push((false, "图案填充显示边界，图案线与间距需要核对。".into()));
                }
            }
            "INSERT" | "MINSERT" => {
                let clip = self.clip(&o);
                if !clip.is_empty() {
                    issues.push((false, "裁剪范围暂按包围矩形处理。".into()));
                }
                content = Content::Insert {
                    block: h(&o, "block_header"),
                    position: p(&o, "ins_pt"),
                    angle: n(&o, "rotation", 0.),
                    scale: Pt(number(&o["scale"][0], 1.), number(&o["scale"][1], 1.)),
                    rows: (n(&o, "num_rows", 1.) as usize).clamp(1, 128),
                    cols: (n(&o, "num_cols", 1.) as usize).clamp(1, 128),
                    spacing: Pt(n(&o, "col_spacing", 0.), n(&o, "row_spacing", 0.)),
                    attributes: a(&o, "attribs").iter().map(reference).collect(),
                    clip,
                };
            }
            "TABLE" if self.blocks.contains_key(&h(&o, "block_header")) => {
                content = Content::Insert {
                    block: h(&o, "block_header"),
                    position: p(&o, "ins_pt"),
                    angle: n(&o, "rotation", 0.),
                    scale: Pt(1., 1.),
                    rows: 1,
                    cols: 1,
                    spacing: Pt(0., 0.),
                    attributes: vec![],
                    clip: vec![],
                };
            }
            k if k.starts_with("DIMENSION")
                && self
                    .blocks
                    .get(&h(&o, "block"))
                    .is_some_and(|block| !block.ids.is_empty()) =>
            {
                let block = h(&o, "block");
                content = Content::Insert {
                    block,
                    position: self.blocks.get(&block).map(|x| x.base).unwrap_or_default(),
                    angle: 0.,
                    scale: Pt(1., 1.),
                    rows: 1,
                    cols: 1,
                    spacing: Pt(0., 0.),
                    attributes: vec![],
                    clip: vec![],
                };
            }
            "DIMENSION_ALIGNED" | "DIMENSION_LINEAR" => {
                if let Some(shapes) = dimension_lines(&o, &self.value(h(&o, "dimstyle")), kind) {
                    for shape in shapes {
                        push(&mut parts, shape);
                    }
                    issues.push((
                        false,
                        "按标准标注定义点恢复。字距、箭头及原样式需要核对。".into(),
                    ));
                } else {
                    issues.push((true, "标注缺少有效显示块或可验证的定义点。".into()));
                }
            }
            "REGION" | "BODY" if self.outlines.contains_key(&id) => {
                let outline = &self.outlines[&id];
                for line in &outline.lines {
                    let points = line.iter().map(|&[x, y]| Pt(x, y)).collect();
                    push(&mut parts, path(points, false, false));
                }
                issues.push((
                    outline.incomplete,
                    if outline.incomplete {
                        "ACIS 仅恢复部分边界；复杂曲线需要核对。"
                    } else {
                        "从 DWG 的标准 ACIS 数据恢复二维边界。填充和三维外观需要核对。"
                    }
                    .into(),
                ));
            }
            "BLOCK" | "ENDBLK" | "SEQEND" | "VERTEX_2D" | "VERTEX_3D" | "VIEWPORT" => {
                if kind == "VIEWPORT" {
                    issues.push((false, "布局视口的模型投影尚未实现。".into()));
                }
            }
            _ => {
                let preview = s(&o, "preview");
                if preview.len() > 16 && preview.len() <= 32 * 1024 * 1024 {
                    if let Ok(bytes) = hex::decode(preview) {
                        let (decoded, partial) = decode_proxy(&bytes);
                        parts = decoded;
                        if partial {
                            issues.push((true, "代理图形包含未支持或不完整的指令。".into()));
                        }
                    }
                }
                if parts.is_empty() {
                    issues.push((
                        true,
                        if name.starts_with("TCH_") {
                            "天正专有对象无可绘制的 DWG 代理几何。".into()
                        } else {
                            "暂无可绘制的原生或代理几何。".into()
                        },
                    ));
                }
            }
        }
        if !parts.is_empty() {
            parts.retain(|(_, shape)| shape.bounds().is_some());
            if parts.is_empty() {
                issues.push((true, "几何为空或坐标无效。".into()));
            }
            content = Content::Parts(parts);
        }
        let use_native = name.starts_with("TCH_")
            && issues.iter().any(|(missing, _)| *missing)
            && self
                .recovered
                .get(&id)
                .is_some_and(|r| r.complete || matches!(content, Content::None));
        if use_native {
            let native = &self.recovered[&id];
            if native.complete {
                issues.retain(|(missing, _)| !*missing);
            }
            issues.push((
                false,
                if native.complete {
                    "由本机天正分解恢复，沿用原图层。"
                } else {
                    "天正只恢复了部分几何。"
                }
                .into(),
            ));
            content = Content::Parts(native.parts.clone());
        }
        let entity = std::sync::Arc::new(Entity {
            kind: name.into(),
            layer: *self
                .layer_handles
                .get(&h(&o, "layer"))
                .unwrap_or(&self.layers.iter().position(|l| l.name == "0").unwrap_or(0)),
            ink: ink(&o["color"]),
            ocs: if use_native {
                Transform::ID
            } else {
                matrix(&o, kind)
            },
            invisible: flag(&o, "invisible")
                || (kind == "ATTRIB" && (n(&o, "flags", 0.) as i32 & 1) != 0),
            constant: (n(&o, "flags", 0.) as i32 & 2) != 0,
            content,
            issues,
        });
        self.parsed.insert(id, entity.clone());
        Some(entity)
    }
    #[allow(clippy::too_many_arguments)]
    fn flatten(
        &mut self,
        id: i64,
        transform: Transform,
        parent: usize,
        parent_color: Rgb,
        parents: &[usize],
        clips: &[Rect],
        scene: &mut Scene,
        depth: usize,
    ) {
        if scene.items.len() >= 2_000_000 || depth > 48 {
            scene.limit_hit = true;
            return;
        }
        let Some(e) = self.parse(id) else { return };
        if e.invisible || (depth > 0 && e.kind == "ATTDEF" && !e.constant) {
            return;
        }
        let layer = if self.layers[e.layer].name == "0" {
            parent
        } else {
            e.layer
        };
        let resolve = |ink| match ink {
            Ink::Layer => self.layers[layer].color,
            Ink::Block => parent_color,
            Ink::Fixed(c) => c,
        };
        let color = resolve(e.ink);
        let combined = transform.then(e.ocs);
        let handle = format!("{:X}", scene.native_root.unwrap_or(id));
        if scene.visited.insert(id) {
            for (missing, message) in &e.issues {
                scene.issues.push(Issue {
                    missing: *missing,
                    kind: e.kind.clone(),
                    handle: handle.clone(),
                    layer: self.layers[layer].name.clone(),
                    message: message.clone(),
                });
            }
        }
        match &e.content {
            Content::Parts(parts) => {
                for (part_ink, shape) in parts {
                    if scene.items.len() >= 2_000_000 {
                        scene.limit_hit = true;
                        break;
                    }
                    let shape = shape.mapped(combined);
                    if let Some(bounds) = shape.bounds() {
                        if clips.iter().all(|c| c.intersects(bounds)) {
                            scene.items.push(Primitive {
                                shape,
                                bounds,
                                layer,
                                parents: parents.to_vec(),
                                clips: clips.to_vec(),
                                ink: match part_ink {
                                    Ink::Fixed(c) => *c,
                                    Ink::Layer => self.layers[layer].color,
                                    Ink::Block => color,
                                },
                                handle: handle.clone(),
                                kind: e.kind.clone(),
                            });
                        }
                    }
                }
            }
            Content::Insert {
                block,
                position,
                angle,
                scale,
                rows,
                cols,
                spacing,
                attributes,
                clip,
            } => {
                let Some(b) = self.blocks.get(block) else {
                    scene.issues.push(Issue {
                        missing: true,
                        kind: e.kind.clone(),
                        handle,
                        layer: self.layers[layer].name.clone(),
                        message: "找不到块定义。".into(),
                    });
                    return;
                };
                if !scene.stack.insert(*block) {
                    scene.limit_hit = true;
                    return;
                }
                let ids = b.ids.clone();
                let base = b.base;
                let (sn, cs) = angle.sin_cos();
                let mut chain = parents.to_vec();
                chain.push(layer);
                for row in 0..*rows {
                    for col in 0..*cols {
                        let ox = spacing.0 * col as f64 - base.0 * scale.0;
                        let oy = spacing.1 * row as f64 - base.1 * scale.1;
                        let m = combined.then(Transform(
                            cs * scale.0,
                            sn * scale.0,
                            -sn * scale.1,
                            cs * scale.1,
                            position.0 + cs * ox - sn * oy,
                            position.1 + sn * ox + cs * oy,
                        ));
                        let mut chain_clips = clips.to_vec();
                        if let Some(r) = clip
                            .iter()
                            .map(|p| Rect::point(m.map(*p)))
                            .reduce(Rect::join)
                        {
                            chain_clips.push(r);
                        }
                        for child in &ids {
                            self.flatten(
                                *child,
                                m,
                                layer,
                                color,
                                &chain,
                                &chain_clips,
                                scene,
                                depth + 1,
                            );
                        }
                    }
                }
                scene.stack.remove(block);
                for child in attributes {
                    self.flatten(
                        *child,
                        transform,
                        layer,
                        color,
                        &chain,
                        clips,
                        scene,
                        depth + 1,
                    );
                }
            }
            Content::None => {}
        }
    }
}

fn dimension_lines(o: &Value, style: &Value, kind: &str) -> Option<Vec<Shape>> {
    if !matches!(kind, "DIMENSION_LINEAR" | "DIMENSION_ALIGNED")
        || n(o, "oblique_angle", 0.).abs() > 1e-10
        || !["xline1_pt", "xline2_pt", "def_pt", "text_midpt"]
            .iter()
            .all(|key| {
                o[*key].as_array().is_some_and(|v| {
                    v.len() >= 2
                        && v[..2]
                            .iter()
                            .all(|c| c.as_f64().is_some_and(f64::is_finite))
                })
            })
    {
        return None;
    }
    let extrusion = &o["extrusion"];
    if extrusion.is_array() && (pt(extrusion) != Pt(0., 0.) || number(&extrusion[2], 1.) != 1.) {
        return None;
    }
    if n(style, "DIMLUNIT", -1.) != 2. {
        return None;
    }
    let first = p(o, "xline1_pt");
    let second = p(o, "xline2_pt");
    let base = p(o, "def_pt");
    let delta = Pt(second.0 - first.0, second.1 - first.1);
    let length = first.distance(second);
    if length <= 1e-8 {
        return None;
    }
    let mut along = if kind == "DIMENSION_ALIGNED" {
        Pt(delta.0 / length, delta.1 / length)
    } else {
        let (sin, cos) = o["dim_rotation"].as_f64()?.sin_cos();
        Pt(cos, sin)
    };
    let dot = |a: Pt, b: Pt| a.0 * b.0 + a.1 * b.1;
    if dot(delta, along) < 0. {
        along = Pt(-along.0, -along.1);
    }
    let across = Pt(-along.1, along.0);
    let move_by = |p: Pt, v: Pt, d: f64| Pt(p.0 + v.0 * d, p.1 + v.1 * d);
    let offset = |start: Pt| dot(Pt(base.0 - start.0, base.1 - start.1), across);
    let extent = dot(delta, along);
    let measured = o["act_measurement"].as_f64()?;
    if extent <= 1e-8 || !measured.is_finite() || (measured - extent).abs() > extent.max(1.) * 1e-5
    {
        return None;
    }
    let scale = n(style, "DIMSCALE", 1.);
    let height = n(style, "DIMTXT", 0.) * scale;
    if !height.is_finite() || height <= 0. {
        return None;
    }
    let a = move_by(first, across, offset(first));
    let b = move_by(second, across, offset(second));
    let mut shapes = vec![path(vec![a, b], false, false)];
    for (start, end, suppress) in [(first, a, "DIMSE1"), (second, b, "DIMSE2")] {
        let d = offset(start);
        if d.abs() > 1e-8 && !flag(style, suppress) {
            let gap = (n(style, "DIMEXO", 0.) * scale).clamp(0., d.abs());
            let overhang = (n(style, "DIMEXE", 0.) * scale).max(0.);
            shapes.push(path(
                vec![
                    move_by(start, across, gap * d.signum()),
                    move_by(end, across, overhang * d.signum()),
                ],
                false,
                false,
            ));
        }
    }
    let override_text = s(o, "user_text");
    if override_text != " " {
        let mut value = measured * n(style, "DIMLFAC", 1.).abs();
        let increment = n(style, "DIMRND", 0.);
        if increment > 0. {
            value = (value / increment).round() * increment;
        }
        let digits = n(style, "DIMDEC", 0.).clamp(0., 8.) as usize;
        let mut number = format!("{value:.digits$}");
        let suppression = n(style, "DIMZIN", 0.) as u32;
        if suppression & 8 != 0 && number.contains('.') {
            number = number.trim_end_matches('0').trim_end_matches('.').into();
        }
        if suppression & 4 != 0 && number.starts_with("0.") {
            number.remove(0);
        }
        if let Some(separator) =
            char::from_u32(n(style, "DIMDSEP", 46.) as u32).filter(|c| *c == ',' || *c == '.')
        {
            number = number.replace('.', &separator.to_string());
        }
        let post = s(style, "DIMPOST");
        let label = if override_text.is_empty() {
            if post.contains("<>") {
                post.replace("<>", &number)
            } else {
                format!("{number}{post}")
            }
        } else {
            override_text.replace("<>", &number)
        };
        let center = p(o, "text_midpt");
        let mut angle = along.1.atan2(along.0) + n(o, "text_rotation", 0.);
        if angle.cos() < 0. {
            angle += std::f64::consts::PI;
        }
        shapes.push(Shape::Text {
            at: move_by(
                center,
                Pt(angle.cos(), angle.sin()),
                -0.28 * height * label.chars().count() as f64,
            ),
            value: read_text(&label),
            height,
            angle,
            width: 1.,
        });
    }
    Some(shapes)
}

fn spline(ctrl: &[Pt], weights: &[f64], knots: &[f64], d: usize) -> Vec<Pt> {
    if d == 0 || d > 20 || ctrl.len() <= d || knots.len() != ctrl.len() + d + 1 {
        return vec![];
    }
    let count = ctrl.len();
    let steps = (count * 10).clamp(24, 2400);
    let mut out = Vec::with_capacity(steps + 1);
    let mut work = vec![(0., 0., 0.); d + 1];
    for i in 0..=steps {
        let t = knots[d] + (knots[count] - knots[d]) * i as f64 / steps as f64;
        let k = knots
            .partition_point(|v| *v <= t)
            .saturating_sub(1)
            .clamp(d, count - 1);
        for (j, item) in work.iter_mut().enumerate() {
            let at = k - d + j;
            let p = ctrl[at];
            let w = weights.get(at).copied().unwrap_or(1.);
            *item = (p.0 * w, p.1 * w, w);
        }
        for r in 1..=d {
            for j in (r..=d).rev() {
                let at = k - d + j;
                let len = knots[at + d - r + 1] - knots[at];
                let w = if len.abs() < 1e-12 {
                    0.
                } else {
                    (t - knots[at]) / len
                };
                let a = work[j - 1];
                let b = work[j];
                work[j] = (
                    a.0 * (1. - w) + b.0 * w,
                    a.1 * (1. - w) + b.1 * w,
                    a.2 * (1. - w) + b.2 * w,
                );
            }
        }
        let (x, y, w) = work[d];
        if w.abs() > 1e-12 {
            out.push(Pt(x / w, y / w));
        }
    }
    out
}
fn hatch(v: &Value) -> Vec<Vec<Pt>> {
    a(v, "paths")
        .iter()
        .filter_map(|loop_| {
            let poly = a(loop_, "polyline_paths");
            let mut result = Vec::new();
            if !poly.is_empty() {
                let pts: Vec<_> = poly.iter().map(|x| p(x, "point")).collect();
                let bulges: Vec<_> = poly.iter().map(|x| n(x, "bulge", 0.)).collect();
                result.extend(polyline(&pts, &bulges, true));
            }
            for seg in a(loop_, "segs") {
                match n(seg, "curve_type", 0.) as i32 {
                    1 => result.extend([p(seg, "first_endpoint"), p(seg, "second_endpoint")]),
                    2 | 3 => {
                        let start = n(seg, "start_angle", 0.);
                        let end = n(seg, "end_angle", 0.);
                        let sweep = if flag(seg, "is_ccw") {
                            (end - start).rem_euclid(std::f64::consts::TAU)
                        } else {
                            -(start - end).rem_euclid(std::f64::consts::TAU)
                        };
                        let x = if n(seg, "curve_type", 0.) == 2. {
                            Pt(n(seg, "radius", 0.), 0.)
                        } else {
                            p(seg, "endpoint")
                        };
                        result.extend(arc(
                            p(seg, "center"),
                            x,
                            n(seg, "minor_major_ratio", 1.),
                            start,
                            sweep,
                        ));
                    }
                    4 => {
                        let control = a(seg, "control_points");
                        result.extend(spline(
                            &control.iter().map(|c| p(c, "point")).collect::<Vec<_>>(),
                            &control
                                .iter()
                                .map(|c| n(c, "weight", 1.))
                                .collect::<Vec<_>>(),
                            &a(seg, "knots")
                                .iter()
                                .map(|v| number(v, 0.))
                                .collect::<Vec<_>>(),
                            n(seg, "degree", 3.) as usize,
                        ));
                    }
                    _ => {}
                }
            }
            (result.len() >= 3).then_some(result)
        })
        .collect()
}
struct Bytes<'a>(&'a [u8]);
impl Bytes<'_> {
    fn read<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, tail) = self.0.split_at_checked(N)?;
        self.0 = tail;
        head.try_into().ok()
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.read()?))
    }
    fn f64(&mut self) -> Option<f64> {
        let value = f64::from_le_bytes(self.read()?);
        value.is_finite().then_some(value)
    }
    fn pt(&mut self) -> Option<Pt> {
        let x = self.f64()?;
        let y = self.f64()?;
        self.f64()?;
        Some(Pt(x, y))
    }
    fn cstr(&mut self, wide: bool) -> Option<String> {
        if wide {
            let mut units = Vec::new();
            loop {
                let unit = u16::from_le_bytes(self.read()?);
                if unit == 0 {
                    break;
                }
                units.push(unit);
            }
            Some(String::from_utf16_lossy(&units))
        } else {
            let n = self.0.iter().position(|b| *b == 0)?;
            let (head, tail) = self.0.split_at(n);
            self.0 = &tail[1..];
            Some(encoding_rs::GBK.decode(head).0.into_owned())
        }
    }
}
fn decode_proxy(bytes: &[u8]) -> (Vec<(Ink, Shape)>, bool) {
    let mut out = Vec::new();
    let mut incomplete = false;
    let mut offset = 8usize;
    let mut ink = Ink::Block;
    let mut matrices = vec![Transform::ID];
    while offset + 8 <= bytes.len() && out.len() < 100_000 {
        let mut head = Bytes(&bytes[offset..]);
        let size = head.u32().unwrap() as usize;
        let kind = head.u32().unwrap();
        if size < 8 || size > bytes.len() - offset {
            incomplete = true;
            break;
        }
        let mut data = Bytes(&bytes[offset + 8..offset + size]);
        let m = *matrices.last().unwrap();
        let shape = (|| -> Option<Shape> {
            match kind {
                2 | 4 => {
                    let center = data.pt()?;
                    let r = data.f64()?;
                    let (start, sweep) = if kind == 4 {
                        data.pt()?;
                        let dir = data.pt()?;
                        (dir.1.atan2(dir.0), data.f64()?)
                    } else {
                        (0., std::f64::consts::TAU)
                    };
                    Some(path(
                        arc(center, Pt(r, 0.), 1., start, sweep),
                        kind == 2,
                        false,
                    ))
                }
                6 | 7 | 32 => {
                    let n = data.u32()? as usize;
                    if n > 100_000 || n > data.0.len() / 24 {
                        return None;
                    }
                    let mut points = Vec::with_capacity(n);
                    for _ in 0..n {
                        points.push(data.pt()?);
                    }
                    Some(path(points, kind == 7, false))
                }
                10 | 11 | 36 | 38 => {
                    let at = data.pt()?;
                    data.pt()?;
                    let dir = data.pt()?;
                    let (height, width, text) = if kind == 11 || kind == 38 {
                        let text = data.cstr(kind == 38)?;
                        data.u32()?;
                        data.u32()?;
                        let h = data.f64()?;
                        let w = data.f64()?;
                        data.f64()?;
                        (h, w, text)
                    } else {
                        let h = data.f64()?;
                        let w = data.f64()?;
                        data.f64()?;
                        let t = data.cstr(kind == 36)?;
                        (h, w, t)
                    };
                    Some(Shape::Text {
                        at,
                        height,
                        width,
                        angle: dir.1.atan2(dir.0),
                        value: read_text(&text),
                    })
                }
                _ => None,
            }
        })();
        if let Some(shape) = shape {
            out.push((ink, shape.mapped(m)))
        } else {
            match kind {
                14 => match data.u32() {
                    Some(0) => ink = Ink::Block,
                    Some(256) => ink = Ink::Layer,
                    Some(i) => ink = Ink::Fixed(aci(i as i32)),
                    None => incomplete = true,
                },
                29 | 30 => {
                    let values: Vec<_> = (0..16).map_while(|_| data.f64()).collect();
                    if values.len() == 16 && matrices.len() < 64 {
                        matrices.push(m.then(Transform(
                            values[0], values[4], values[1], values[5], values[3], values[7],
                        )));
                    } else {
                        incomplete = true;
                    }
                }
                31 => {
                    if matrices.len() > 1 {
                        matrices.pop();
                    } else {
                        incomplete = true;
                    }
                }
                _ => incomplete = true,
            }
        }
        offset += size;
    }
    (out, incomplete || offset < bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_insert_parts_and_missing_children_follow_each_generated_root() {
        let input = br#"{"OBJECTS":[
          {"object":"BLOCK_HEADER","name":"*Model_Space","handle":[0,1,31],"entities":[[4,1,40,40],[4,1,41,41]]},
          {"object":"BLOCK_HEADER","name":"Nested","handle":[0,1,32],"entities":[[4,1,42,42],[4,1,43,43]]},
          {"entity":"INSERT","handle":[0,1,40],"block_header":[4,1,32,32],"ins_pt":[10,20]},
          {"entity":"INSERT","handle":[0,1,41],"block_header":[4,1,32,32],"ins_pt":[20,30]},
          {"entity":"LINE","handle":[0,1,42],"start":[1,2],"end":[3,4]},
          {"entity":"TCH_UNKNOWN","handle":[0,1,43]}
        ]}"#;
        let filter = HashSet::from([40, 41]);
        let drawing = decode_internal(
            input,
            "fixture".into(),
            &HashMap::new(),
            &Outlines::new(),
            Some(&filter),
        )
        .unwrap();
        let model = &drawing.spaces[0];
        assert_eq!(
            model
                .items
                .iter()
                .map(|item| item.handle.as_str())
                .collect::<Vec<_>>(),
            ["28", "29"]
        );
        assert_eq!(model.items[0].bounds.min, Pt(11., 22.));
        assert_eq!(model.items[1].bounds.min, Pt(21., 32.));
        assert_eq!(
            model
                .issues
                .iter()
                .filter(|i| i.missing)
                .map(|i| i.handle.as_str())
                .collect::<Vec<_>>(),
            ["28", "29"]
        );
    }

    #[test]
    fn native_parts_use_the_original_handle_and_layer() {
        let input = br#"{"OBJECTS":[
          {"object":"LAYER","name":"WALLS","handle":[0,1,20],"color":{"index":2}},
          {"object":"BLOCK_HEADER","name":"*Model_Space","handle":[0,1,31],"entities":[[4,1,40,40]]},
          {"object":"BLOCK_HEADER","name":"Nested","handle":[0,1,32],"entities":[[4,1,41,41]]},
          {"entity":"INSERT","handle":[0,1,40],"block_header":[4,1,32,32],"ins_pt":[10,20]},
          {"entity":"TCH_WALL","handle":[0,1,41],"layer":[4,1,20,20]}
        ]}"#;
        let without = decode(input, "fixture".into()).unwrap();
        assert_eq!(without.spaces[0].missing, 1);
        let recovered = HashMap::from([(
            41,
            Recovered {
                parts: vec![(Ink::Block, path(vec![Pt(1., 2.), Pt(3., 4.)], false, false))],
                complete: true,
            },
        )]);
        let drawing =
            decode_internal(input, "fixture".into(), &recovered, &Outlines::new(), None).unwrap();
        let space = &drawing.spaces[0];
        assert_eq!(space.missing, 0);
        let line = &space.items[0];
        assert_eq!(line.handle, "29");
        assert_eq!(drawing.layers[line.layer].name, "WALLS");
        assert_eq!(line.bounds.min, Pt(11., 22.));
        let mut layers = drawing.layers;
        let mut state = LayerView::default();
        assert!(state.visible(line, &layers));
        state.change(&mut layers, |layers, _| layers[line.layer].visible = false);
        assert!(!state.visible(line, &layers));
        assert!(state.restore(&mut layers));
        assert!(state.visible(line, &layers));
    }

    #[test]
    fn standard_dimension_checks_measurement_and_uses_stored_style() {
        let mut obj = serde_json::json!({
            "xline1_pt":[0,0,0], "xline2_pt":[20,0,0], "def_pt":[20,6,0],
            "text_midpt":[10,7], "dim_rotation":0, "act_measurement":20,
            "extrusion":[0,0,1]
        });
        let style = serde_json::json!({
            "DIMLUNIT":2, "DIMSCALE":1, "DIMTXT":2, "DIMEXE":1, "DIMEXO":1,
            "DIMLFAC":0.5, "DIMDEC":2, "DIMPOST":"<> mm", "DIMZIN":8
        });
        let shapes = dimension_lines(&obj, &style, "DIMENSION_LINEAR").unwrap();
        assert_eq!(shapes.len(), 4);
        if let Shape::Path { points, .. } = &shapes[0] {
            assert_eq!(points, &[Pt(0., 6.), Pt(20., 6.)]);
        } else {
            panic!("missing dimension line");
        }
        assert!(matches!(&shapes[3], Shape::Text {value, ..} if value == "10 mm"));
        obj["act_measurement"] = serde_json::json!(19);
        assert!(dimension_lines(&obj, &style, "DIMENSION_LINEAR").is_none());
    }

    #[test]
    fn legacy_block_walk_preserves_entity_order() {
        let drawing = decode(
            br#"{"OBJECTS":[
              {"object":"BLOCK_HEADER","name":"*Model_Space","handle":[0,1,31],
               "first_entity":[4,1,32,32],"last_entity":[4,1,34,34]},
              {"entity":"LINE","handle":[0,1,32],"next_entity":[4,1,34,34],
               "start":[0,0],"end":[1,2],"color":1},
              {"entity":"LINE","handle":[0,1,34],"start":[3,4],"end":[5,6]}
            ]}"#,
            "fixture".into(),
        )
        .unwrap();
        let space = &drawing.spaces[0];
        assert_eq!((space.roots, space.handles, space.items.len()), (2, 2, 2));
        assert_eq!(space.items[0].handle, "20");
        assert_eq!(space.items[0].ink, [255, 0, 0]);
        assert_eq!(space.items[1].handle, "22");
    }
    #[test]
    fn empty_proxy_is_not_invented() {
        assert!(decode_proxy(&[0; 8]).0.is_empty());
        assert!(decode_proxy(&[0; 17]).1);
    }
    #[test]
    fn public_proxy_polyline_reads_vertices() {
        let mut data = vec![0; 8];
        data.extend(60u32.to_le_bytes());
        data.extend(6u32.to_le_bytes());
        data.extend(2u32.to_le_bytes());
        for d in [0_f64, 3., 0., 4., 6., 0.] {
            data.extend(d.to_le_bytes());
        }
        let (items, partial) = decode_proxy(&data);
        assert!(!partial);
        let Shape::Path { points, .. } = &items[0].1 else {
            panic!("expected line")
        };
        assert_eq!(points, &[Pt(0., 3.), Pt(4., 6.)]);
    }
    #[test]
    fn text_markup() {
        assert_eq!(read_text(r"{\fArial;管道}\P\U+4E2D %%d"), "管道\n中 °");
    }
}
