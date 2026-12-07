//! Full local system monitor (plan §4.7, §8).
//!
//! Extends the Phase 0 CPU/memory spike to the whole picture: per-core CPU,
//! memory and swap, disks, network traffic, a sortable process list, uptime and
//! load, and temperatures when the hardware exposes them. `sysinfo` is the
//! source, with per-field honesty: a value the platform does not expose is
//! `None` ("no disponible"), never a fabricated zero.
//!
//! Collecting touches real hardware, so [`collect_local`] is exercised for
//! plausibility rather than exact values; the pure transforms (process sorting,
//! portable load average, byte formatting) are unit-tested deterministically.

use sysinfo::{
    Components, Disks, Networks, ProcessesToUpdate, System, MINIMUM_CPU_UPDATE_INTERVAL,
};

/// CPU usage: the global percentage and one entry per logical core.
#[derive(Debug, Clone, PartialEq)]
pub struct CpuMetrics {
    pub global_percent: Option<f32>,
    pub per_core_percent: Vec<f32>,
}

/// Memory and swap, in bytes. Physical totals are always available; swap may be
/// absent on a system without any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryMetrics {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
}

/// One mounted disk/partition, sizes in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskMetrics {
    pub name: String,
    pub mount_point: String,
    pub file_system: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub removable: bool,
}

impl DiskMetrics {
    pub fn used_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.available_bytes)
    }
}

/// Traffic for one network interface since boot, in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetMetrics {
    pub interface: String,
    pub total_received_bytes: u64,
    pub total_transmitted_bytes: u64,
}

/// One process in the list.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    /// Owning user when resolvable, else `None`.
    pub user: Option<String>,
    pub cpu_percent: f32,
    pub memory_bytes: u64,
}

/// Uptime and load average. Load is `None` where the platform does not provide
/// it (e.g. Windows), rather than a misleading zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SystemLoad {
    pub uptime_secs: u64,
    pub load_one: Option<f64>,
    pub load_five: Option<f64>,
    pub load_fifteen: Option<f64>,
}

/// A temperature sensor reading in Celsius, if the component exposes one.
#[derive(Debug, Clone, PartialEq)]
pub struct Temperature {
    pub label: String,
    pub celsius: Option<f32>,
}

/// A full snapshot of local system resources.
#[derive(Debug, Clone)]
pub struct LocalReport {
    pub cpu: CpuMetrics,
    pub memory: MemoryMetrics,
    pub disks: Vec<DiskMetrics>,
    pub networks: Vec<NetMetrics>,
    pub processes: Vec<ProcessInfo>,
    pub load: SystemLoad,
    pub temperatures: Vec<Temperature>,
}

/// How to sort the process list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessSort {
    Cpu,
    Memory,
}

/// Sort `processes` in place, highest first, by the chosen key. Ties break by
/// pid for a stable, predictable order.
pub fn sort_processes(processes: &mut [ProcessInfo], by: ProcessSort) {
    match by {
        ProcessSort::Cpu => processes.sort_by(|a, b| {
            b.cpu_percent
                .partial_cmp(&a.cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.pid.cmp(&b.pid))
        }),
        ProcessSort::Memory => {
            processes.sort_by(|a, b| b.memory_bytes.cmp(&a.memory_bytes).then(a.pid.cmp(&b.pid)))
        }
    }
}

/// The platform's load average, or `None` where it is not meaningful. sysinfo
/// reports zeros on Windows, which would read as "idle"; we report `None`
/// there instead so the UI can show "no disponible".
fn portable_load_average() -> (Option<f64>, Option<f64>, Option<f64>) {
    if cfg!(target_os = "windows") {
        (None, None, None)
    } else {
        let avg = System::load_average();
        (Some(avg.one), Some(avg.five), Some(avg.fifteen))
    }
}

