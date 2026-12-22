use super::cache;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::{env, fs};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub acad: String,
    pub profile: String,
    pub launcher: String,
}

#[derive(Clone, Debug)]
pub struct Installation {
    pub exe: PathBuf,
    pub profile: String,
    pub version: (u32, u32),
}

impl Settings {
    pub fn load() -> Self {
        cache()
            .and_then(|root| fs::read(root.join("native-settings.json")).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        use std::io::Write;
        if !self.acad.trim().is_empty() {
            executable(Path::new(self.acad.trim()), "acad.exe")?;
        }
        if !self.launcher.trim().is_empty() {
            executable(Path::new(self.launcher.trim()), "TGStart.exe")?;
        }
        let root = cache().context("无法获取本机设置目录")?;
        fs::create_dir_all(&root)?;
        let mut temp = tempfile::NamedTempFile::new_in(&root)?;
        temp.write_all(&serde_json::to_vec_pretty(self)?)?;
        temp.persist(root.join("native-settings.json"))?;
        Ok(())
    }

    #[cfg(windows)]
    pub fn start_launcher(&self) -> Result<()> {
        let path = executable(Path::new(self.launcher.trim()), "TGStart.exe")?;
        super::shell::launch(&path, path.parent().context("启动器目录无效")?, &[])
            .context("无法启动所选的天正软件")?;
        Ok(())
    }

    #[cfg(not(windows))]
    pub fn start_launcher(&self) -> Result<()> {
        anyhow::bail!("启动天正需要 Windows");
    }

    pub fn resolve(&self, installs: &[Installation]) -> Result<(PathBuf, String)> {
        let manual = !self.acad.trim().is_empty();
        let profile = self.profile.trim();
        let abs = manual
            .then(|| executable(Path::new(self.acad.trim()), "acad.exe"))
            .transpose()?;
        let matches = |entry: &&Installation| {
            profile.is_empty() || entry.profile.eq_ignore_ascii_case(profile)
        };
        if let Some(exe) = abs {
            let entry = installs
                .iter()
                .filter(matches)
                .find(|row| fs::canonicalize(&row.exe).ok() == fs::canonicalize(&exe).ok());
            if let Some(entry) = entry {
                return Ok((exe, entry.profile.clone()));
            }
            ensure!(
                !profile.is_empty() && installs.iter().any(|entry| matches(&entry)),
                "所选 AutoCAD 没有已识别的天正配置。请先启动天正完成配置，再点「重新检测」"
            );
            return Ok((exe, profile.to_owned()));
        }
        let selected = installs
            .iter()
            .filter(matches)
            .find(|row| row.exe.is_file())
            .context(
                "未找到已安装并配置天正的 AutoCAD。请打开「天正设置」指定本机路径或先启动天正",
            )?;
        Ok((selected.exe.clone(), selected.profile.clone()))
    }
}

fn executable(path: &Path, name: &str) -> Result<PathBuf> {
    ensure!(
        path.is_absolute()
            && path
                .file_name()
                .is_some_and(|file| file.eq_ignore_ascii_case(name)),
        "请选择 {name} 的完整路径"
    );
    ensure!(path.is_file(), "找不到指定的 {name}，请重新选择");
    Ok(path.to_owned())
}

pub fn resolve() -> Result<(PathBuf, String)> {
    let mut settings = Settings::load();
    if let Some(exe) = env::var_os("TZCAD_ACAD_EXE") {
        settings.acad = exe
            .into_string()
            .map_err(|_| anyhow::anyhow!("AutoCAD 路径无法识别"))?;
    }
    if let Ok(profile) = env::var("TZCAD_TIANZHENG_PROFILE") {
        settings.profile = profile;
    }
    settings.resolve(&installed())
}

#[cfg(windows)]
pub fn installed() -> Vec<Installation> {
    use winreg::{RegKey, enums::*};
    let registry = r"Software\Autodesk\AutoCAD";
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
    let current = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(users) = current.open_subkey(registry) else {
        return vec![];
    };
    let mut result = Vec::new();
    for release in users.enum_keys().filter_map(Result::ok) {
        let Some((major, minor)) = release
            .strip_prefix('R')
            .and_then(|v| v.split_once('.'))
            .and_then(|(major, minor)| Some((major.parse().ok()?, minor.parse().ok()?)))
        else {
            continue;
        };
        let Ok(products) = users.open_subkey(&release) else {
            continue;
        };
        for product in products.enum_keys().filter_map(Result::ok) {
            let key = format!(r"{registry}\{release}\{product}");
            let location = [KEY_READ | KEY_WOW64_64KEY, KEY_READ | KEY_WOW64_32KEY]
                .into_iter()
                .find_map(|flag| {
                    machine
                        .open_subkey_with_flags(&key, flag)
                        .ok()
                        .and_then(|key| key.get_value::<String, _>("AcadLocation").ok())
                });
            let Some(path) = location else { continue };
            let exe = PathBuf::from(path).join("acad.exe");
            let Ok(profiles) = products.open_subkey(format!(r"{product}\Profiles")) else {
                continue;
            };
            for profile in profiles.enum_keys().filter_map(Result::ok) {
                let has_kernel = profiles
                    .open_subkey(format!(r"{profile}General"))
                    .ok()
                    .and_then(|key| key.get_value::<String, _>("ACAD").ok())
                    .is_some_and(|paths| {
                        paths
                            .split(';')
                            .any(|path| Path::new(path.trim()).join("tch_kernal.arx").is_file())
                    });
                if (profile.to_ascii_uppercase().starts_with("TARCH") || has_kernel)
                    && exe.is_file()
                {
                    result.push(Installation {
                        exe: exe.clone(),
                        profile,
                        version: (major, minor),
                    });
                }
            }
        }
    }
    order(&mut result);
    result
}

#[cfg(not(windows))]
pub fn installed() -> Vec<Installation> {
    Vec::new()
}

#[cfg(any(windows, test))]
fn order(installed: &mut [Installation]) {
    let rank = |profile: &str| {
        let suffix = profile.get(5..).unwrap_or_default();
        let build = suffix.split(['v', 'V']).collect::<Vec<_>>();
        let number = |s: Option<&&str>| s.and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        (number(build.first()), number(build.get(1)))
    };
    installed.sort_by_key(|i| std::cmp::Reverse((rank(&i.profile), i.version)));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_portable_and_explicit_installations() {
        let temp = tempfile::tempdir().unwrap();
        let make = |name: &str, profile: &str, version| {
            let folder = temp.path().join(name);
            fs::create_dir(&folder).unwrap();
            let exe = folder.join("acad.exe");
            fs::write(&exe, []).unwrap();
            Installation {
                exe,
                profile: profile.into(),
                version,
            }
        };
        let a = make("CAD 2023 中文", "TArch30V2", (24, 2));
        let b = make("CAD 2025", "TArch30V2", (25, 0));
        let c = make("CAD 2026", "TArch20", (25, 1));
        let mut values = vec![a.clone(), c, b.clone()];
        order(&mut values);
        assert_eq!(Settings::default().resolve(&values).unwrap().0, b.exe);
        assert!(Settings::default().resolve(&[]).is_err());
        let explicit = Settings {
            acad: a.exe.to_string_lossy().into_owned(),
            profile: a.profile.clone(),
            ..Settings::default()
        };
        assert_eq!(explicit.resolve(&values).unwrap().0, a.exe);
        let invalid = Settings {
            acad: "missing.exe".to_owned(),
            ..Settings::default()
        };
        assert!(invalid.resolve(&values).is_err());
    }
}
