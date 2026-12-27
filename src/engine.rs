use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const NO_WINDOW: u32 = 0x08000000;

use crate::{dl, gpu};

/// Default seppia version to install (GitHub release tag).
pub const DEFAULT_VERSION: &str = "v0.7.0";

/// Version of the installed seppia.exe (from `--version`), if present.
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

/// Whether the needed seppia.exe version is already installed.
pub fn installed(exe: &Path, version: Option<&str>) -> bool {
    if !exe.is_file() {
        return false;
    }
    match version {
        None => true,
        Some(v) => installed_version(exe).as_deref() == Some(v.trim_start_matches('v')),
    }
}

/// Install plan: release tag, archive name, size.
pub struct Plan {
    pub tag: String,
    pub zip: String,
    pub size: u64,
}

/// Resolves the release (specific tag or latest) and the seppia-*.zip archive.
pub fn plan(version: Option<&str>) -> Result<Plan, String> {
    let resp = ureq::get("https://api.github.com/repos/sfumato-ai/seppia/releases?per_page=30")
        .set("User-Agent", "seppia-launcher/0.1")
        .timeout(std::time::Duration::from_secs(20))
        .call()
        .map_err(|e| format!("GitHub API: {e}"))?;
    let text = resp.into_string().map_err(|e| e.to_string())?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let releases = json.as_array().ok_or("invalid GitHub response")?;
    let want = version.map(|v| v.trim_start_matches('v').to_lowercase());
    let rel = releases
        .iter()
        .find(|r| {
            want.as_ref().map_or(true, |w| {
                r["tag_name"]
                    .as_str()
                    .map(|t| t.trim_start_matches('v').to_lowercase())
                    .as_deref()
                    == Some(w.as_str())
            })
        })
        .or_else(|| releases.first())
        .ok_or("no releases found")?;
    let tag = rel["tag_name"].as_str().ok_or("no tag_name")?.to_string();
    // the same archive that ensure downloads: seppia-windows-x86_64-<cu>.zip
    let cu = gpu::cuda_variant(&gpu::query());
    let want_name = format!("seppia-windows-x86_64-{cu}.zip");
    let assets = rel["assets"].as_array().ok_or("no assets")?;
    let asset = assets
        .iter()
        .find(|a| a["name"].as_str() == Some(want_name.as_str()))
        .or_else(|| {
            assets.iter().find(|a| {
                a["name"]
                    .as_str()
                    .map(|n| n.starts_with("seppia-windows") && n.ends_with(".zip"))
                    .unwrap_or(false)
            })
        })
        .ok_or("seppia-windows-*.zip archive not found in the release")?;
    Ok(Plan {
        tag,
        zip: asset["name"].as_str().ok_or("archive name")?.to_string(),
        size: asset["size"].as_u64().unwrap_or(0),
    })
}

/// Finds or installs seppia.exe next to the launcher.
/// `version` is a release tag (e.g. "v0.8.3") or None = latest.
pub fn ensure(
    exe_dir: &Path,
    log: &mut dyn FnMut(String),
    version: Option<&str>,
    prog: &mut dyn FnMut(u64, u64),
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
                    "[seppia] installed: {}, requested: {v} — reinstalling",
                    have.as_deref().unwrap_or("unknown")
                ));
            }
        }
    }

    let gpu_info = gpu::query();
    let cu = gpu::cuda_variant(&gpu_info);
    let driver = gpu_info.driver.as_deref().unwrap_or("no nvidia-smi");
    log(format!("[seppia] driver: {driver} → build {cu}"));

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

    log(format!("[seppia] downloading {zip_name}"));
    log(format!("[seppia] source: {url}"));
    let zip_path = tmp.join(&zip_name);
    let mut last_log = std::time::Instant::now();
    let mut last_done = 0u64;
    dl::fetch(&[url], &zip_path, 0, 4, &mut |done, total| {
        prog(done, total);
        // verbose log: every 2 seconds — size, percent, speed
        if last_log.elapsed().as_secs_f64() >= 2.0 {
            let dt = last_log.elapsed().as_secs_f64();
            let speed = done.saturating_sub(last_done) as f64 / dt;
            log(format!(
                "[seppia] {:.1} / {:.1} MiB ({:.0}%), {:.1} MiB/s",
                done as f64 / 1048576.0,
                total as f64 / 1048576.0,
                done as f64 / total.max(1) as f64 * 100.0,
                speed / 1048576.0
            ));
            last_log = std::time::Instant::now();
            last_done = done;
        }
    })?;
    log(format!(
        "[seppia] archive downloaded: {:.1} MiB",
        fs::metadata(&zip_path).map(|m| m.len() as f64 / 1048576.0).unwrap_or(0.0)
    ));
    if !zip_path.is_file() {
        let _ = fs::remove_dir_all(&tmp);
        return Err("seppia archive did not download".into());
    }

    log("[seppia] extracting ...".into());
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
        log(format!("[seppia]   installed: {}", fname.to_string_lossy()));
    }
    let _ = fs::remove_dir_all(&tmp);

    if target.is_file() {
        Ok(target)
    } else {
        Err("seppia.exe did not appear after extraction".into())
    }
}

