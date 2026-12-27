use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const NO_WINDOW: u32 = 0x08000000;

use eframe::egui;

use crate::config::FileSpec;
use crate::{config, engine, gpu, hf, launch, models, settings};

enum Event {
    Log(String),
    Progress { label: String, cur: u64, total: u64, speed: u64 },
    Done(Result<String, String>),
    Releases(Vec<String>),
    EngineConfirm { tag: String, zip: String, size: u64 },
    HfList {
        repo: String,
        res: Result<Vec<(String, u64)>, String>,
    },
    Stats(Result<serde_json::Value, String>),
}

fn fetch_release_tags() -> Vec<String> {
    let resp = ureq::get("https://api.github.com/repos/sfumato-ai/seppia/releases?per_page=30")
        .set("User-Agent", "seppia-launcher/0.1")
        .timeout(std::time::Duration::from_secs(20))
        .call();
    let Ok(resp) = resp else {
        return Vec::new();
    };
    let Ok(text) = resp.into_string() else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| r["tag_name"].as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|x| x.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn rate(bps: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = MIB * 1024;
    if bps >= GIB {
        format!("{:.1} GiB/s", bps as f64 / GIB as f64)
    } else {
        format!("{:.1} MiB/s", bps as f64 / MIB as f64)
    }
}

/// number from JSON by key (None if missing/not a number)
fn jnum(v: &serde_json::Value, key: &str) -> Option<f64> {
    v.get(key).and_then(|x| x.as_f64())
}

/// string from JSON by key
fn jstr<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(|x| x.as_str())
}

/// bytes -> "N.N GiB"
fn gib(b: f64) -> String {
    format!("{:.1} GiB", b / 1024f64.powi(3))
}

pub fn run() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 700.0])
            .with_min_inner_size([720.0, 480.0])
            .with_title("Sepia Launcher"),
        ..Default::default()
    };
    eframe::run_native(
        "Sepia Launcher",
        opts,
        Box::new(|_cc| {
            Ok::<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>>(Box::new(
                App::new(),
            ))
        }),
    )
}

struct App {
    dir: PathBuf,
    cfg_path: PathBuf,
    cfg: Option<config::Config>,
    gpu_line: String,
    engine_line: String,
    releases: Vec<String>,
    engine_version: Option<String>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    busy: bool,
    logs: Vec<String>,
    progress: Option<(String, u64, u64, u64)>,
    files: Vec<(String, u64, models::ItemState, Kind)>,
    child: Option<Child>,
    // HF file selection
    hf_repo: String,
    hf_list: Vec<(String, u64)>,
    hf_list_repo: String,
    hf_selected: HashSet<String>,
    hf_sizes: HashMap<String, u64>,
    /// checked model files (checkboxes in the table): the serve model is chosen from them
    model_sel: HashSet<String>,
    /// which files have been seen before (to preserve checkmarks on refresh)
    model_seen: HashSet<String>,
    /// selected directory type in the combo box: 0 model, 1 drafter, 2 mmproj
    dir_kind_sel: usize,
    /// type of content downloaded from HF: 0 model, 1 drafter, 2 mmproj
    hf_kind_sel: usize,
    /// download confirmation dialog
    confirm: Option<Confirm>,
    /// engine install confirmation: (tag, archive name, size)
    engine_confirm: Option<(String, String, u64)>,
    // serve settings window
    settings_open: bool,
    settings_vals: Vec<(String, String)>,
    avail_flags: Option<HashSet<String>>,
    // seppia stats window (polls /v1/stats)
    stats_open: bool,
    stats: Option<serde_json::Value>,
    stats_err: Option<String>,
    stats_stop: Option<Arc<AtomicBool>>,
    stats_last: Option<String>,
    log_follow: bool,
    log_seen: usize,
}

impl App {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let mut app = App {
            dir: exe_dir(),
            cfg_path: config::locate(),
            cfg: None,
            gpu_line: String::new(),
            engine_line: String::new(),
            releases: Vec::new(),
            engine_version: Some(engine::DEFAULT_VERSION.to_string()),
            tx,
            rx,
            busy: false,
            logs: Vec::new(),
            progress: None,
            files: Vec::new(),
            child: None,
            hf_repo: "unsloth/Qwen4-35B-A3B-GGUF".to_string(),
            hf_list: Vec::new(),
            hf_list_repo: String::new(),
            hf_selected: HashSet::new(),
            hf_sizes: HashMap::new(),
            model_sel: HashSet::new(),
            model_seen: HashSet::new(),
            dir_kind_sel: 0,
            hf_kind_sel: 0,
            confirm: None,
            engine_confirm: None,
            settings_open: false,
            settings_vals: Vec::new(),
            avail_flags: None,
            stats_open: false,
            stats: None,
            stats_err: None,
            stats_stop: None,
            stats_last: None,
            log_follow: true,
            log_seen: 0,
        };

        let g = gpu::query();
        app.gpu_line = match (&g.name, &g.driver) {
            (Some(name), Some(drv)) => format!(
                "GPU: {name}, driver {drv}, VRAM {} MiB (free {} MiB)",
                g.mem_total_mib.unwrap_or(0),
                g.mem_free_mib.unwrap_or(0)
            ),
            _ => "GPU: nvidia-smi did not respond".to_string(),
        };

        match config::Config::load(&app.cfg_path) {
            Ok(c) => {
                app.cfg = Some(c);
                app.refresh_files();
            }
            Err(e) => app.push_log(format!("config.ini error: {e}")),
        }
        app.refresh_engine();

