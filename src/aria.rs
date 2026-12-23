use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const NO_WINDOW: u32 = 0x08000000;

const UA: &str = "seppia-launcher/0.1";

fn req(url: &str) -> Result<ureq::Request, String> {
    Ok(ureq::get(url)
        .set("User-Agent", UA)
        .timeout(Duration::from_secs(90)))
}

/// Ищет aria2c.exe рядом с лаунчером и в PATH; при отсутствии — скачивает.
pub fn ensure(exe_dir: &Path, log: &mut dyn FnMut(String)) -> Result<PathBuf, String> {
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

    log("[launcher] aria2c.exe не найден — скачиваю с GitHub releases...".into());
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

    log(format!("[launcher] {url}"));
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
    log(format!("[launcher] aria2c установлен: {}", dest.display()));
    Ok(dest)
}

/// Простой запуск aria2c (одна ссылка / прямой файл).
pub fn run(aria: &Path, args: &[&str], quiet: bool) -> Result<(), String> {
    let mut cmd = Command::new(aria);
    cmd.args(args);
    #[cfg(windows)]
    cmd.creation_flags(NO_WINDOW);
    if quiet {
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
    }
    let status = cmd
        .status()
        .map_err(|e| format!("не удалось запустить {}: {e}", aria.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("aria2c завершился с кодом {status}"))
    }
}

/// Файл input для aria2: список зеркал одной строкой (TAB) + опции с отступом.
pub fn write_input(
    uris: &[String],
    local_dir: &Path,
    out_name: &str,
    connections: u32,
    split: &str,
    max_tries: u32,
    sha256: Option<&str>,
) -> std::io::Result<PathBuf> {
    if uris.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "нет ни одного зеркала",
        ));
    }
    fs::create_dir_all(local_dir)?;

    let input_path = std::env::temp_dir().join(format!(
        "seppia-launcher-{}.aria2txt",
        std::process::id()
    ));
    let _ = (connections, split); // используются при spawn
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
    fs::write(&input_path, input.as_bytes())?;
    Ok(input_path)
}

/// Прогресс aria2, распарсенный из её вывода: (готово_байт, всего_байт).
#[derive(Clone, Copy)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
}

/// Парсит строки вида "[#f60183 852MiB/857MiB(99%) CN:2 DL:88MiB]".
fn parse_progress(line: &str) -> Option<Progress> {
    let open = line.find('(')?;
    let before = &line[..open];
    // отрезаем префикс вида "[#f60183 " — остаётся "852MiB/857MiB"
    let start = before.rfind(' ').map(|i| i + 1).unwrap_or(0);
    let seg = &before[start..];
    let slash = seg.rfind('/')?;
    let cur = parse_size(seg[..slash].trim())?;
    let total = parse_size(seg[slash + 1..].trim())?;
    Some(Progress { done: cur, total })
}

fn parse_size(s: &str) -> Option<u64> {
    let num_end = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let num: f64 = s[..num_end].parse().ok()?;
    let unit = &s[num_end..];
    let mult: f64 = match unit {
        "" | "B" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0_f64.powi(4),
        _ => return None,
    };
    Some((num * mult) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_line() {
        let p = parse_progress("[#f60183 852MiB/857MiB(99%) CN:2 DL:88MiB]").unwrap();
        assert_eq!(p.total, 857 * 1024 * 1024);
        assert!(p.done > 800 * 1024 * 1024);
        assert!(parse_progress("обычный текст").is_none());
        assert_eq!(parse_size("1.5GiB").unwrap(), (1.5 * 1024.0_f64.powi(3)) as u64);
    }
}

/// Запускает aria2c по input-файлу; перехватывает вывод для прогресса.
/// Возвращает (процесс, приёмник прогресса).
pub fn spawn(
    aria: &Path,
    input_path: &Path,
    connections: u32,
    split: &str,
) -> std::io::Result<(std::process::Child, std::sync::mpsc::Receiver<Progress>)> {
    let conn = connections.to_string();
    let mut cmd = Command::new(aria);
    cmd.arg("-x")
        .arg(&conn)
        .arg("-s")
        .arg(&conn)
        .arg("-k")
        .arg(split)
        .arg("--console-log-level=warn")
        .arg("--summary-interval=1")
        .arg("-i")
        .arg(input_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(NO_WINDOW);
    let mut child = cmd.spawn()?;

    let (tx, rx) = std::sync::mpsc::channel();
    fn reader<R: std::io::Read + Send + 'static>(
        mut out: R,
        tx: std::sync::mpsc::Sender<Progress>,
    ) {
        let mut buf = String::new();
        let mut tmp = [0u8; 8192];
        loop {
            match out.read(&mut tmp) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    buf.push_str(&String::from_utf8_lossy(&tmp[..n]));
                    while let Some(pos) = buf.find('\n') {
                        let line: String = buf.drain(..=pos).collect();
                        if let Some(p) = parse_progress(&line) {
                            let _ = tx.send(p);
                        }
                    }
                }
            }
        }
    }
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        std::thread::spawn(move || reader(out, tx));
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        std::thread::spawn(move || reader(err, tx));
    }
    drop(tx);
    Ok((child, rx))
}
