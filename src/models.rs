use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::aria;
use crate::config::{Config, FileSpec};

#[derive(Clone)]
pub struct Item {
    pub repo: String,
    pub spec: FileSpec,
    pub local: PathBuf,
}

pub fn collect(cfg: &Config) -> Vec<Item> {
    let mut items = Vec::new();
    for spec in &cfg.model.files {
        items.push(Item {
            repo: cfg.model.repo.clone(),
            spec: spec.clone(),
            local: cfg.local_path(&cfg.model, spec),
        });
    }
    if cfg.drafter.enable {
        for spec in &cfg.drafter.files {
            items.push(Item {
                repo: cfg.drafter.repo.clone(),
                spec: spec.clone(),
                local: cfg.local_path(&cfg.drafter, spec),
            });
        }
    }
    items
}

#[derive(PartialEq, Clone, Copy)]
pub enum ItemState {
    Ok,
    Missing,
    SizeMismatch,
    /// файл есть в каталоге, но не описан в config.ini
    Foreign,
}

pub fn item_state(local: &Path, spec: &FileSpec) -> ItemState {
    match fs::metadata(local) {
        Err(_) => ItemState::Missing,
        Ok(m) => {
            if spec.size == 0 || m.len() == spec.size {
                ItemState::Ok
            } else {
                ItemState::SizeMismatch
            }
        }
    }
}

pub fn missing(cfg: &Config) -> Vec<Item> {
    collect(cfg)
        .into_iter()
        .filter(|it| item_state(&it.local, &it.spec) != ItemState::Ok)
        .collect()
}

pub fn mirror_urls(cfg: &Config, repo: &str, subpath: &str) -> Vec<String> {
    cfg.mirrors
        .iter()
        .map(|m| match m.as_str() {
            "hf-mirror" => format!("https://hf-mirror.com/{repo}/resolve/main/{subpath}"),
            "modelscope" => {
                format!("https://modelscope.cn/api/v1/models/{repo}/repo?Revision=master&FilePath={subpath}")
            }
            _ => format!("https://huggingface.co/{repo}/resolve/main/{subpath}"),
        })
        .collect()
}

pub fn human(bytes: u64) -> String {
    const GIB: u64 = 1024 * 1024 * 1024;
    const MIB: u64 = 1024 * 1024;
    if bytes >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    }
}

#[cfg(windows)]
pub mod win {
    use std::path::Path;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            lpDirectoryName: *const u16,
            lpFreeBytesAvailableToCaller: *mut u64,
            lpTotalNumberOfBytes: *mut u64,
            lpTotalNumberOfFreeBytes: *mut u64,
        ) -> i32;
    }

    pub fn free_bytes(path: &Path) -> Option<u64> {
        let prefix = path
            .components()
            .next()
            .filter(|c| matches!(c, std::path::Component::Prefix(_)))?;
        let mut w: Vec<u16> = prefix.as_os_str().to_string_lossy().encode_utf16().collect();
        w.push(0);
        let mut free: u64 = 0;
        unsafe {
            if GetDiskFreeSpaceExW(w.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) != 0
            {
                Some(free)
            } else {
                None
            }
        }
    }
}

pub fn check_space(
    cfg: &Config,
    need: u64,
    log: &mut dyn FnMut(String),
) -> Result<(), String> {
    #[cfg(windows)]
    {
        let Some(free) = win::free_bytes(&cfg.models_dir) else {
            log("[launcher] проверка места пропущена (не удалось определить диск)".into());
            return Ok(());
        };
        let need_plus = need + cfg.reserve_mb.saturating_mul(1024 * 1024);
        if free < need_plus {
            return Err(format!(
                "мало места: свободно {}, нужно {} (включая резерв {} MiB)",
                human(free),
                human(need_plus),
                cfg.reserve_mb
            ));
        }
        log(format!(
            "[launcher] места достаточно: свободно {}, нужно {}",
            human(free),
            human(need_plus)
        ));
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (cfg, need);
        Ok(())
    }
}

/// Проба скорости зеркал: Range-запрос первого файла модели.
pub fn probe(cfg: &Config, log: &mut dyn FnMut(String)) -> Vec<(String, u64)> {
    let first = match cfg.model.files.first() {
        Some(f) => f,
        None => return Vec::new(),
    };
    let mut out = Vec::new();
    for url in mirror_urls(cfg, &cfg.model.repo, &first.subpath) {
        let mirror = url
            .trim_start_matches("https://")
            .split('/')
            .next()
            .unwrap_or("?")
            .to_string();
        let speed = probe_one(&url, cfg.probe_bytes);
        log(format!("[launcher] проба {mirror}: {speed} Б/с"));
        out.push((mirror, speed));
    }
    out.sort_by(|a, b| b.1.cmp(&a.1));
    out
}

