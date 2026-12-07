//! Local and remote system metrics.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Phase 0 spike (issue #3): read local CPU and memory with `sysinfo`. Values
//! that are not available are reported as `None` rather than invented (plan §4.7).

use sysinfo::{System, MINIMUM_CPU_UPDATE_INTERVAL};

pub mod docker;
pub mod local;
pub mod remote;

pub use docker::{docker_available, docker_path, parse_ps, ps_command, Container};
pub use local::{
    collect_local, format_bytes, sort_processes, CpuMetrics, DiskMetrics, LocalReport,
    MemoryMetrics, NetMetrics, ProcessInfo, ProcessSort, SystemLoad, Temperature,
};
pub use remote::{collector_command, parse, RemoteOs, RemoteSample};

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-monitor";

/// A point-in-time snapshot of local system resources. Memory is in bytes.
#[derive(Debug, Clone)]
pub struct MetricsSnapshot {
    /// Global CPU usage as a percentage (0-100), or `None` if unavailable.
    pub cpu_usage_percent: Option<f32>,
    /// Total physical memory in bytes.
    pub mem_total_bytes: u64,
    /// Used physical memory in bytes.
    pub mem_used_bytes: u64,
    /// Available physical memory in bytes.
    pub mem_available_bytes: u64,
}

/// Read a snapshot of local CPU and memory usage.
///
/// CPU usage needs two samples spaced by at least
/// [`MINIMUM_CPU_UPDATE_INTERVAL`], so this call blocks for that interval.
pub fn local_snapshot() -> MetricsSnapshot {
    let mut sys = System::new();
    sys.refresh_memory();

    sys.refresh_cpu_usage();
    std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
    sys.refresh_cpu_usage();

    let cpu = sys.global_cpu_usage();
    let cpu_usage_percent = if cpu.is_finite() { Some(cpu) } else { None };

    MetricsSnapshot {
        cpu_usage_percent,
        mem_total_bytes: sys.total_memory(),
        mem_used_bytes: sys.used_memory(),
        mem_available_bytes: sys.available_memory(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-monitor");
    }

    #[test]
    fn reads_plausible_memory() {
        let snap = local_snapshot();
        assert!(snap.mem_total_bytes > 0, "total memory should be positive");
        assert!(
            snap.mem_used_bytes <= snap.mem_total_bytes,
            "used memory cannot exceed total"
        );
        if let Some(cpu) = snap.cpu_usage_percent {
            assert!((0.0..=100.0).contains(&cpu), "cpu% out of range: {cpu}");
        }
    }
}
