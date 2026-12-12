#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
mod windows;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuCluster {
    pub cluster_id: u32,
    pub core_count: usize,
    pub max_frequency_khz: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareInfo {
    // Defaults keep older workers/registrations deserializable when new
    // fields are added; the scheduler already treats 0 cores / unknown
    // strings defensively.
    #[serde(default)]
    pub operating_system: String,
    #[serde(default)]
    pub device_model: Option<String>,
    #[serde(default)]
    pub cpu_model: Option<String>,
    #[serde(default)]
    pub soc_model: Option<String>,
    #[serde(default)]
    pub android_version: Option<String>,
    #[serde(default)]
    pub architecture: String,
    #[serde(default)]
    pub logical_cores: usize,
    #[serde(default)]
    pub cpu_usage_percent: Option<f32>,
    #[serde(default)]
    pub cpu_clusters: Vec<CpuCluster>,
    #[serde(default)]
    pub total_ram_mb: Option<u64>,
    #[serde(default)]
    pub available_ram_mb: Option<u64>,
    #[serde(default)]
    pub gpu_model: Option<String>,
    #[serde(default)]
    pub gpu_egl: Option<String>,
    #[serde(default)]
    pub gpu_vulkan: Option<String>,
}

pub fn detect_hardware() -> HardwareInfo {
    #[cfg(target_os = "android")]
    { return android::detect(); }
    #[cfg(target_os = "linux")]
    { return linux::detect(); }
    #[cfg(target_os = "windows")]
    { return windows::detect(); }

    #[cfg(not(any(target_os = "android", target_os = "linux", target_os = "windows")))]
    {
        HardwareInfo {
            operating_system: std::env::consts::OS.to_string(),
            device_model: None,
            cpu_model: None,
            soc_model: None,
            android_version: None,
            architecture: std::env::consts::ARCH.to_string(),
            logical_cores: std::thread::available_parallelism().map(|count| count.get()).unwrap_or(1),
            cpu_usage_percent: None,
            cpu_clusters: Vec::new(),
            total_ram_mb: None,
            available_ram_mb: None,
            gpu_model: None,
            gpu_egl: None,
            gpu_vulkan: None,
        }
    }
}

/// Estimate aggregate CPU utilization from Linux /proc/stat counters.
#[cfg(any(target_os = "android", target_os = "linux"))]
pub fn detect_cpu_usage_percent() -> Option<f32> {
    fn sample() -> Option<(u64, u64)> {
        let contents = std::fs::read_to_string("/proc/stat").ok()?;
        let line = contents.lines().find(|line| line.starts_with("cpu "))?;
        let values: Vec<u64> = line.split_whitespace().skip(1)
            .map(str::parse::<u64>).collect::<Result<_, _>>().ok()?;
        if values.len() < 4 { return None; }
        let idle = values[3].saturating_add(*values.get(4).unwrap_or(&0));
        let total = values.iter().copied().fold(0_u64, u64::saturating_add);
        Some((total, idle))
    }
    let (total_before, idle_before) = sample()?;
    std::thread::sleep(std::time::Duration::from_millis(100));
    let (total_after, idle_after) = sample()?;
    let total_delta = total_after.saturating_sub(total_before);
    let idle_delta = idle_after.saturating_sub(idle_before);
    if total_delta == 0 { return None; }
    Some((total_delta.saturating_sub(idle_delta) as f64 / total_delta as f64 * 100.0) as f32)
}

#[cfg(not(any(target_os = "android", target_os = "linux")))]
pub fn detect_cpu_usage_percent() -> Option<f32> { None }
