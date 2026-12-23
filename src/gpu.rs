use std::process::Command;

pub struct GpuInfo {
    pub driver: Option<String>,
    pub name: Option<String>,
    pub mem_total_mib: Option<u64>,
    pub mem_free_mib: Option<u64>,
}

pub fn query() -> GpuInfo {
    let mut info = GpuInfo {
        driver: None,
        name: None,
        mem_total_mib: None,
        mem_free_mib: None,
    };
    let Ok(out) = Command::new("nvidia-smi")
        .args([
            "--query-gpu=driver_version,name,memory.total,memory.free",
            "--format=csv,noheader,nounits",
        ])
        .output()
    else {
        return info;
    };
    if !out.status.success() {
        return info;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let Some(line) = text.lines().next() else {
        return info;
    };
    let f: Vec<&str> = line.split(',').map(|x| x.trim()).collect();
    if f.len() >= 4 {
        info.driver = Some(f[0].to_string());
        info.name = Some(f[1].to_string());
        info.mem_total_mib = f[2].parse().ok();
        info.mem_free_mib = f[3].parse().ok();
    }
    info
}

/// cu134 при драйвере >= 580, иначе cu128
pub fn cuda_variant(gpu: &GpuInfo) -> &'static str {
    if let Some(drv) = &gpu.driver {
        if let Some(major) = drv.split('.').next().and_then(|x| x.parse::<u32>().ok()) {
            return if major >= 580 { "cu134" } else { "cu128" };
        }
    }
    "cu128"
}
