use crate::{dwg, model::Drawing};
use anyhow::{Context, Result, bail, ensure};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::{env, fs};

pub type Mapping = HashMap<i64, Vec<i64>>;

fn cache() -> Option<PathBuf> {
    env::var_os("LOCALAPPDATA").map(|root| PathBuf::from(root).join("TzCAD"))
}

fn load_job(dir: &Path, sha: &str) -> Result<Option<(PathBuf, Mapping)>> {
    let output = dir.join("native.dwg");
    if !dir.join("complete.txt").is_file() || !output.is_file() {
        return Ok(None);
    }
    ensure!(
        dwg::hash_file(&dir.join("drawing.dwg"))? == sha,
        "原生缓存对应的图纸校验失败"
    );
    let mapping = parse_mapping(&fs::read_to_string(dir.join("geometry.txt"))?);
    Ok(Some((output, mapping)))
}

fn parse_mapping(text: &str) -> Mapping {
    let handle = |s: &str| i64::from_str_radix(s, 16).ok().filter(|n| *n > 0);
    let mut mapping = Mapping::new();
    for row in text.lines() {
        let mut columns = row.split_ascii_whitespace();
        let Some(key) = columns.next().and_then(handle) else {
            continue;
        };
        let Some(values) = columns.map(handle).collect::<Option<Vec<_>>>() else {
            continue;
        };
        if !values.is_empty() && !values.contains(&key) {
            mapping.entry(key).or_insert(values);
        }
    }
    mapping
}

pub fn cached(sha: &str) -> Result<Option<(PathBuf, Mapping)>> {
    let Some(root) = cache() else { return Ok(None) };
    let folder = root.join("RustNative-v1").join(sha);
    if folder.is_dir() {
        let mut jobs = fs::read_dir(&folder)?
            .filter_map(Result::ok)
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect::<Vec<_>>();
        jobs.sort_unstable_by(|a, b| b.cmp(a));
        for (_, dir) in jobs {
            if let Some(job) = load_job(&dir, sha)? {
                return Ok(Some(job));
            }
        }
    }
    // Reuse completed local jobs created by the previous desktop version.
    let legacy = root.join("Native-v1");
    for name in ["pending.txt", "last-complete.txt"] {
        let Ok(path) = fs::read_to_string(legacy.join(sha).join(name)) else {
            continue;
        };
        let (Ok(path), Ok(root)) = (fs::canonicalize(path.trim()), fs::canonicalize(&legacy))
        else {
            continue;
        };
        if path.parent() == Some(root.as_path()) {
            if let Some(job) = load_job(&path, sha)? {
                return Ok(Some(job));
            }
        }
    }
    Ok(None)
}

#[cfg(windows)]
fn auto_cad() -> Result<(PathBuf, String)> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    let profile = env::var("TZCAD_TIANZHENG_PROFILE").unwrap_or_else(|_| "TArch30V2".into());
    let reg = |args: &[&str]| -> Result<String> {
        let output = Command::new("reg.exe")
            .args(args)
            .creation_flags(0x08000000)
            .output()?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let current = r"HKCU\SOFTWARE\Autodesk\AutoCAD\R24.2";
    let installed = r"HKLM\SOFTWARE\Autodesk\AutoCAD\R24.2";
    let suffix = format!(r"\Profiles\{profile}").to_ascii_lowercase();
    let list = reg(&["query", current, "/s", "/k", "/f", &profile])?;
    let product = list
        .lines()
        .find_map(|line| {
            let lower = line.trim().to_ascii_lowercase();
            if !lower.ends_with(&suffix) {
                return None;
            }
            line.trim().split('\\').nth(5).map(str::to_owned)
        })
        .context("找不到天正 T30 的 AutoCAD 2023 配置，请从天正启动一次 AutoCAD")?;
    let path = if let Some(exe) = env::var_os("TZCAD_ACAD_EXE") {
        PathBuf::from(exe)
    } else {
        let key = format!(r"{installed}\{product}");
        let output = reg(&["query", &key, "/v", "AcadLocation"])?;
        let location = output
            .lines()
            .find_map(|l| l.split_once("REG_SZ").map(|(_, v)| v.trim()))
            .context("找不到 AutoCAD 2023，亦可设置 TZCAD_ACAD_EXE")?;
        Path::new(location).join("acad.exe")
    };
    ensure!(path.is_file(), "找不到 AutoCAD 2023 的 acad.exe");
    Ok((path, profile))
}

