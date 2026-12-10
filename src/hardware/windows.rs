use std::process::Command;

use super::HardwareInfo;

pub(super) fn detect() -> HardwareInfo {
    let video = powershell(
        "Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name }"
    );

    HardwareInfo {
        operating_system: format!(
            "Windows {}",
            powershell("(Get-CimInstance Win32_OperatingSystem).Caption")
                .unwrap_or_else(|| "unknown edition".to_string())
        ),
        device_model: powershell("(Get-CimInstance Win32_ComputerSystem).Model"),
        cpu_model: powershell(
            "(Get-CimInstance Win32_Processor | Select-Object -First 1 -ExpandProperty Name)"
        ),
        soc_model: None,
        android_version: None,
        architecture: std::env::consts::ARCH.to_string(),
        logical_cores: std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(1),
        // A portable CPU usage sampler is not implemented for Windows yet.
        cpu_usage_percent: None,
        cpu_clusters: Vec::new(),
        total_ram_mb: memory_kb("TotalVisibleMemorySize"),
        available_ram_mb: memory_kb("FreePhysicalMemory"),
        gpu_model: video,
        gpu_egl: None,
        gpu_vulkan: None,
    }
}

fn powershell(script: &str) -> Option<String> {
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if value.is_empty() { None } else { Some(value) }
}

fn memory_kb(property: &str) -> Option<u64> {
    let script = format!(
        "(Get-CimInstance Win32_OperatingSystem).{property}"
    );
    powershell(&script)?.parse::<u64>().ok().map(|kb| kb / 1024)
}
