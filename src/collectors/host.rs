//! Host system metrics (CPU, RAM, disk) via `sysinfo` and Linux `/sys/class/hwmon` sensors.

use std::fs;
use std::path::Path;
use sysinfo::{CpuRefreshKind, Disks, MemoryRefreshKind, RefreshKind, System};

#[derive(Debug, Clone, Default)]
pub struct HostMetrics {
    pub cpu_percent: f32,
    pub mem_used_bytes: u64,
    pub mem_total_bytes: u64,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
    pub cpu_temp_c: Option<f32>,
    pub fan_rpm: Option<u32>,
}

pub struct HostCollector {
    sys: System,
    disks: Disks,
    read_hwmon: bool,
}

impl HostCollector {
    pub fn new(read_hwmon: bool) -> Self {
        let mut sys = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything()),
        );
        sys.refresh_cpu_usage();
        let disks = Disks::new_with_refreshed_list();
        Self {
            sys,
            disks,
            read_hwmon,
        }
    }

    pub fn poll(&mut self) -> HostMetrics {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.disks.refresh(true);

        let (disk_used, disk_total) = self
            .disks
            .iter()
            .find(|d| d.mount_point() == Path::new("/"))
            .or_else(|| self.disks.iter().next())
            .map(|d| {
                let total = d.total_space();
                let used = total.saturating_sub(d.available_space());
                (used, total)
            })
            .unwrap_or((0, 0));

        let (cpu_temp_c, fan_rpm) = if self.read_hwmon {
            read_hwmon_sensors(Path::new("/sys/class/hwmon"))
        } else {
            (None, None)
        };

        HostMetrics {
            cpu_percent: self.sys.global_cpu_usage(),
            mem_used_bytes: self.sys.used_memory(),
            mem_total_bytes: self.sys.total_memory(),
            disk_used_bytes: disk_used,
            disk_total_bytes: disk_total,
            cpu_temp_c,
            fan_rpm,
        }
    }
}

/// Dynamically scan `/sys/class/hwmon` for CPU temperature (°C) and fan speed (RPM)
/// without hardcoding device indices.
pub fn read_hwmon_sensors(hwmon_root: &Path) -> (Option<f32>, Option<u32>) {
    let Ok(entries) = fs::read_dir(hwmon_root) else {
        return (None, None);
    };

    const PREFERRED_CPU_SENSORS: &[&str] = &[
        "coretemp",
        "k10temp",
        "zenpower",
        "cpu_thermal",
        "thinkpad",
        "acpitz",
    ];

    let mut preferred_temp: Option<f32> = None;
    let mut fallback_temp: Option<f32> = None;
    let mut fan_rpm: Option<u32> = None;

    for entry in entries.flatten() {
        let dir = entry.path();
        let name = fs::read_to_string(dir.join("name"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();

        let is_preferred = PREFERRED_CPU_SENSORS.iter().any(|p| name.contains(p));

        if let Ok(files) = fs::read_dir(&dir) {
            for f in files.flatten() {
                let fname = f.file_name().to_string_lossy().to_string();
                if fname.starts_with("temp") && fname.ends_with("_input") {
                    if let Some(c) = parse_millidegrees(&f.path()) {
                        if is_preferred && preferred_temp.is_none() {
                            preferred_temp = Some(c);
                        } else if fallback_temp.is_none() {
                            fallback_temp = Some(c);
                        }
                    }
                } else if fname.starts_with("fan") && fname.ends_with("_input") && fan_rpm.is_none()
                {
                    if let Ok(raw) = fs::read_to_string(f.path()) {
                        if let Ok(rpm) = raw.trim().parse::<u32>() {
                            if rpm > 0 {
                                fan_rpm = Some(rpm);
                            }
                        }
                    }
                }
            }
        }
    }

    (preferred_temp.or(fallback_temp), fan_rpm)
}

fn parse_millidegrees(path: &Path) -> Option<f32> {
    let raw = fs::read_to_string(path).ok()?;
    let milli: i64 = raw.trim().parse().ok()?;
    if milli <= 0 || milli > 150_000 {
        return None;
    }
    Some(milli as f32 / 1000.0)
}