/// Format a byte count as a human-readable string (KiB/MiB/GiB/…).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Collect a full local snapshot. Blocks for one CPU sampling interval so CPU
/// percentages are meaningful.
pub fn collect_local() -> LocalReport {
    let mut sys = System::new();

    // CPU needs two samples spaced by the minimum interval.
    sys.refresh_cpu_all();
    std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
    sys.refresh_cpu_all();
    sys.refresh_memory();
    sys.refresh_processes(ProcessesToUpdate::All, true);

    let global = sys.global_cpu_usage();
    let cpu = CpuMetrics {
        global_percent: global.is_finite().then_some(global),
        per_core_percent: sys.cpus().iter().map(|c| c.cpu_usage()).collect(),
    };

    let memory = MemoryMetrics {
        total_bytes: sys.total_memory(),
        used_bytes: sys.used_memory(),
        available_bytes: sys.available_memory(),
        swap_total_bytes: sys.total_swap(),
        swap_used_bytes: sys.used_swap(),
    };

    let disks = Disks::new_with_refreshed_list()
        .iter()
        .map(|d| DiskMetrics {
            name: d.name().to_string_lossy().into_owned(),
            mount_point: d.mount_point().to_string_lossy().into_owned(),
            file_system: d.file_system().to_string_lossy().into_owned(),
            total_bytes: d.total_space(),
            available_bytes: d.available_space(),
            removable: d.is_removable(),
        })
        .collect();

    let networks = Networks::new_with_refreshed_list()
        .iter()
        .map(|(name, data)| NetMetrics {
            interface: name.clone(),
            total_received_bytes: data.total_received(),
            total_transmitted_bytes: data.total_transmitted(),
        })
        .collect();

    let users = sysinfo::Users::new_with_refreshed_list();
    let processes = sys
        .processes()
        .values()
        .map(|p| ProcessInfo {
            pid: p.pid().as_u32(),
            name: p.name().to_string_lossy().into_owned(),
            user: p
                .user_id()
                .and_then(|uid| users.get_user_by_id(uid))
                .map(|u| u.name().to_owned()),
            cpu_percent: p.cpu_usage(),
            memory_bytes: p.memory(),
        })
        .collect();

    let (load_one, load_five, load_fifteen) = portable_load_average();
    let load = SystemLoad {
        uptime_secs: System::uptime(),
        load_one,
        load_five,
        load_fifteen,
    };

    let temperatures = Components::new_with_refreshed_list()
        .iter()
        .map(|c| Temperature {
            label: c.label().to_owned(),
            celsius: c.temperature(),
        })
        .collect();

    LocalReport {
        cpu,
        memory,
        disks,
        networks,
        processes,
        load,
        temperatures,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, cpu: f32, mem: u64) -> ProcessInfo {
        ProcessInfo {
            pid,
            name: format!("p{pid}"),
            user: None,
            cpu_percent: cpu,
            memory_bytes: mem,
        }
    }

    #[test]
    fn sort_by_cpu_desc_with_pid_tiebreak() {
        let mut ps = vec![proc(1, 10.0, 100), proc(2, 50.0, 100), proc(3, 50.0, 100)];
        sort_processes(&mut ps, ProcessSort::Cpu);
        assert_eq!(ps.iter().map(|p| p.pid).collect::<Vec<_>>(), vec![2, 3, 1]);
    }

    #[test]
    fn sort_by_memory_desc() {
        let mut ps = vec![proc(1, 0.0, 300), proc(2, 0.0, 900), proc(3, 0.0, 50)];
        sort_processes(&mut ps, ProcessSort::Memory);
        assert_eq!(ps.iter().map(|p| p.pid).collect::<Vec<_>>(), vec![2, 1, 3]);
    }

    #[test]
    fn load_average_is_none_on_windows_some_elsewhere() {
        let (one, _, _) = portable_load_average();
        if cfg!(target_os = "windows") {
            assert!(one.is_none());
        } else {
            assert!(one.is_some());
        }
    }

    #[test]
    fn byte_formatting() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(1024 * 1024 * 3), "3.0 MiB");
    }

    #[test]
    fn disk_used_is_total_minus_available() {
        let d = DiskMetrics {
            name: "d".into(),
            mount_point: "/".into(),
            file_system: "ext4".into(),
            total_bytes: 1000,
            available_bytes: 300,
            removable: false,
        };
        assert_eq!(d.used_bytes(), 700);
    }

    // Plausibility only — real hardware, so no exact values. Disks/networks may
    // legitimately be empty in a container, so they are not asserted non-empty.
    #[test]
    fn collect_is_plausible() {
        let r = collect_local();
        assert!(r.memory.total_bytes > 0, "total memory should be positive");
        assert!(r.memory.used_bytes <= r.memory.total_bytes);
        if let Some(cpu) = r.cpu.global_percent {
            assert!((0.0..=100.0).contains(&cpu), "cpu% out of range: {cpu}");
        }
        assert!(
            !r.processes.is_empty(),
            "there is always at least this process"
        );
    }
}