        // seppia releases list in the background
        let tx2 = app.tx.clone();
        thread::spawn(move || {
            let _ = tx2.send(Event::Releases(fetch_release_tags()));
        });
        app
    }

    fn refresh_engine(&mut self) {
        let exe = self.dir.join("seppia.exe");
        self.engine_line = if exe.is_file() {
            match engine::installed_version(&exe) {
                Some(v) => format!("Engine: seppia {v}"),
                None => "Engine: seppia (version unknown)".to_string(),
            }
        } else {
            "Engine: seppia not installed".to_string()
        };
    }

    fn push_log(&mut self, s: String) {
        self.logs.push(s);
        if self.logs.len() > 800 {
            let excess = self.logs.len() - 800;
            self.logs.drain(..excess);
        }
    }

    fn refresh_files(&mut self) {
        self.files.clear();
        if let Some(cfg) = &self.cfg {
            // expected sizes from config.ini — for known-file status
            let specs: std::collections::HashMap<String, u64> = models::collect(cfg)
                .iter()
                .map(|it| {
                    (
                        it.local
                            .file_name()
                            .map(|x| x.to_string_lossy().to_string())
                            .unwrap_or_default(),
                        it.spec.size,
                    )
                })
                .collect();
            // list — files of the three directories (model/drafter/mmproj), no subdirectories
            let ddir = cfg.drafter_dir();
            let mdir = cfg.mmproj_dir();
            let mut roots: Vec<(std::path::PathBuf, Kind)> =
                vec![(cfg.models_dir.clone(), Kind::Model)];
            if ddir != cfg.models_dir {
                roots.push((ddir.clone(), Kind::Drafter));
            }
            if mdir != cfg.models_dir && mdir != ddir {
                roots.push((mdir.clone(), Kind::Mmproj));
            }
            let mut v: Vec<(String, u64, Kind)> = Vec::new();
            for (root, kind) in &roots {
                let mut files: Vec<(String, u64)> = Vec::new();
                walk_files(root, root, &mut files);
                files.sort();
                for (name, size) in files {
                    let base = name.to_lowercase();
                    let k = if base.starts_with("mmproj") {
                        Kind::Mmproj
                    } else {
                        *kind
                    };
                    v.push((name, size, k));
                }
            }
            v.sort();
            for (name, size, k) in v {
                // sizes are checked only for models; drafter and mmproj are not checked
                let st = if k == Kind::Model {
                    match specs.get(&name) {
                        Some(exp) if *exp == size => models::ItemState::Ok,
                        Some(_) => models::ItemState::SizeMismatch,
                        None => models::ItemState::Foreign,
                    }
                } else {
                    models::ItemState::Foreign
                };
                self.files.push((name, size, st, k));
            }
        }
        // checkbox marks: new files are checked by default, the state of
        // previously known ones is preserved (unchecked stay unchecked)
        let mut next = HashSet::new();
        for (name, _, _, _) in &self.files {
            let known = self.model_seen.contains(name);
            self.model_seen.insert(name.clone());
            if !known || self.model_sel.contains(name) {
                next.insert(name.clone());
            }
        }
        self.model_sel = next;
    }

    fn pump(&mut self, ctx: &egui::Context) {
        let mut got_event = false;
        while let Ok(ev) = self.rx.try_recv() {
            got_event = true;
            match ev {
                Event::Log(s) => self.push_log(s),
                Event::Progress { label, cur, total, speed } => {
                    self.progress = Some((label, cur, total, speed))
                }
                Event::Done(res) => {
                    self.busy = false;
                    self.progress = None;
                    match res {
                        Ok(msg) => self.push_log(msg),
                        Err(e) => self.push_log(format!("ERROR: {e}")),
                    }
                    self.refresh_files();
                    self.refresh_engine();
                }
                Event::Releases(list) => self.releases = list,
                Event::EngineConfirm { tag, zip, size } => {
                    self.busy = false;
                    self.progress = None;
                    self.engine_confirm = Some((tag, zip, size));
                }
                Event::Stats(Ok(v)) => {
                    // do not repaint the window if the data has not changed
                    let key = serde_json::to_string(&v).unwrap_or_default();
                    if self.stats_last.as_deref() != Some(key.as_str()) {
                        self.stats_last = Some(key);
                        self.stats = Some(v);
                        self.stats_err = None;
                    }
                }
                Event::Stats(Err(e)) => {
                    let key = format!("err:{e}");
                    if self.stats_last.as_deref() != Some(key.as_str()) {
                        self.stats_last = Some(key);
                        self.stats = None;
                        self.stats_err = Some(e);
                    }
                }
                Event::HfList { repo, res } => {
                    if repo == self.hf_repo.trim() {
                        match res {
                            Ok(list) => {
                                // show gguf/safetensors/json (case-insensitive)
                                let list: Vec<(String, u64)> = list
                                    .into_iter()
                                    .filter(|(p, _)| {
                                        let l = p.to_lowercase();
                                        l.ends_with(".gguf")
                                            || l.ends_with(".safetensors")
                                            || l.ends_with(".json")
                                    })
                                    .collect();
                                for (p, s) in &list {
                                    self.hf_sizes
                                        .insert(format!("{repo}|{p}"), *s);
                                }
                                self.hf_list = list;
                                self.hf_list_repo = repo;
                            }
                            Err(e) => self.push_log(format!("ERROR listing files: {e}")),
                        }
                    }
                }
            }
        }
        if got_event {
            ctx.request_repaint();
        }
    }

    fn install_engines(&mut self) {
        let tx = self.tx.clone();
        let dir = self.dir.clone();
        let version = self.engine_version.clone();
        self.busy = true;
        self.progress = None;
        thread::spawn(move || {
            let mut log = |s: String| {
                let _ = tx.send(Event::Log(s));
            };
            let exe = dir.join("seppia.exe");
            // already installed — install/verify without confirmation
            if engine::installed(&exe, version.as_deref()) {
                let res = (|| -> Result<String, String> {
                    let seppia = engine::ensure(&dir, &mut log, version.as_deref(), &mut |_, _| {})?;
                    Ok(format!("Engines ready: {}", seppia.display()))
                })();
                let _ = tx.send(Event::Done(res));
                return;
            }
            // download needed — ask for confirmation with the size
            match engine::plan(version.as_deref()) {
                Ok(p) => {
                    let _ = tx.send(Event::EngineConfirm {
                        tag: p.tag,
                        zip: p.zip,
                        size: p.size,
                    });
                }
                Err(e) => {
                    let _ = tx.send(Event::Done(Err(e)));
                }
            }
        });
    }

    /// Download and install seppia.exe after confirmation (version is fixed).
    fn start_engine_install(&mut self, tag: String) {
        let tx = self.tx.clone();
        let dir = self.dir.clone();
        self.busy = true;
        self.progress = None;
        thread::spawn(move || {
            let mut log = |s: String| {
                let _ = tx.send(Event::Log(s));
            };
            let res = (|| -> Result<String, String> {
                let prog_tx = tx.clone();
                let seppia = engine::ensure(
                    &dir,
                    &mut log,
                    Some(&tag),
                    &mut |done, total| {
                        let _ = prog_tx.send(Event::Progress {
                            label: "seppia.exe".into(),
                            cur: done,
                            total,
                            speed: 0,
                        });
                    },
                )?;
                Ok(format!("Engines ready: {}", seppia.display()))
            })();
            let _ = tx.send(Event::Done(res));
        });
    }

    fn download_models(&mut self) {
        let Some(cfg) = self.cfg.clone() else {
            self.push_log("config.ini not loaded".into());
            return;
        };
        let miss = models::missing(&cfg);
        if miss.is_empty() {
            self.push_log("All model files are in place".into());
            return;
        }
        let total: u64 = miss.iter().map(|m| m.spec.size).sum();
        let free = models::win::free_bytes(&cfg.models_dir);
        self.confirm = Some(Confirm {
            items: miss,
            total,
            free,
        });
    }

    fn download_selected(&mut self) {
        let Some(cfg) = self.cfg.clone() else {
            self.push_log("config.ini not loaded".into());
            return;
        };
        if self.hf_selected.is_empty() {
            return;
        }
        let selected: Vec<String> = self.hf_selected.iter().cloned().collect();
        let sizes = self.hf_sizes.clone();
        // download directory: models/<repository name>
        let repo_short = selected
            .iter()
            .next()
            .and_then(|k| k.split_once('|').map(|(r, _)| r.to_string()))
            .map(|r| r.rsplit('/').next().unwrap_or(&r).to_string())
            .unwrap_or_default();
        let target = cfg.models_dir.join(repo_short);
        let items = match hf_items(&target, selected, sizes) {
            Ok(v) => v,
            Err(e) => {
                self.push_log(format!("ERROR: {e}"));
                return;
            }
        };
        let total: u64 = items.iter().map(|i| i.spec.size).sum();
        let free = models::win::free_bytes(&cfg.models_dir);
        self.confirm = Some(Confirm {
            items,
            total,
            free,
        });
    }

    /// Start downloading the prepared files into the models directory.
    fn start_download(&mut self, items: Vec<models::Item>) {
        let Some(cfg) = self.cfg.clone() else {
            return;
        };
        let tx = self.tx.clone();
        self.busy = true;
        self.progress = None;
        thread::spawn(move || {
            let mut log = |s: String| {
                let _ = tx.send(Event::Log(s));
            };
            let prog_tx = tx.clone();
            let res = (|| -> Result<String, String> {
                let n = items.len();
                models::download_all(&cfg, &items, &mut log, &mut |i, d, t, s| {
                    let _ = prog_tx.send(Event::Progress {
                        label: format!("file {i}/{n}"),
                        cur: d,
                        total: t,
                        speed: s,
                    });
                })?;
                Ok(format!("Download complete: {} file(s)", n))
            })();
            let _ = tx.send(Event::Done(res));
        });
    }

    fn load_hf_list(&mut self) {
        let repo = self.hf_repo.trim().to_string();
        if repo.is_empty() {
            return;
        }
        let tx = self.tx.clone();
        let repo_for_event = repo.clone();
        thread::spawn(move || {
            let res = hf::list_files(&repo);
            let _ = tx.send(Event::HfList {
                repo: repo_for_event,
                res,
            });
        });
    }

    fn open_settings(&mut self) {
        // flags supported by the installed seppia version
        if self.avail_flags.is_none() {
            self.avail_flags = Some(settings::available_flags(&self.dir.join("seppia.exe")));
        }
        let Some(cfg) = self.cfg.clone() else {
            self.push_log("config.ini not loaded".into());
            return;
        };
        let mut vals: Vec<(String, String)> = Vec::new();
        for it in settings::ITEMS {
            let v = match it.key {
                "host" => cfg.serve.host.clone(),
                "port" => cfg.serve.port.to_string(),
                "ctx" => cfg.serve.ctx.clone(),
                "kv-quant" => cfg.serve.kv_quant.clone(),
                "drafter" => cfg.serve.drafter.to_string(),
                "vision" => cfg.serve.vision.to_string(),
                "embed-host" => cfg.serve.embed_host.to_string(),
                "vram-budget" => cfg.serve.vram_budget.clone(),
                _ => String::new(),
            };
            vals.push((it.key.to_string(), v));
        }
        for it in settings::ADV_ITEMS {
            let v = cfg
                .serve
                .extra_args
                .iter()
                .find(|(k, _)| k == it.key)
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            vals.push((format!("adv:{}", it.key), v));
        }
        self.settings_vals = vals;
        self.settings_open = true;
    }

    fn save_settings(&mut self) {
        let updates: Vec<(&str, String)> = self
            .settings_vals
            .iter()
            .map(|(k, v)| {
                let key = k.strip_prefix("adv:").unwrap_or(k);
                (key, v.clone())
            })
            .collect();
        if let Err(e) = settings::save_serve(&self.cfg_path, &updates) {
            self.push_log(format!("ERROR saving config.ini: {e}"));
            return;
        }
        match config::Config::load(&self.cfg_path) {
            Ok(c) => self.cfg = Some(c),
            Err(e) => self.push_log(format!("config.ini error: {e}")),
        }
        self.settings_open = false;
        self.push_log("Settings saved to config.ini".into());
    }

    fn open_stats(&mut self) {
        if self.stats_open {
            return;
        }
        let url = match &self.cfg {
            Some(cfg) => {
                let host = if cfg.serve.host.is_empty()
                    || cfg.serve.host == "0.0.0.0"
                    || cfg.serve.host == "::"
                {
                    "127.0.0.1".to_string()
                } else {
                    cfg.serve.host.clone()
                };
                format!("http://{host}:{}/v1/stats", cfg.serve.port)
            }
            None => {
                self.push_log("config.ini not loaded".into());
                return;
            }
        };
        self.stats = None;
        self.stats_err = None;
        self.stats_open = true;
        let stop = Arc::new(AtomicBool::new(false));
        self.stats_stop = Some(stop.clone());
        let tx = self.tx.clone();
        thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let res = (|| -> Result<serde_json::Value, String> {
                    let text = ureq::get(&url)
                        .timeout(Duration::from_millis(800))
                        .call()
                        .map_err(|e| e.to_string())?
                        .into_string()
                        .map_err(|e| e.to_string())?;
                    serde_json::from_str(&text).map_err(|e| e.to_string())
                })();
                let _ = tx.send(Event::Stats(res));
                thread::sleep(Duration::from_millis(1000));
            }
        });
    }

    fn close_stats(&mut self) {
        if let Some(stop) = self.stats_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.stats_open = false;
    }

    /// directory picker (models-dir / drafter-dir / mmproj-dir) via native dialog
    fn pick_dir(&mut self, key: &str) {
        let Some(p) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        if let Err(e) = settings::set_key(&self.cfg_path, "general", key, &p.display().to_string())
        {
            self.push_log(format!("ERROR writing config.ini: {e}"));
            return;
        }
        match config::Config::load(&self.cfg_path) {
            Ok(c) => {
                self.cfg = Some(c);
                self.refresh_files();
                self.push_log(format!("{key} = {}", p.display()));
            }
            Err(e) => self.push_log(format!("config.ini error: {e}")),
        }
    }

    fn start_serve(&mut self) {
        let Some(cfg) = self.cfg.clone() else {
            self.push_log("config.ini not loaded".into());
            return;
        };
        let seppia = self.dir.join("seppia.exe");
        if !seppia.is_file() {
            self.push_log("seppia.exe not found — install the engines first".into());
            return;
        }
        // only files checked via checkboxes are missing
        let miss: Vec<&str> = self
            .files
            .iter()
            .filter(|(n, _, st, _)| {
                self.model_sel.contains(n) && matches!(st, models::ItemState::SizeMismatch)
            })
            .map(|(n, _, _, _)| n.as_str())
            .collect();
        if !miss.is_empty() {
            self.push_log(format!(
                "Missing checked files: {} — download the models first",
                miss.join(", ")
            ));
            return;
        }
        let serve_model = launch::resolve_serve_model_sel(&cfg, &self.model_sel);
        if !serve_model.is_file() {
            self.push_log(format!(
                "Main model file not found: {}",
                serve_model.display()
            ));
            return;
        }

        let args = launch::build_args(&cfg, Some(&self.model_sel));
        self.push_log(format!("Starting: {} {}", seppia.display(), args.join(" ")));
        let mut serve_cmd = Command::new(&seppia);
        serve_cmd
            .args(&args)
            .env(
                "SEPPIA_QCACHE_DIR",
                cfg.base_dir.join("cache").display().to_string(),
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        serve_cmd.creation_flags(NO_WINDOW);
        let spawned = serve_cmd.spawn();

        match spawned {
            Ok(mut child) => {
                let tx = self.tx.clone();
                if let Some(out) = child.stdout.take() {
                    thread::spawn(move || {
                        for line in BufReader::new(out).lines().map_while(|r| r.ok()) {
                            let _ = tx.send(Event::Log(line));
                        }
                    });
                }
                let tx2 = self.tx.clone();
                if let Some(err) = child.stderr.take() {
                    thread::spawn(move || {
                        for line in BufReader::new(err).lines().map_while(|r| r.ok()) {
                            let _ = tx2.send(Event::Log(line));
                        }
                    });
                }
                self.child = Some(child);
                self.push_log("seppia serve started".into());
            }
            Err(e) => self.push_log(format!("Failed to start seppia: {e}")),
        }
    }

    fn stop_serve(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
            self.push_log("seppia serve stopped".into());
        }
    }
}