#[cfg(windows)]
pub fn recover(path: &Path, drawing: &Drawing) -> Result<()> {
    use std::io::Write;
    use std::process::Command;
    use std::time::{Duration, Instant};
    let targets: BTreeSet<_> = drawing
        .spaces
        .iter()
        .flat_map(|space| &space.issues)
        .filter(|issue| issue.missing && issue.kind.starts_with("TCH_"))
        .filter_map(|issue| {
            i64::from_str_radix(&issue.handle, 16)
                .ok()
                .filter(|n| *n > 0)
        })
        .collect();
    ensure!(!targets.is_empty(), "当前图纸没有可提交给天正补全的对象");
    let (acad, profile) = auto_cad()?;
    let root = cache()
        .context("找不到本地缓存目录")?
        .join("RustNative-v1")
        .join(&drawing.sha256);
    fs::create_dir_all(&root)?;
    let job = tempfile::Builder::new()
        .prefix("job-")
        .tempdir_in(&root)?
        .keep();
    let input = job.join("drawing.dwg");
    let script = job.join("refresh.scr");
    fs::copy(path, &input)?;
    ensure!(
        dwg::hash_file(&input)? == drawing.sha256,
        "图纸已改变，请重新打开"
    );
    let marker = format!("{}.marker", job.file_name().unwrap().to_string_lossy());
    fs::write(job.join(&marker), b"")?;
    let mut writer = std::io::BufWriter::new(fs::File::create(&script)?);
    writeln!(writer, "(vl-load-com)")?;
    writeln!(
        writer,
        "(setq tzn (getvar \"DWGPREFIX\") tzcheck (and (= \"DRAWING.DWG\" (strcase (getvar \"DWGNAME\"))) (findfile (strcat tzn \"{marker}\"))))"
    )?;
    writeln!(
        writer,
        "{}",
        include_str!("native.lsp")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    )?;
    writeln!(
        writer,
        "(if (and tzcheck (member \"TCH_KERNAL.ARX\" (mapcar 'strcase (arx)))) (progn (setvar \"TILEMODE\" 1) (setq tzd (vla-get-ActiveDocument (vlax-get-acad-object)) tzf (open (strcat tzn \"geometry.txt\") \"w\"))))"
    )?;
    for target in targets {
        writeln!(
            writer,
            "(if tzf (vl-catch-all-apply 'tzrecover '(\"{target:X}\")))"
        )?;
    }
    writeln!(
        writer,
        "(if tzf (progn (close tzf) (setvar \"PROXYGRAPHICS\" 1) (vla-SaveAs tzd (strcat tzn \"native.dwg\")) (if (findfile (strcat tzn \"native.dwg\")) (close (open (strcat tzn \"complete.txt\") \"w\")))))"
    )?;
    writeln!(
        writer,
        "(if (and tzcheck (not (findfile (strcat tzn \"complete.txt\")))) (close (open (strcat tzn \"failed.txt\") \"w\")))\n"
    )?;
    writer.flush()?;
    let mut child = Command::new(acad)
        .arg(&input)
        .args(["/p", &profile, "/nologo", "/b"])
        .arg(&script)
        .current_dir(&job)
        .spawn()
        .context("无法启动天正 AutoCAD")?;
    let start = Instant::now();
    loop {
        if job.join("complete.txt").is_file() {
            return Ok(());
        }
        if job.join("failed.txt").is_file() {
            bail!("天正模块未处理这张副本，请确认 T30 已加载");
        }
        if child.try_wait()?.is_some() {
            bail!("AutoCAD 在补全完成前退出");
        }
        if start.elapsed() > Duration::from_secs(1800) {
            bail!("天正补全超过 30 分钟，请检查 AutoCAD 中是否有待确认提示");
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

#[cfg(not(windows))]
pub fn recover(_: &Path, _: &Drawing) -> Result<()> {
    bail!("天正原生补全需要 Windows 和已安装的 AutoCAD 2023 / 天正 T30")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mappings_ignore_invalid_and_duplicate_rows() {
        let map = parse_mapping("A B D\nA E\nB B\nC BAD !\n\n");
        assert_eq!(map, Mapping::from([(10, vec![11, 13])]));
    }
}
