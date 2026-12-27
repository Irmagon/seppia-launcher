use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config::{self, Config};
use crate::{engine, gpu, launch, models};

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|x| x.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn find_config(_exe_dir: &Path) -> PathBuf {
    config::locate()
}

fn ask(prompt: &str, default_yes: bool) -> bool {
    print!("{prompt} [{}] ", if default_yes { "Y/n" } else { "y/N" });
    std::io::stdout().flush().ok();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
        return default_yes;
    }
    let t = line.trim().to_lowercase();
    if t.is_empty() {
        return default_yes;
    }
    !(t.starts_with('n'))
}

fn print_gpu() {
    let g = gpu::query();
    match (&g.name, &g.driver) {
        (Some(name), Some(drv)) => {
            let mem = g.mem_total_mib.unwrap_or(0);
            let free = g.mem_free_mib.unwrap_or(0);
            println!(
                "GPU: {name}, driver {drv}, VRAM {} MiB (free {} MiB)",
                mem, free
            );
        }
        _ => println!("GPU: nvidia-smi did not respond"),
    }
}

fn do_engines(exe_dir: &Path) -> Result<std::path::PathBuf, String> {
    let mut log = |s: String| println!("{s}");
    let seppia = engine::ensure(
        exe_dir,
        &mut log,
        Some(engine::DEFAULT_VERSION),
        &mut |done, total| {
            if total > 0 {
                print!("\r[seppia] {:.1}%   ", done as f64 / total as f64 * 100.0);
                use std::io::Write;
                let _ = std::io::stdout().flush();
            }
        },
    )?;
    println!();
    Ok(seppia)
}

fn do_download(cfg: &Config) -> Result<(), String> {
    let miss = models::missing(cfg);
    if miss.is_empty() {
        println!("[launcher] all model files are in place");
        return Ok(());
    }
    let total: u64 = miss.iter().map(|m| m.spec.size).sum();
    println!(
        "[launcher] need to download {} file(s), ~{}",
        miss.len(),
        models::human(total)
    );
    let mut log = |s: String| println!("{s}");
    models::check_space(cfg, total, &mut log)?;

    if cfg.probe {
        let probes = models::probe(cfg, &mut log);
        if let Some((best, speed)) = probes.first() {
            if *speed > 0 && total > 0 {
                let secs = total as f64 / *speed as f64;
                println!(
                    "[launcher] order: {} | ETA ~{} min (speed {best})",
                    probes
                        .iter()
                        .map(|(m, _)| m.as_str())
                        .collect::<Vec<_>>()
                        .join(" > "),
                    (secs / 60.0).ceil() as u64
                );
            }
        }
    }

    if cfg.confirm && !ask(&format!("Download {}?", models::human(total)), true) {
        println!("[launcher] cancelled by user");
        return Ok(());
    }

    models::download_all(
        cfg,
        &miss,
        &mut log,
        &mut |i, done, total, speed| {
            if total > 0 {
                let rate = if speed > 0 {
                    format!(", {:.1} MiB/s", speed as f64 / (1024.0 * 1024.0))
                } else {
                    String::new()
                };
                println!(
                    "[launcher] file {i}: {:.1}%{rate}",
                    done as f64 / total as f64 * 100.0
                );
            }
        },
    )?;
    println!("[launcher] download complete");
    Ok(())
}

fn print_status(cfg: &Config, exe_dir: &Path) {
    println!("\n=== Status ===");
    print_gpu();
    let seppia_ok = exe_dir.join("seppia.exe").is_file();
    println!(
        "seppia.exe: {}",
        if seppia_ok { "yes" } else { "NO" }
    );
    for item in models::collect(cfg) {
        let mark = match models::item_state(&item.local, &item.spec) {
            models::ItemState::Ok => "OK    ",
            models::ItemState::SizeMismatch => "SIZE  ",
            models::ItemState::Missing => "MISS  ",
            models::ItemState::Foreign => "OTHER ",
        };
        println!(
            "{mark} {} ({})",
            item.local.display(),
            models::human(item.spec.size)
        );
    }
    println!();
}

fn do_launch(cfg: &Config, exe_dir: &Path) {
    let seppia = exe_dir.join("seppia.exe");
    if !seppia.is_file() {
        println!("[launcher] seppia.exe missing — install the engines first (option 1)");
        return;
    }
    if models::missing(cfg).len() > 0 {
        println!("[launcher] missing model files: {}", models::status_line(cfg));
        if !ask("Download now?", true) {
            return;
        }
        if let Err(e) = do_download(cfg) {
            println!("[launcher] download error: {e}");
            return;
        }
    }
    if !cfg.serve_model().is_file() {
        println!("[launcher] main model file not found: {}", cfg.serve_model().display());
        return;
    }

    let args = launch::build_args(cfg, None);
    println!("\nCommand:");
    println!("  {} {}", seppia.display(), args.join(" "));
    if !ask("\nStart?", true) {
        return;
    }
    match launch::run(&seppia, cfg) {
        Ok(status) => {
            if status.success() {
                println!("[launcher] seppia exited normally");
            } else {
                println!("[launcher] seppia exited with error: {status}");
            }
        }
        Err(e) => println!("[launcher] failed to start seppia: {e}"),
    }
}

pub fn run() -> i32 {
    let exe_dir = exe_dir();
    let cfg_path = find_config(&exe_dir);
    let cfg = match Config::load(&cfg_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            eprintln!("Press Enter to exit...");
            let mut sink = String::new();
            let _ = std::io::stdin().read_line(&mut sink);
            return 1;
        }
    };

    println!("=== SEPPIA LAUNCHER ===");
    println!("config: {}", cfg_path.display());
    println!("model: {}", cfg.model_name);

    loop {
        println!();
        println!("  [1] Install engines (seppia.exe)");
        println!("  [2] Download/verify models");
        println!("  [3] File status");
        println!("  [4] Start seppia serve");
        println!("  [5] Open config.ini");
        println!("  [0] Exit");
        print!("choice: ");
        std::io::stdout().flush().ok();

        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(0) => return 0,
            Err(_) => return 1,
            _ => {}
        }
        match line.trim() {
            "1" => {
                match do_engines(&exe_dir) {
                    Ok(p) => println!("[launcher] done: {}", p.display()),
                    Err(e) => println!("[launcher] error: {e}"),
                }
            }
            "2" => {
                if let Err(e) = do_download(&cfg) {
                    println!("[launcher] error: {e}");
                }
            }
            "3" => print_status(&cfg, &exe_dir),
            "4" => do_launch(&cfg, &exe_dir),
            "5" => {
                let _ = Command::new("cmd")
                    .args(["/C", "start", "", cfg_path.to_str().unwrap_or("")])
                    .status();
            }
            "0" | "q" | "quit" => return 0,
            _ => println!("unknown command"),
        }
    }
}
