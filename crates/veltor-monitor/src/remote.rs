//! Remote metrics via a temporary, read-only collector (plan §4.7).
//!
//! VELTOR installs nothing on the server. For each refresh it runs one
//! **read-only** shell command over the existing SSH session (see
//! `veltor_ssh::Session::exec`) and parses the output here. Because the metrics
//! come from one-shot commands, there is no daemon to leave behind: when the
//! session ends, nothing remains running.
//!
//! The command and parser are chosen per operating system
//! ([`collector_command`] / [`parse`]). Output is validated field-by-field;
//! anything missing or unparseable is reported as `None` (shown as
//! "no disponible") rather than invented.

/// The remote operating system, which selects the collector and parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteOs {
    Linux,
    MacOs,
    Windows,
}

/// A parsed remote metrics sample. Memory is in kibibytes. Every field is
/// optional: a missing or invalid value is `None`, never a guess.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RemoteSample {
    pub cpu_percent: Option<f32>,
    pub mem_total_kb: Option<u64>,
    pub mem_used_kb: Option<u64>,
}

impl RemoteSample {
    /// Used memory as a percentage of total, if both are known.
    pub fn mem_used_percent(&self) -> Option<f32> {
        match (self.mem_used_kb, self.mem_total_kb) {
            (Some(used), Some(total)) if total > 0 => Some(used as f32 / total as f32 * 100.0),
            _ => None,
        }
    }
}

/// Render an optional value for display, or `"no disponible"` when absent.
pub fn display_or_unavailable<T: std::fmt::Display>(value: Option<T>) -> String {
    match value {
        Some(v) => v.to_string(),
        None => "no disponible".to_owned(),
    }
}

/// The one-shot, read-only command that collects metrics on `os`. The output is
/// consumed by [`parse`]. These commands only read (`cat`/`sysctl`/CIM queries);
/// they install nothing and leave nothing running.
pub fn collector_command(os: RemoteOs) -> &'static str {
    match os {
        // Memory from /proc/meminfo; CPU from two /proc/stat samples 0.3s apart.
        RemoteOs::Linux => {
            "echo __MEM__; cat /proc/meminfo; \
             echo __CPU1__; head -n1 /proc/stat; sleep 0.3; \
             echo __CPU2__; head -n1 /proc/stat"
        }
        // Total from hw.memsize, free pages from vm_stat, CPU idle from top.
        RemoteOs::MacOs => {
            "echo __MEM__; sysctl -n hw.memsize; \
             echo __VM__; vm_stat; \
             echo __CPU__; top -l 1 -n 0"
        }
        // CIM (read-only). Values as KEY=VALUE lines for a simple parser.
        RemoteOs::Windows => {
            "powershell -NoProfile -Command \"\
             $os=Get-CimInstance Win32_OperatingSystem; \
             $cpu=(Get-CimInstance Win32_Processor | Measure-Object -Property LoadPercentage -Average).Average; \
             Write-Output ('MEM_TOTAL_KB=' + $os.TotalVisibleMemorySize); \
             Write-Output ('MEM_FREE_KB=' + $os.FreePhysicalMemory); \
             Write-Output ('CPU_PCT=' + $cpu)\""
        }
    }
}

/// Parse collector output for `os` into a [`RemoteSample`].
pub fn parse(os: RemoteOs, output: &str) -> RemoteSample {
    match os {
        RemoteOs::Linux => parse_linux(output),
        RemoteOs::MacOs => parse_macos(output),
        RemoteOs::Windows => parse_windows(output),
    }
}

fn section<'a>(output: &'a str, start: &str, end: Option<&str>) -> &'a str {
    let Some(from) = output.find(start).map(|i| i + start.len()) else {
        return "";
    };
    let rest = &output[from..];
    match end.and_then(|e| rest.find(e)) {
        Some(to) => &rest[..to],
        None => rest,
    }
}

