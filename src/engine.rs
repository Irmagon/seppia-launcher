use std::fs;
use std::io;
use std::path::Path;

use crate::{aria, gpu};

/// Находит или устанавливает seppia.exe рядом с лаунчером.
pub fn ensure(exe_dir: &Path, aria_path: &Path) -> Result<std::path::PathBuf, String> {
    let target = exe_dir.join("seppia.exe");
    if target.is_file() {
        return Ok(target);
    }

    let gpu_info = gpu::query();
    let cu = gpu::cuda_variant(&gpu_info);
    let driver = gpu_info.driver.as_deref().unwrap_or("нет nvidia-smi");
    println!("[seppia] драйвер: {driver} → сборка {cu}");

    let zip_name = format!("seppia-windows-x86_64-{cu}.zip");
    let url = format!(
        "https://github.com/sfumato-ai/seppia/releases/latest/download/{zip_name}"
    );

    let tmp = std::env::temp_dir().join(format!("seppia-launcher-dl-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;

    println!("[seppia] скачиваю {zip_name} ...");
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
    )?;

    let zip_path = tmp.join(&zip_name);
    if !zip_path.is_file() {
        let _ = fs::remove_dir_all(&tmp);
        return Err("архив seppia не скачался".into());
    }

    println!("[seppia] распаковываю ...");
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
        println!("[seppia]   установлен: {}", fname.to_string_lossy());
    }
    let _ = fs::remove_dir_all(&tmp);

    if target.is_file() {
        Ok(target)
    } else {
        Err("seppia.exe не появился после распаковки".into())
    }
}