fn probe_one(url: &str, bytes: u64) -> u64 {
    let start = Instant::now();
    let resp = ureq::get(url)
        .set("User-Agent", "seppia-launcher/0.1")
        .set("Range", &format!("bytes=0-{}", bytes.saturating_sub(1)))
        .timeout(std::time::Duration::from_secs(25))
        .call();
    let Ok(resp) = resp else {
        return 0;
    };
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total: u64 = 0;
    let limit = std::time::Duration::from_secs(15);
    loop {
        if start.elapsed() > limit || total >= bytes {
            break;
        }
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => total += n as u64,
        }
    }
    let secs = start.elapsed().as_secs_f64();
    if secs > 0.05 {
        (total as f64 / secs) as u64
    } else {
        0
    }
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Скачивание всех файлов. `prog` вызывается как (номер_файла, готово, всего, скорость_Б/с).
pub fn download_all(
    aria_path: &Path,
    cfg: &Config,
    items: &[Item],
    log: &mut dyn FnMut(String),
    prog: &mut dyn FnMut(usize, u64, u64, u64),
) -> Result<(), String> {
    for (idx, item) in items.iter().enumerate() {
        let name = item
            .local
            .file_name()
            .map(|x| x.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("file{}", idx + 1));
        let uris = mirror_urls(cfg, &item.repo, &item.spec.subpath);
        log(format!(
            "[{}/{}] скачиваю {} ({})",
            idx + 1,
            items.len(),
            name,
            human(item.spec.size)
        ));

        let dir = item
            .local
            .parent()
            .unwrap_or(cfg.models_dir.as_path())
            .to_path_buf();
        let input = aria::write_input(
            &uris,
            &dir,
            &name,
            cfg.connections,
            &cfg.split,
            cfg.max_tries,
            item.spec.sha256.as_deref(),
        )
        .map_err(|e| format!("input-file: {e}"))?;
        let mut attempts = 0u32;
        let status = loop {
            attempts += 1;
            let (mut child, prog_rx) = aria::spawn(aria_path, &input, cfg.connections, &cfg.split)
                .map_err(|e| format!("запуск aria2c: {e}"))?;
            // input-файл удаляем ПОСЛЕ завершения aria2c: раннее удаление — гонка,
            // aria2 может не успеть его прочитать и упасть с кодом 1

            // прогресс берём из вывода aria2 (размер файла на диске при
            // многопоточной записи сразу «раздут» и врёт)
            let mut last_done: u64 = 0;
            let mut last_time = Instant::now();
            let mut speed: u64 = 0;
            let mut aria_total: u64 = 0;
            let st = loop {
                while let Ok(p) = prog_rx.try_recv() {
                    if p.total > 0 {
                        aria_total = p.total;
                    }
                    let now = Instant::now();
                    let dt = now.duration_since(last_time).as_secs_f64();
                    if dt >= 0.4 {
                        if dt > 0.0 {
                            speed = (p.done.saturating_sub(last_done) as f64 / dt) as u64;
                        }
                        last_done = p.done;
                        last_time = now;
                    }
                    let total = if aria_total > 0 { aria_total } else { item.spec.size };
                    prog(idx + 1, p.done.min(total.max(1)), total.max(1), speed);
                }
                match child.try_wait() {
                    Ok(Some(s)) => break s,
                    Ok(None) => thread::sleep(Duration::from_millis(200)),
                    Err(e) => return Err(format!("aria2c: {e}")),
                }
            };
            if st.success() || attempts >= 3 {
                break st;
            }
            log(format!(
                "[launcher] попытка {attempts} не удалась ({name}), пробую ещё раз — докачка с места обрыва"
            ));
            thread::sleep(Duration::from_secs(2));
        };
        if !status.success() {
            let _ = fs::remove_file(&input);
            return Err(format!("aria2c завершился с кодом {status} ({name})"));
        }
        let _ = fs::remove_file(&input);
        prog(idx + 1, item.spec.size, item.spec.size, 0);

        // контроль размера
        let meta = fs::metadata(&item.local)
            .map_err(|e| format!("{} не появился: {e}", item.local.display()))?;
        if item.spec.size != 0 && meta.len() != item.spec.size {
            return Err(format!(
                "{name}: размер {} != ожидалось {}",
                meta.len(),
                item.spec.size
            ));
        }
        // контроль sha256
        if let Some(want) = &item.spec.sha256 {
            let got = sha256_file(&item.local).map_err(|e| format!("sha256 {name}: {e}"))?;
            if !got.eq_ignore_ascii_case(want) {
                return Err(format!("{name}: sha256 не совпал"));
            }
        }
        log(format!("[launcher] готово: {name}"));
    }
    Ok(())
}