fn meminfo_kb(meminfo: &str, key: &str) -> Option<u64> {
    for line in meminfo.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            // e.g. "MemTotal:   16318028 kB"
            return rest
                .trim_start_matches([' ', '\t', ':'])
                .split_whitespace()
                .next()
                .and_then(|n| n.parse().ok());
        }
    }
    None
}

/// Parse the first `/proc/stat` cpu line into (total, idle) jiffies.
fn proc_stat_cpu(line: &str) -> Option<(u64, u64)> {
    let mut it = line.split_whitespace();
    if it.next()? != "cpu" {
        return None;
    }
    let values: Vec<u64> = it.filter_map(|v| v.parse().ok()).collect();
    if values.len() < 5 {
        return None;
    }
    let total: u64 = values.iter().sum();
    let idle = values[3] + values.get(4).copied().unwrap_or(0); // idle + iowait
    Some((total, idle))
}

fn parse_linux(output: &str) -> RemoteSample {
    let meminfo = section(output, "__MEM__", Some("__CPU1__"));
    let total = meminfo_kb(meminfo, "MemTotal");
    let available = meminfo_kb(meminfo, "MemAvailable");
    let mem_used_kb = match (total, available) {
        (Some(t), Some(a)) => Some(t.saturating_sub(a)),
        _ => None,
    };

    let cpu1 = section(output, "__CPU1__", Some("__CPU2__")).trim();
    let cpu2 = section(output, "__CPU2__", None).trim();
    let cpu_percent = match (proc_stat_cpu(cpu1), proc_stat_cpu(cpu2)) {
        (Some((t1, i1)), Some((t2, i2))) if t2 > t1 => {
            let dt = (t2 - t1) as f32;
            let di = i2.saturating_sub(i1) as f32;
            Some(((1.0 - di / dt) * 100.0).clamp(0.0, 100.0))
        }
        _ => None,
    };

    RemoteSample {
        cpu_percent,
        mem_total_kb: total,
        mem_used_kb,
    }
}

fn parse_windows(output: &str) -> RemoteSample {
    let mut total = None;
    let mut free = None;
    let mut cpu = None;
    for line in output.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("MEM_TOTAL_KB=") {
            total = v.trim().parse().ok();
        } else if let Some(v) = line.strip_prefix("MEM_FREE_KB=") {
            free = v.trim().parse().ok();
        } else if let Some(v) = line.strip_prefix("CPU_PCT=") {
            cpu = v.trim().parse().ok();
        }
    }
    let mem_used_kb = match (total, free) {
        (Some(t), Some(f)) => Some(u64::saturating_sub(t, f)),
        _ => None,
    };
    RemoteSample {
        cpu_percent: cpu,
        mem_total_kb: total,
        mem_used_kb,
    }
}

