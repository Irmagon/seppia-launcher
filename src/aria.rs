use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const UA: &str = "seppia-launcher/0.1";

fn req(url: &str) -> Result<ureq::Request, String> {
    Ok(ureq::get(url)
        .set("User-Agent", UA)
        .timeout(Duration::from_secs(90)))
}

/// Ищет aria2c.exe рядом с лаунчером и в PATH; при отсутствии — скачивает.
pub fn ensure(exe_dir: &Path) -> Result<PathBuf, String> {
    for cand in [
        exe_dir.join("aria2c.exe"),
        exe_dir.join("aria2").join("aria2c.exe"),
        exe_dir.join("bin").join("aria2c.exe"),
    ] {
        if cand.is_file() {
            return Ok(cand);
        }
    }
    if let Ok(out) = Command::new("where").args(["aria2c.exe"]).output() {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(first) = text.lines().next() {
                let p = PathBuf::from(first.trim());
                if p.is_file() {
                    return Ok(p);
                }
            }
        }
    }

    println!("[launcher] aria2c.exe не найден — скачиваю с GitHub releases...");
    let api = req("https://api.github.com/repos/aria2/aria2/releases/latest")
        .map_err(|e| e.to_string())?
        .call()
        .map_err(|e| format!("GitHub API: {e}"))?;
    let text = api.into_string().map_err(|e| e.to_string())?;
    let json: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("JSON: {e}"))?;

    let assets = json["assets"].as_array().ok_or("нет assets")?;
    let find = |want64: bool| {
        assets.iter().find_map(|a| {
            let name = a["name"].as_str().unwrap_or("");
            let lower = name.to_lowercase();
            let ok = lower.contains("win")
                && lower.ends_with(".zip")
                && (!want64 || lower.contains("64"));
            if ok {
                a["browser_download_url"].as_str().map(|x| x.to_string())
            } else {
                None
            }
        })
    };
    let url = find(true)
        .or_else(|| find(false))
        .ok_or("в последнем релизе aria2 нет Windows ZIP")?;

    println!("[launcher] {url}");
    let resp = req(&url)
        .map_err(|e| e.to_string())?
        .call()
        .map_err(|e| format!("скачивание aria2: {e}"))?;
    let mut buf: Vec<u8> = Vec::new();
    resp.into_reader()
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;

    let cursor = std::io::Cursor::new(buf);
    let mut archive =
        zip::ZipArchive::new(cursor).map_err(|e| format!("ZIP aria2: {e}"))?;
    let mut best: Option<(usize, Vec<u8>)> = None;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_lowercase();
        if name.ends_with("aria2c.exe") {
            let depth = entry.name().matches('/').count();
            let better = best
                .as_ref()
                .map(|(d, _)| depth < *d)
                .unwrap_or(true);
            if better {
                let mut data = Vec::new();
                entry
                    .read_to_end(&mut data)
                    .map_err(|e| e.to_string())?;
                best = Some((depth, data));
            }
        }
    }
    let (_, data) = best.ok_or("aria2c.exe не найден внутри архива")?;
    let dest = exe_dir.join("aria2c.exe");
    fs::write(&dest, &data).map_err(|e| format!("запись {}: {e}", dest.display()))?;
    println!("[launcher] aria2c установлен: {}", dest.display());
    Ok(dest)
}

/// Простой запуск aria2c (одна ссылка / прямой файл).
pub fn run(aria: &Path, args: &[&str]) -> Result<(), String> {
    let status = Command::new(aria)
        .args(args)
        .status()
        .map_err(|e| format!("не удалось запустить {}: {e}", aria.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("aria2c завершился с кодом {status}"))
    }
}

/// Загрузка одного файла через input-file: несколько зеркал одной строкой (TAB),
/// опции с отступом — формат, документированный в aria2.
pub fn download_file(
    aria: &Path,
    uris: &[String],
    local_dir: &Path,
    out_name: &str,
    connections: u32,
    split: &str,
    max_tries: u32,
    sha256: Option<&str>,
) -> Result<(), String> {
    if uris.is_empty() {
        return Err("нет ни одного зеркала".into());
    }
    fs::create_dir_all(local_dir)
        .map_err(|e| format!("не могу создать {}: {e}", local_dir.display()))?;

    let input_path = std::env::temp_dir().join(format!(
        "seppia-launcher-{}.aria2txt",
        std::process::id()
    ));
    let mut input = String::new();
    input.push_str(&uris.join("\t"));
    input.push('\n');
    input.push_str(&format!("  dir={}\n", local_dir.display()));
    input.push_str(&format!("  out={out_name}\n"));
    input.push_str("  continue=true\n");
    input.push_str("  allow-overwrite=true\n");
    input.push_str("  auto-file-renaming=false\n");
    input.push_str("  file-allocation=none\n");
    input.push_str(&format!("  max-tries={max_tries}\n"));
    input.push_str("  retry-wait=3\n");
    input.push_str("  connect-timeout=15\n");
    input.push_str("  timeout=30\n");
    input.push_str("  summary-interval=5\n");
    if let Some(h) = sha256 {
        input.push_str(&format!("  checksum=sha-256={h}\n"));
    }
    fs::write(&input_path, input.as_bytes())
        .map_err(|e| format!("не могу записать {}: {e}", input_path.display()))?;

    let conn = connections.to_string();
    let result = Command::new(aria)
        .arg("-x")
        .arg(&conn)
        .arg("-s")
        .arg(&conn)
        .arg("-k")
        .arg(split)
        .arg("--console-log-level=warn")
        .arg("--summary-interval=10")
        .arg("-i")
        .arg(&input_path)
        .status()
        .map(|s| s.success());
    let _ = fs::remove_file(&input_path);

    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err("aria2c завершился с ошибкой".into()),
        Err(e) => Err(format!("не удалось запустить aria2c: {e}")),
    }
}