pub fn status_line(cfg: &Config) -> String {
    let items = collect(cfg);
    let ok = items
        .iter()
        .filter(|i| item_state(&i.local, &i.spec) == ItemState::Ok)
        .count();
    format!("{ok}/{} файлов на месте", items.len())
}

/// Разбор имени шарда "Base-00001-of-00002.gguf" → (base, idx, total, ext).
pub fn parse_shard_name(name: &str) -> Option<(String, String, String, String)> {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{e}")),
        None => (name.to_string(), String::new()),
    };
    let pos = stem.rfind("-of-")?;
    let total = &stem[pos + 4..];
    let before = &stem[..pos];
    let idx_pos = before.rfind('-')?;
    let idx = &before[idx_pos + 1..];
    let base = &before[..idx_pos];
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    if base.is_empty() || !digits(idx) || !digits(total) {
        return None;
    }
    Some((
        base.to_string(),
        idx.to_string(),
        total.to_string(),
        ext,
    ))
}

/// Унифицирует имена шардов в списке: у группы с одинаковыми total/ext
/// база берётся у шарда с наименьшим индексом; остальные переименовываются
/// под неё, сохраняя свой номер.
pub fn normalize_shard_names(names: &mut [String]) {
    let parsed: Vec<Option<(String, String, String, String)>> = names
        .iter()
        .map(|n| parse_shard_name(n))
        .collect();
    let mut groups: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (i, p) in parsed.iter().enumerate() {
        if let Some((_, _, total, ext)) = p {
            groups
                .entry((total.clone(), ext.clone()))
                .or_default()
                .push(i);
        }
    }
    for members in groups.values() {
        if members.len() < 2 {
            continue;
        }
        let mut sorted = members.clone();
        sorted.sort_by(|&a, &b| {
            let pa = parsed[a].as_ref().unwrap();
            let pb = parsed[b].as_ref().unwrap();
            (&pa.1, &pa.0).cmp(&(&pb.1, &pb.0))
        });
        let (base, _, total, ext) = parsed[sorted[0]].clone().unwrap();
        for &i in members {
            let (_, idx, _, _) = parsed[i].as_ref().unwrap();
            names[i] = format!("{base}-{idx}-of-{total}{ext}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ok() {
        let r = parse_shard_name("Qwen4-35B-A3B-UD-IQ4_XS-00001-of-00002.gguf").unwrap();
        assert_eq!(r.0, "Qwen4-35B-A3B-UD-IQ4_XS");
        assert_eq!(r.1, "00001");
        assert_eq!(r.2, "00002");
        assert_eq!(r.3, ".gguf");
        assert!(parse_shard_name("mmproj-F16.gguf").is_none());
        assert!(parse_shard_name("model-00001-of-00002.safetensors").is_some());
    }

    #[test]
    fn normalize_mixes() {
        let mut names = vec![
            "OtherRepo-Q4_K_M-00002-of-00002.gguf".to_string(),
            "Qwen4-35B-A3B-UD-IQ4_XS-00001-of-00002.gguf".to_string(),
            "mmproj-F16.gguf".to_string(),
        ];
        normalize_shard_names(&mut names);
        assert_eq!(names[0], "Qwen4-35B-A3B-UD-IQ4_XS-00002-of-00002.gguf");
        assert_eq!(names[1], "Qwen4-35B-A3B-UD-IQ4_XS-00001-of-00002.gguf");
        assert_eq!(names[2], "mmproj-F16.gguf");
    }

    #[test]
    fn normalize_single_untouched() {
        let mut names = vec!["Lone-00003-of-00008.gguf".to_string()];
        normalize_shard_names(&mut names);
        assert_eq!(names[0], "Lone-00003-of-00008.gguf");
    }
}
