mod app;
mod dwg;
mod model;
mod native;
mod view;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
fn inspect(path: &Path, tool: Option<&Path>, use_cache: bool) -> Result<()> {
    let start = std::time::Instant::now();
    let drawing = if use_cache {
        dwg::open(path, tool)?
    } else {
        dwg::open_baseline(path, tool)?
    };
    let spaces:Vec<_>=drawing.spaces.iter().map(|s| serde_json::json!({
        "name":s.name,"roots":s.roots,"retained_handles":s.handles,"drawables":s.items.len(),
        "missing":model::missing_by_type(&s.issues).values().sum::<usize>(),
        "missing_by_type":model::missing_by_type(&s.issues),
        "precision_notes":s.issues.iter().filter(|i|!i.missing).count(),
        "acis_outlines":s.issues.iter().filter(|i|i.message.starts_with("从 DWG 的标准 ACIS")).count(),
        "dimension_shapes":s.issues.iter().filter(|i|i.message.starts_with("按标准标注")).count(),
        "native_recovered":s.issues.iter().filter(|i|i.message.starts_with("由本机天正")).count(),
    })).collect();
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "spaces":spaces,"layers":drawing.layers.len(),"units":drawing.units,"attached_references":drawing.external_refs.len(),
            "original_unchanged":dwg::hash_file(path)?==drawing.sha256,"warnings":drawing.warnings,
            "elapsed_ms":start.elapsed().as_millis()
        }))?
    );
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--native-status") {
        let (exe, profile) = native::setup::resolve()?;
        println!("{}", serde_json::json!({"acad":exe,"profile":profile}));
        return Ok(());
    }
    if args
        .first()
        .is_some_and(|a| a == "--inspect" || a == "--native-inspect" || a == "--inspect-no-cache")
    {
        let path = PathBuf::from(args.get(1).context("用法: --inspect 图纸 [LibreDWG目录]")?);
        let tool = args.get(2).map(PathBuf::from);
        if args[0] == "--native-inspect" {
            let drawing = dwg::open_baseline(&path, tool.as_deref())?;
            native::recover(&path, &drawing)?;
        }
        return inspect(&path, tool.as_deref(), args[0] != "--inspect-no-cache");
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))?;
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_icon(icon)
            .with_inner_size([1420., 860.])
            .with_min_inner_size([840., 540.]),
        ..Default::default()
    };
    let files = args
        .into_iter()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect();
    eframe::run_native(
        "TzCAD Studio · Rust",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc, files)))),
    )
    .map_err(|error| anyhow::anyhow!(error.to_string()))
}