fn parse_macos(output: &str) -> RemoteSample {
    // Total physical memory: hw.memsize in bytes -> KiB.
    let mem_total_kb = section(output, "__MEM__", Some("__VM__"))
        .trim()
        .lines()
        .next()
        .and_then(|l| l.trim().parse::<u64>().ok())
        .map(|bytes| bytes / 1024);

    // Free memory from vm_stat: (free + inactive + speculative) * page size.
    let vm = section(output, "__VM__", Some("__CPU__"));
    let page_size = vm
        .lines()
        .find_map(|l| {
            l.split("page size of ")
                .nth(1)
                .and_then(|s| s.split_whitespace().next())
                .and_then(|n| n.parse::<u64>().ok())
        })
        .unwrap_or(4096);
    let vm_pages = |key: &str| -> Option<u64> {
        vm.lines().find_map(|l| {
            l.strip_prefix(key)
                .map(|rest| rest.trim().trim_end_matches('.').trim())
                .and_then(|n| n.parse::<u64>().ok())
        })
    };
    let free_pages = vm_pages("Pages free:");
    let inactive_pages = vm_pages("Pages inactive:");
    let mem_free_kb = free_pages.map(|free| {
        let inactive = inactive_pages.unwrap_or(0);
        (free + inactive) * page_size / 1024
    });
    let mem_used_kb = match (mem_total_kb, mem_free_kb) {
        (Some(t), Some(f)) => Some(t.saturating_sub(f)),
        _ => None,
    };

    // CPU: "CPU usage: 5.00% user, 3.00% sys, 92.00% idle" -> 100 - idle.
    let cpu_percent = section(output, "__CPU__", None).lines().find_map(|l| {
        let marker = "% idle";
        let idx = l.find(marker)?;
        let before = &l[..idx];
        let idle: f32 = before.rsplit([' ', ',']).next()?.parse().ok()?;
        Some((100.0 - idle).clamp(0.0, 100.0))
    });

    RemoteSample {
        cpu_percent,
        mem_total_kb,
        mem_used_kb,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_read_only() {
        // Guard: the collector must never write or install anything.
        for os in [RemoteOs::Linux, RemoteOs::MacOs, RemoteOs::Windows] {
            let cmd = collector_command(os);
            for forbidden in ["apt", "install", "yum", "curl", "wget", "rm ", "> ", ">>"] {
                assert!(
                    !cmd.contains(forbidden),
                    "{os:?} collector must be read-only, found {forbidden:?}"
                );
            }
        }
    }

    #[test]
    fn parses_linux_cpu_and_memory() {
        let output = "\
__MEM__
MemTotal:       16318028 kB
MemFree:         1000000 kB
MemAvailable:    8000000 kB
Buffers:          200000 kB
__CPU1__
cpu  100 0 50 1000 50 0 0 0 0 0
__CPU2__
cpu  120 0 60 1800 70 0 0 0 0 0
";
        let s = parse(RemoteOs::Linux, output);
        assert_eq!(s.mem_total_kb, Some(16318028));
        assert_eq!(s.mem_used_kb, Some(16318028 - 8000000));
        // total delta = (120+60+1800+70) - (100+50+1000+50) = 2050-1200 = 850
        // idle delta  = (1800+70) - (1000+50) = 820  -> busy = 30/850 ~= 3.53%
        let cpu = s.cpu_percent.unwrap();
        assert!((cpu - 3.529).abs() < 0.1, "cpu was {cpu}");
    }

    #[test]
    fn parses_windows_key_values() {
        let output = "MEM_TOTAL_KB=16777216\r\nMEM_FREE_KB=4000000\r\nCPU_PCT=27\r\n";
        let s = parse(RemoteOs::Windows, output);
        assert_eq!(s.mem_total_kb, Some(16777216));
        assert_eq!(s.mem_used_kb, Some(16777216 - 4000000));
        assert_eq!(s.cpu_percent, Some(27.0));
    }

    #[test]
    fn parses_macos_top_and_vm_stat() {
        let output = "\
__MEM__
17179869184
__VM__
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                          100000.
Pages inactive:                       50000.
__CPU__
CPU usage: 5.00% user, 3.00% sys, 92.00% idle
";
        let s = parse(RemoteOs::MacOs, output);
        assert_eq!(s.mem_total_kb, Some(17179869184 / 1024));
        // free = (100000+50000)*16384/1024 = 150000*16 = 2_400_000 KiB
        assert_eq!(s.mem_used_kb, Some(17179869184 / 1024 - 2_400_000));
        assert_eq!(s.cpu_percent, Some(8.0));
    }

    #[test]
    fn missing_fields_are_none_not_invented() {
        let s = parse(RemoteOs::Linux, "garbage with no markers");
        assert_eq!(s, RemoteSample::default());
        assert_eq!(display_or_unavailable(s.cpu_percent), "no disponible");
        assert_eq!(s.mem_used_percent(), None);
    }

    #[test]
    fn partial_windows_output_yields_partial_sample() {
        let s = parse(RemoteOs::Windows, "CPU_PCT=15\n");
        assert_eq!(s.cpu_percent, Some(15.0));
        assert_eq!(s.mem_total_kb, None);
        assert_eq!(s.mem_used_kb, None); // can't derive without total+free
    }
}