/// Download confirmation: files, total size, free disk space.
#[derive(Clone)]
struct Confirm {
    items: Vec<models::Item>,
    total: u64,
    free: Option<u64>,
}

/// File kind: model / drafter / mmproj.
#[derive(PartialEq, Eq, Clone, Copy, PartialOrd, Ord)]
enum Kind {
    Model,
    Drafter,
    Mmproj,
}
/// Prepares the file list for download from the HF selection (with shard name unification).
fn hf_items(
    target: &std::path::Path,
    selected: Vec<String>,
    sizes: HashMap<String, u64>,
) -> Result<Vec<models::Item>, String> {
    let mut keys: Vec<&String> = selected.iter().collect();
    keys.sort();
    let mut entries: Vec<(String, String)> = Vec::new();
    for key in keys {
        let (repo, path) = key.split_once('|').ok_or_else(|| format!("key: {key}"))?;
        entries.push((repo.to_string(), path.to_string()));
    }
    let mut names: Vec<String> = entries
        .iter()
        .map(|(_, p)| {
            std::path::Path::new(p)
                .file_name()
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_else(|| p.clone())
        })
        .collect();
    models::normalize_shard_names(&mut names);
    let mut items = Vec::new();
    for ((repo, path), name) in entries.into_iter().zip(names) {
        let size = sizes.get(&format!("{repo}|{path}")).copied().unwrap_or(0);
        items.push(models::Item {
            repo,
            spec: FileSpec {
                subpath: path,
                size,
                sha256: None,
            },
            local: target.join(name),
        });
    }
    Ok(items)
}

