use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const NO_WINDOW: u32 = 0x08000000;

use crate::{aria, gpu};

/// Дефолтная версия seppia для установки (тег релиза GitHub).
pub const DEFAULT_VERSION: &str = "v0.7.0";

/// Версия установленного seppia.exe (вывод `--version`), если он есть.
pub fn installed_version(exe: &Path) -> Option<String> {
    if !exe.is_file() {
        return None;
    }
    let mut cmd = Command::new(exe);
    cmd.arg("--version");
    #[cfg(windows)]
    cmd.creation_flags(NO_WINDOW);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for tok in text.split_whitespace() {
        let t = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.');
        let t = t.strip_prefix(['v', 'V']).unwrap_or(t);
        if t.chars().next().is_some_and(|c| c.is_ascii_digit()) && t.contains('.') {
            return Some(t.to_string());
        }
    }
    None
}

/// Находит или устанавливает seppia.exe рядом с лаунчером.
/// `version` — тег релиза (например "v0.8.3") или None = latest.
pub fn ensure(
    exe_dir: &Path,
    aria_path: &Path,
    log: &mut dyn FnMut(String),
    quiet: bool,
    version: Option<&str>,
) -> Result<std::path::PathBuf, String> {
    let target = exe_dir.join("seppia.exe");
    if target.is_file() {
        match version {
            None => return Ok(target),
            Some(v) => {
                let want = v.trim_start_matches('v');
                let have = installed_version(&target);
                if have.as_deref() == Some(want) {
                    return Ok(target);
                }
                log(format!(
                    "[seppia] установлена: {}, запрошена: {v} — переустанавливаю",
                    have.as_deref().unwrap_or("неизвестно")
                ));
            }
        }
    }

    let gpu_info = gpu::query();
    let cu = gpu::cuda_variant(&gpu_info);
    let driver = gpu_info.driver.as_deref().unwrap_or("нет nvidia-smi");
    log(format!("[seppia] драйвер: {driver} → сборка {cu}"));

    let zip_name = format!("seppia-windows-x86_64-{cu}.zip");
    let base = match version {
        Some(v) => format!(
            "https://github.com/sfumato-ai/seppia/releases/download/{v}/"
        ),
        None => "https://github.com/sfumato-ai/seppia/releases/latest/download/"
            .to_string(),
    };
    let url = format!("{base}{zip_name}");

    let tmp = std::env::temp_dir().join(format!("seppia-launcher-dl-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;

    log(format!("[seppia] скачиваю {zip_name} ..."));
    aria::run(
        aria_path,
        &[
            "-x", "8",
            "-s", "8",
            "--file-allocation=none",
            "--auto-file-renaming=false",
            "--allow-overwrite=true",
            "-d", tmp.to_str().unwrap(),
            "-o", &zip_name,
            "--console-log-level=warn",
            "--summary-interval=10",
            &url,
        ],
        quiet,
    )?;

    let zip_path = tmp.join(&zip_name);
    if !zip_path.is_file() {
        let _ = fs::remove_dir_all(&tmp);
        return Err("архив seppia не скачался".into());
    }

    log("[seppia] распаковываю ...".into());
    let file = fs::File::open(&zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let Some(name) = entry.enclosed_name() else {
            continue;
        };
        let Some(fname) = name.file_name() else {
            continue;
        };
        let dst = exe_dir.join(fname);
        let mut out = fs::File::create(&dst).map_err(|e| e.to_string())?;
        io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        log(format!("[seppia]   установлен: {}", fname.to_string_lossy()));
    }
    let _ = fs::remove_dir_all(&tmp);

    if target.is_file() {
        Ok(target)
    } else {
        Err("seppia.exe не появился после распаковки".into())
    }
}