/// Collects files of the top-level directory (subdirectories are not traversed).
fn walk_files(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<(String, u64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let Ok(m) = e.metadata() else { continue };
        if !m.is_file() {
            continue;
        }
        let rel = e
            .path()
            .strip_prefix(root)
            .unwrap_or(&e.path())
            .to_string_lossy()
            .to_string();
        out.push((rel, m.len()));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump(ctx);

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Sepia Launcher");
            ui.colored_label(egui::Color32::GRAY, &self.gpu_line);
            ui.colored_label(egui::Color32::GRAY, &self.engine_line);
            ui.separator();

            ui.horizontal(|ui| {
                let free = !self.busy;
                // engine version selection
                let releases = self.releases.clone();
                let selected = match &self.engine_version {
                    None => "Version: latest".to_string(),
                    Some(v) => format!("Version: {v}"),
                };
                egui::ComboBox::from_id_salt("engine_version")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.engine_version, None, "latest (newest)");
                        for r in &releases {
                            ui.selectable_value(&mut self.engine_version, Some(r.clone()), r);
                        }
                    });

                if ui
                    .add_enabled(free, egui::Button::new("Install engines"))
                    .clicked()
                {
                    self.install_engines();
                }
                if ui
                    .add_enabled(free && self.cfg.is_some(), egui::Button::new("Download models"))
                    .clicked()
                {
                    self.download_models();
                }
                if ui.add_enabled(free, egui::Button::new("Refresh")).clicked() {
                    self.refresh_files();
                    self.refresh_engine();
                    self.push_log("Status refreshed".into());
                }
                if self.child.is_some() {
                    if ui.button("Stop server").clicked() {
                        self.stop_serve();
                    }
                } else if ui
                    .add_enabled(free && self.cfg.is_some(), egui::Button::new("Start serve"))
                    .clicked()
                {
                    self.start_serve();
                }
                if ui.button("config.ini").clicked() {
                    let _ = Command::new("cmd")
                        .args(["/C", "start", "", self.cfg_path.to_string_lossy().as_ref()])
                        .spawn();
                }
                ui.horizontal(|ui| {
                    ui.label("Directory:");
                    let mut picked: Option<&'static str> = None;
                    egui::ComboBox::from_id_salt("dir_kind")
                        .selected_text(match self.dir_kind_sel {
                            1 => "drafter",
                            2 => "mmproj",
                            _ => "model",
                        })
                        .show_ui(ui, |ui| {
                            for (i, (label, key)) in [
                                ("model", "models-dir"),
                                ("drafter", "drafter-dir"),
                                ("mmproj", "mmproj-dir"),
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                if ui
                                    .selectable_value(&mut self.dir_kind_sel, i, label)
                                    .clicked()
                                {
                                    picked = Some(key);
                                }
                            }
                        });
                    if let Some(key) = picked {
                        self.pick_dir(key);
                    }
                });
                if ui.button("Settings…").clicked() {
                    self.open_settings();
                }
                if ui.button("Stats").clicked() {
                    self.open_stats();
                }
            });

            ui.separator();

            // progress
            if let Some((label, cur, total, speed)) = &self.progress {
                let frac = if *total > 0 {
                    *cur as f32 / *total as f32
                } else {
                    0.0
                };
                let mut text = format!(
                    "{label}: {} / {}",
                    models::human(*cur),
                    models::human(*total)
                );
                if *speed > 0 {
                    text.push_str(&format!(" — {}", rate(*speed)));
                }
                ui.add(egui::ProgressBar::new(frac).text(text));
            } else if self.busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("working...");
                });
            } else {
                ui.label("Ready");
            }

            ui.separator();

            // model directories
            if let Some(cfg) = &self.cfg {
                ui.colored_label(
                    egui::Color32::GRAY,
                    format!(
                        "Directories — model: {} | drafter: {} | mmproj: {}",
                        cfg.models_dir.display(),
                        cfg.drafter_dir().display(),
                        cfg.mmproj_dir().display()
                    ),
                );
            }

            // file table
            egui::Grid::new("files")
                .num_columns(5)
                .striped(true)
                .spacing([24.0, 4.0])
                .show(ui, |ui| {
                    ui.strong("select");
                    ui.strong("type");
                    ui.strong("file");
                    ui.strong("size");
                    ui.strong("status");
                    ui.end_row();
                    let count = self.files.len();
                    for i in 0..count {
                        let (name, size, st, kind) = self.files[i].clone();
                        let mut checked = self.model_sel.contains(&name);
                        if ui.checkbox(&mut checked, "").changed() {
                            if checked {
                                self.model_sel.insert(name.clone());
                            } else {
                                self.model_sel.remove(&name);
                            }
                        }
                        let (col, txt) = match kind {
                            Kind::Model => (egui::Color32::LIGHT_BLUE, "model"),
                            Kind::Drafter => (egui::Color32::GOLD, "drafter"),
                            Kind::Mmproj => (egui::Color32::from_rgb(190, 110, 220), "mmproj"),
                        };
                        ui.colored_label(col, txt);
                        ui.label(name);
                        ui.label(models::human(size));
                        let (col, txt) = match st {
                            models::ItemState::Ok => (egui::Color32::DARK_GREEN, "OK"),
                            models::ItemState::Missing => (egui::Color32::DARK_RED, "missing"),
                            models::ItemState::SizeMismatch => (egui::Color32::GOLD, "size mismatch"),
                            models::ItemState::Foreign => (egui::Color32::GRAY, "—"),
                        };
                        ui.colored_label(col, txt);
                        ui.end_row();
                    }
                });

            ui.separator();

            // file selection from HF
            ui.horizontal(|ui| {
                ui.label("HF repository:");
                ui.text_edit_singleline(&mut self.hf_repo);
                egui::ComboBox::from_id_salt("hf_kind")
                    .selected_text(match self.hf_kind_sel {
                        1 => "drafter",
                        2 => "mmproj",
                        _ => "model",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.hf_kind_sel, 0, "model");
                        ui.selectable_value(&mut self.hf_kind_sel, 1, "drafter");
                        ui.selectable_value(&mut self.hf_kind_sel, 2, "mmproj");
                    });
                if ui.button("Load list").clicked() {
                    self.load_hf_list();
                }
            });
            ui.colored_label(
                egui::Color32::GRAY,
                "Any quantizations/shards are here. The \"Download models\" button above downloads the default model from config.ini.",
            );
            if !self.hf_list.is_empty() {
                let n_sel = self.hf_selected.len();
                ui.label(format!(
                    "{} — files: {}, selected: {n_sel}",
                    self.hf_list_repo,
                    self.hf_list.len()
                ));
                egui::ScrollArea::vertical()
                    .id_salt("hf_files")
                    .max_height(300.0)
                    .show(ui, |ui| {
                        let repo = self.hf_list_repo.clone();
                        let count = self.hf_list.len();
                        for i in 0..count {
                            let (path, size) = self.hf_list[i].clone();
                            let key = format!("{repo}|{path}");
                            let mut checked = self.hf_selected.contains(&key);
                            if ui
                                .checkbox(
                                    &mut checked,
                                    format!("{path}  ({})", models::human(size)),
                                )
                                .changed()
                            {
                                if checked {
                                    self.hf_selected.insert(key);
                                } else {
                                    self.hf_selected.remove(&key);
                                }
                            }
                        }
                    });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.busy,
                            egui::Button::new(format!("Download selected ({n_sel})")),
                        )
                        .clicked()
                    {
                        self.download_selected();
                    }
                    if ui.button("Clear selection").clicked() {
                        self.hf_selected.clear();
                    }
                });
            }

            ui.separator();

            // log (auto-scroll to the end while "log autoscroll" is on)
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.log_follow, "log autoscroll");
            });
            let follow = self.log_follow && self.logs.len() != self.log_seen;
            egui::ScrollArea::vertical()
                .id_salt("log")
                .max_height(240.0)
                .hscroll(false)
                .show(ui, |ui| {
                    // stretch to the full window width, long lines wrap
                    ui.set_width(ui.available_width());
                    for l in &self.logs {
                        ui.add(
                            egui::Label::new(l.clone())
                                .wrap_mode(egui::TextWrapMode::Wrap),
                        );
                    }
                    if follow {
                        // keep the tail of the log in view (only when new lines were added)
                        let tail = ui.add(egui::Label::new("").selectable(false));
                        tail.scroll_to_me(Some(egui::Align::BOTTOM));
                    }
                });
            self.log_seen = self.logs.len();
        });

        // engine install confirmation window: archive size + version
        if let Some((tag, zip, size)) = self.engine_confirm.clone() {
            let mut go = false;
            let mut cancel = false;
            egui::Window::new("Install engine")
                .collapsible(false)
                .resizable(false)
                .default_width(420.0)
                .show(ctx, |ui| {
                    ui.label(format!("seppia {tag} will be installed"));
                    ui.label(format!("Archive: {zip}"));
                    ui.strong(format!("Download size: {}", models::human(size)));
                    ui.horizontal(|ui| {
                        if ui.button("Download and install").clicked() {
                            go = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if go {
                self.engine_confirm = None;
                self.start_engine_install(tag);
            } else if cancel {
                self.engine_confirm = None;
                self.push_log("engine install cancelled".into());
            }
        }

        // download confirmation window: size, free space, file list
        if let Some(dlg) = self.confirm.clone() {
            let mut go = false;
            let mut cancel = false;
            let enough = dlg.free.map(|f| f >= dlg.total).unwrap_or(true);
            egui::Window::new("Confirm download")
                .collapsible(false)
                .resizable(false)
                .default_width(460.0)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("confirm_files")
                        .max_height(260.0)
                        .show(ui, |ui| {
                            for it in &dlg.items {
                                let name = it
                                    .local
                                    .file_name()
                                    .map(|x| x.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                ui.label(format!("{name} — {}", models::human(it.spec.size)));
                            }
                        });
                    ui.separator();
                    ui.strong(format!("Total to download: {}", models::human(dlg.total)));
                    if let Some(f) = dlg.free {
                        ui.colored_label(
                            egui::Color32::GRAY,
                            format!("Free disk space: {}", models::human(f)),
                        );
                    }
                    if !enough {
                        ui.colored_label(
                            egui::Color32::DARK_RED,
                            "Not enough disk space — free up some space",
                        );
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(enough, egui::Button::new("Download"))
                            .clicked()
                        {
                            go = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if go {
                self.confirm = None;
                // download directory → corresponding config.ini key
                if let Some(p) = dlg
                    .items
                    .first()
                    .map(|i| i.local.parent().map(|x| x.to_path_buf()).unwrap_or_else(|| i.local.clone()))
                {
                    let key = match self.hf_kind_sel {
                        1 => "drafter-dir",
                        2 => "mmproj-dir",
                        _ => "models-dir",
                    };
                    if settings::set_key(&self.cfg_path, "general", key, &p.display().to_string()).is_ok() {
                        if let Ok(c) = config::Config::load(&self.cfg_path) {
                            self.cfg = Some(c);
                        }
                    }
                }
                self.start_download(dlg.items);
            }
            if cancel {
                self.confirm = None;
            }
        }

        // serve settings window (only parameters supported by the seppia version)
        if self.settings_open {
            let mut close = false;
            let mut save = false;
            let mut open = self.settings_open;
            let avail = self.avail_flags.clone().unwrap_or_default();
            egui::Window::new("Serve settings")
                .open(&mut open)
                .resizable(false)
                .default_width(560.0)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(600.0)
                        .show(ui, |ui| {
                            if avail.is_empty() {
                                ui.colored_label(
                                    egui::Color32::GOLD,
                                    "seppia.exe not found — showing all parameters without version filtering",
                                );
                            }
                            for (idx, it) in settings::ITEMS.iter().enumerate() {
                                if !avail.is_empty() && !avail.contains(it.flag) {
                                    continue; // this seppia version does not support this parameter
                                }
                                let Some((_, val)) = self.settings_vals.get_mut(idx) else {
                                    continue;
                                };
                                ui.group(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.strong(it.label);
                                        ui.add_space(8.0);
                                        if it.is_bool {
                                            let mut b = val == "true";
                                            if ui.checkbox(&mut b, "").changed() {
                                                *val = b.to_string();
                                            }
                                        } else {
                                            ui.add(
                                                egui::TextEdit::singleline(val)
                                                    .desired_width(220.0),
                                            );
                                        }
                                    });
                                    ui.colored_label(egui::Color32::GRAY, it.desc);
                                });
                            }

                            // — advanced —
                            ui.add_space(6.0);
                            ui.separator();
                            ui.strong("Advanced");
                            ui.colored_label(
                                egui::Color32::GRAY,
                                "other seppia serve parameters; only those supported by the version are applied",
                            );
                            let base = settings::ITEMS.len();
                            for (i, it) in settings::ADV_ITEMS.iter().enumerate() {
                                let flag = format!("--{}", it.key);
                                if !avail.is_empty() && !avail.contains(&flag) {
                                    continue;
                                }
                                let slot = base + i;
                                let Some((_, val)) = self.settings_vals.get_mut(slot) else {
                                    continue;
                                };
                                ui.group(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.strong(it.label);
                                        ui.add_space(8.0);
                                        if it.is_bool {
                                            let mut b = val == "true";
                                            if ui.checkbox(&mut b, "").changed() {
                                                *val = b.to_string();
                                            }
                                        } else {
                                            ui.add(
                                                egui::TextEdit::singleline(val)
                                                    .desired_width(220.0),
                                            );
                                        }
                                    });
                                    ui.colored_label(egui::Color32::GRAY, it.desc);
                                });
                            }
                        });
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            save = true;
                        }
                        if ui.button("Close without saving").clicked() {
                            close = true;
                        }
                    });
                });
            self.settings_open = open;
            if save {
                self.save_settings();
            }
            if close {
                self.settings_open = false;
            }
        }

        // seppia stats window (polls /v1/stats once per second)
        if self.stats_open {
            let mut open = true;
            let mut do_close = false;
            egui::Window::new("seppia stats")
                .open(&mut open)
                .default_size([480.0, 560.0])
                // fixed size: the window must not jump when the content changes
                .min_size([480.0, 560.0])
                .max_size([480.0, 560.0])
                .show(ctx, |ui| {
                    match &self.stats {
                        Some(v) => {
                            let dash = "—";
                            let d = || dash.to_string();
                            let g = v.get("gpu").cloned().unwrap_or(serde_json::Value::Null);
                            let kv = v.get("kv").cloned().unwrap_or(serde_json::Value::Null);
                            let sys = v.get("system").cloned().unwrap_or(serde_json::Value::Null);
                            let lr = v.get("last_request").cloned().unwrap_or(serde_json::Value::Null);
                            let q = v.get("queue").cloned().unwrap_or(serde_json::Value::Null);
                            let park = v.get("parking").cloned().unwrap_or(serde_json::Value::Null);

                            ui.strong(jstr(v, "model").unwrap_or(dash).to_string());
                            ui.colored_label(
                                egui::Color32::GRAY,
                                jstr(&g, "name").unwrap_or(dash).to_string(),
                            );
                            ui.separator();

                            let ktok = |n: f64| format!("{:.0}k", n / 1000.0);
                            let row = |ui: &mut egui::Ui, name: &str, val: String| {
                                ui.label(name);
                                ui.label(val);
                                ui.end_row();
                            };
                            egui::Grid::new("stats_grid")
                                .num_columns(2)
                                .spacing([16.0, 4.0])
                                .show(ui, |ui| {
                                    // decode speed
                                    row(
                                        ui,
                                        "Decode",
                                        jnum(&lr, "decode_tok_s")
                                            .map(|s| format!("{s:.1} tok/s"))
                                            .unwrap_or_else(d),
                                    );
                                    row(
                                        ui,
                                        "Tokens",
                                        jnum(&lr, "generated_tokens")
                                            .map(|t| format!("{t:.0}"))
                                            .unwrap_or_else(d),
                                    );
                                    row(
                                        ui,
                                        "TTFT",
                                        jnum(&lr, "ttft_s").map(|s| format!("{s:.2} s")).unwrap_or_else(d),
                                    );
                                    row(
                                        ui,
                                        "Elapsed",
                                        match (jnum(&lr, "ttft_s"), jnum(&lr, "decode_s")) {
                                            (Some(a), Some(b)) => format!("{:.2} s", a + b),
                                            _ => d(),
                                        },
                                    );
                                    row(
                                        ui,
                                        "Accept",
                                        jnum(&lr, "spec_tokens_per_round")
                                            .map(|x| format!("{x:.1}×"))
                                            .unwrap_or_else(d),
                                    );
                                    // GPU
                                    row(
                                        ui,
                                        "GPU",
                                        jnum(&g, "util_pct").map(|u| format!("{u:.0}%")).unwrap_or_else(d),
                                    );
                                    row(
                                        ui,
                                        "VRAM",
                                        match (jnum(&g, "vram_used_bytes"), jnum(&g, "vram_total_bytes")) {
                                            (Some(u), Some(t)) => format!("{} / {}", gib(u), gib(t)),
                                            _ => d(),
                                        },
                                    );
                                    row(
                                        ui,
                                        "Power",
                                        match (jnum(&g, "power_w"), jnum(&g, "power_limit_w")) {
                                            (Some(p), Some(l)) => format!("{p:.0} / {l:.0} W"),
                                            _ => d(),
                                        },
                                    );
                                    row(
                                        ui,
                                        "Temp",
                                        jnum(&g, "temp_c").map(|t| format!("{t:.0}°C")).unwrap_or_else(d),
                                    );
                                    // KV and engine
                                    row(
                                        ui,
                                        "KV",
                                        match (jnum(&kv, "used_tokens"), jnum(&kv, "max_tokens")) {
                                            (Some(u), Some(m)) => format!("{} / {}", ktok(u), ktok(m)),
                                            _ => d(),
                                        },
                                    );
                                    if let Some(f) = jstr(&kv, "format") {
                                        row(ui, "KV format", f.to_string());
                                    }
                                    let prec = jstr(v, "precision").or_else(|| jstr(v, "dense"));
                                    if let Some(p) = prec {
                                        row(ui, "Engine", p.to_string());
                                    }
                                    row(
                                        ui,
                                        "Prefill",
                                        jnum(&lr, "prefill_tok_s")
                                            .map(|s| format!("{s:.0} tok/s"))
                                            .unwrap_or_else(d),
                                    );
                                    let dk = v.get("drafter").and_then(|x| x.get("kind")).and_then(|k| k.as_str());
                                    if let Some(k) = dk {
                                        let per = jnum(&lr, "spec_tokens_per_round")
                                            .map(|x| format!("{k} · {x:.2}/rnd"))
                                            .unwrap_or_else(|| k.to_string());
                                        row(ui, "Spec", per);
                                    }
                                    if let Some(r) = jstr(&lr, "reuse") {
                                        let n = jnum(&lr, "reused_tokens")
                                            .map(|x| format!(" ({})", ktok(x)))
                                            .unwrap_or_default();
                                        row(ui, "Reuse", format!("{r}{n}"));
                                    }
                                    {
                                        let mut parts: Vec<String> = Vec::new();
                                        if let Some(h) = park.get("host") {
                                            if let (Some(sl), Some(b)) = (
                                                h.get("slots_used").and_then(|x| x.as_f64()),
                                                h.get("used_bytes").and_then(|x| x.as_f64()),
                                            ) {
                                                parts.push(format!("{} ({})", sl as u32, gib(b)));
                                            }
                                        }
                                        if let Some(dsk) = park.get("disk") {
                                            if let Some(sl) = dsk.get("slots_used").and_then(|x| x.as_f64()) {
                                                parts.push(format!("disk {}", sl as u32));
                                            }
                                        }
                                        if !parts.is_empty() {
                                            row(ui, "Park", parts.join(" · "));
                                        }
                                    }
                                    row(
                                        ui,
                                        "Vision",
                                        if v.get("has_vision").and_then(|x| x.as_bool()) == Some(true) {
                                            "on".to_string()
                                        } else {
                                            "off".to_string()
                                        },
                                    );
                                    // queue and system
                                    row(
                                        ui,
                                        "Queue",
                                        format!(
                                            "{} run · {} wait",
                                            jnum(&q, "running").unwrap_or(0.0) as u32,
                                            jnum(&q, "waiting").unwrap_or(0.0) as u32
                                        ),
                                    );
                                    row(
                                        ui,
                                        "CPU",
                                        jnum(&sys, "cpu_pct").map(|c| format!("{c:.0}%")).unwrap_or_else(d),
                                    );
                                    row(
                                        ui,
                                        "RAM",
                                        match (jnum(&sys, "ram_used_bytes"), jnum(&sys, "ram_total_bytes")) {
                                            (Some(u), Some(t)) => format!("{} / {}", gib(u), gib(t)),
                                            _ => d(),
                                        },
                                    );
                                    if jnum(&sys, "swap_total_bytes").unwrap_or(0.0) > 0.0 {
                                        row(
                                            ui,
                                            "Swap",
                                            match (jnum(&sys, "swap_used_bytes"), jnum(&sys, "swap_total_bytes")) {
                                                (Some(u), Some(t)) => format!("{} / {}", gib(u), gib(t)),
                                                _ => d(),
                                            },
                                        );
                                    }
                                });

                            ui.separator();
                            egui::CollapsingHeader::new("JSON")
                                .default_open(false)
                                .show(ui, |ui| {
                                    egui::ScrollArea::vertical()
                                        .id_salt("stats_json")
                                        .max_height(260.0)
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(
                                                        serde_json::to_string_pretty(v)
                                                            .unwrap_or_default(),
                                                    )
                                                    .monospace(),
                                                )
                                                .wrap(),
                                            );
                                        });
                                });
                        }
                        None => {
                            let msg = self
                                .stats_err
                                .clone()
                                .unwrap_or_else(|| "waiting for server response...".into());
                            ui.colored_label(egui::Color32::GOLD, format!("server not responding: {msg}"));
                            ui.colored_label(
                                egui::Color32::GRAY,
                                "make sure seppia serve is running (the \"Start serve\" button)",
                            );
                        }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Close").clicked() {
                            do_close = true;
                        }
                    });
                });
            if !open || do_close {
                self.close_stats();
            }
        }
    }
}
