//! On-demand `/proc` sampler for the CPU and Memory bar widget flyouts.
//! Never polls in the background; only sampled while a system flyout is open.

use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct CpuSnapshot {
    pub overall_pct: f64,
    pub per_core_pct: Vec<f64>,
    pub load_avg: (f64, f64, f64),
    pub uptime_secs: u64,
    pub model: String,
}

#[derive(Debug, Clone, Default)]
pub struct MemSnapshot {
    pub total_kb: u64,
    pub used_kb: u64,
    pub cached_kb: u64,
    pub swap_total_kb: u64,
    pub swap_used_kb: u64,
}

#[derive(Debug, Clone)]
pub struct ProcessEntry {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f64,
    pub mem_mib: f64,
}

#[derive(Default)]
pub struct ProcessSampler {
    prev_total_ticks: u64,
    prev_cores: Vec<(u64, u64)>,
    prev_procs: HashMap<u32, u64>,
    cpu_model: Option<String>,
    page_kb: u64,
    num_cpus: f64,
}

impl ProcessSampler {
    pub fn new() -> Self {
        let page_kb = 4; // standard Linux 4 KiB pages
        let num_cpus = std::thread::available_parallelism().map(|n| n.get() as f64).unwrap_or(1.0);
        Self {
            prev_total_ticks: 0,
            prev_cores: Vec::new(),
            prev_procs: HashMap::new(),
            cpu_model: None,
            page_kb,
            num_cpus,
        }
    }

    pub fn sample(&mut self) -> (CpuSnapshot, MemSnapshot, Vec<ProcessEntry>, Vec<ProcessEntry>) {
        let (cpu, mem, entries) = self.sample_all();

        let mut top_cpu = entries.clone();
        top_cpu.sort_by(|a, b| b.cpu_pct.total_cmp(&a.cpu_pct).then(b.mem_mib.total_cmp(&a.mem_mib)));
        top_cpu.truncate(8);

        let mut top_mem = entries;
        top_mem.sort_by(|a, b| b.mem_mib.total_cmp(&a.mem_mib));
        top_mem.truncate(8);

        (cpu, mem, top_cpu, top_mem)
    }

    pub fn sample_all(&mut self) -> (CpuSnapshot, MemSnapshot, Vec<ProcessEntry>) {
        let model = self.cpu_model.get_or_insert_with(read_cpu_model).clone();
        let (overall_ticks, cores) = read_proc_stat();
        let total_delta = overall_ticks.0.saturating_sub(self.prev_total_ticks);

        let mut per_core_pct = Vec::with_capacity(cores.len());
        for (idx, &(tot, idle)) in cores.iter().enumerate() {
            if let Some(&(ptot, pidle)) = self.prev_cores.get(idx) {
                let dt = tot.saturating_sub(ptot);
                let di = idle.saturating_sub(pidle);
                let pct = if dt > 0 { (100.0 * (1.0 - di as f64 / dt as f64)).clamp(0.0, 100.0) } else { 0.0 };
                per_core_pct.push(pct);
            } else {
                per_core_pct.push(0.0);
            }
        }
        let overall = if per_core_pct.is_empty() {
            0.0
        } else {
            per_core_pct.iter().sum::<f64>() / per_core_pct.len() as f64
        };

        let mut next_procs = HashMap::new();
        let mut entries = Vec::new();
        if let Ok(read) = std::fs::read_dir("/proc") {
            for entry in read.flatten() {
                let fname = entry.file_name();
                let Some(pid) = fname.to_str().and_then(|s| s.parse::<u32>().ok()) else {
                    continue;
                };
                let pdir = entry.path();
                let Ok(stat) = std::fs::read_to_string(pdir.join("stat")) else { continue };
                let Some((name, ticks)) = parse_pid_stat(&stat) else { continue };
                next_procs.insert(pid, ticks);

                let cpu_pct = if self.prev_total_ticks > 0 && total_delta > 0 {
                    if let Some(&prev) = self.prev_procs.get(&pid) {
                        let dp = ticks.saturating_sub(prev);
                        (100.0 * self.num_cpus * (dp as f64 / total_delta as f64)).clamp(0.0, 100.0 * self.num_cpus)
                    } else {
                        0.0
                    }
                } else {
                    0.0
                };

                let rss_pages = std::fs::read_to_string(pdir.join("statm"))
                    .ok()
                    .and_then(|s| parse_pid_statm(&s))
                    .unwrap_or(0);
                let mem_mib = (rss_pages * self.page_kb) as f64 / 1024.0;
                entries.push(ProcessEntry { pid, name, cpu_pct, mem_mib });
            }
        }

        self.prev_total_ticks = overall_ticks.0;
        self.prev_cores = cores;
        self.prev_procs = next_procs;

        let cpu = CpuSnapshot {
            overall_pct: overall,
            per_core_pct,
            load_avg: read_loadavg(),
            uptime_secs: read_uptime(),
            model,
        };
        let mem = read_mem_snapshot();
        (cpu, mem, entries)
    }
}

pub fn terminate_process(pid: u32) -> bool {
    if pid <= 1 || pid == std::process::id() {
        return false;
    }
    std::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .is_ok_and(|s| s.success())
}

fn read_proc_stat() -> ((u64, f64), Vec<(u64, u64)>) {
    let Ok(text) = std::fs::read_to_string("/proc/stat") else {
        return ((0, 0.0), Vec::new());
    };
    let mut overall = (0u64, 0.0);
    let mut cores = Vec::new();
    for line in text.lines() {
        if line.starts_with("cpu ") {
            if let Some((tot, _idle)) = parse_cpu_line(line) {
                overall = (tot, 0.0);
            }
        } else if line.starts_with("cpu")
            && line.as_bytes().get(3).is_some_and(u8::is_ascii_digit)
            && let Some(pair) = parse_cpu_line(line)
        {
            cores.push(pair);
        }
    }
    (overall, cores)
}

fn parse_cpu_line(line: &str) -> Option<(u64, u64)> {
    let mut fields = line.split_whitespace();
    fields.next()?;
    let values: Vec<u64> = fields.filter_map(|f| f.parse().ok()).collect();
    if values.len() < 5 {
        return None;
    }
    let total: u64 = values.iter().take(8).sum();
    let idle = values[3] + values[4];
    Some((total, idle))
}

pub fn parse_pid_stat(stat: &str) -> Option<(String, u64)> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    if close <= open {
        return None;
    }
    let name = stat[open + 1..close].to_owned();
    let rest = stat.get(close + 2..)?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // After ')': field 0 = state (idx 2), utime = idx 13 -> field[11], stime = idx 14 -> field[12].
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some((name, utime + stime))
}

pub fn parse_pid_statm(statm: &str) -> Option<u64> {
    statm.split_whitespace().nth(1)?.parse().ok()
}

pub fn read_uptime() -> u64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(|u| u.max(0.0) as u64)
        .unwrap_or(0)
}

pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

fn read_loadavg() -> (f64, f64, f64) {
    let Ok(s) = std::fs::read_to_string("/proc/loadavg") else {
        return (0.0, 0.0, 0.0);
    };
    let mut parts = s.split_whitespace().filter_map(|p| p.parse::<f64>().ok());
    (parts.next().unwrap_or(0.0), parts.next().unwrap_or(0.0), parts.next().unwrap_or(0.0))
}

fn read_cpu_model() -> String {
    let Ok(s) = std::fs::read_to_string("/proc/cpuinfo") else {
        return String::new();
    };
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("model name")
            && let Some((_, val)) = rest.split_once(':')
        {
            return val.trim().to_owned();
        }
    }
    String::new()
}

fn read_mem_snapshot() -> MemSnapshot {
    let Ok(s) = std::fs::read_to_string("/proc/meminfo") else {
        return MemSnapshot::default();
    };
    let field = |name: &str| -> u64 {
        s.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    };
    let total_kb = field("MemTotal:");
    let available_kb = field("MemAvailable:");
    let cached_kb = field("Cached:") + field("SReclaimable:");
    let swap_total_kb = field("SwapTotal:");
    let swap_free_kb = field("SwapFree:");
    MemSnapshot {
        total_kb,
        used_kb: total_kb.saturating_sub(available_kb),
        cached_kb,
        swap_total_kb,
        swap_used_kb: swap_total_kb.saturating_sub(swap_free_kb),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_pid_stat_with_parens_and_spaces() {
        let line = "1234 (Web Content (1)) S 1 1234 1234 0 -1 4194304 100 0 0 0 42 8 0 0 20 0 4 0 100 1000 50";
        let (name, ticks) = parse_pid_stat(line).unwrap();
        assert_eq!(name, "Web Content (1)");
        assert_eq!(ticks, 50);
    }

    #[test]
    fn parses_statm_and_uptime() {
        assert_eq!(parse_pid_statm("12345 4096 1000 10 0 2000 0"), Some(4096));
        assert_eq!(format_uptime(90061), "1d 1h 1m");
        assert_eq!(format_uptime(3720), "1h 2m");
        assert_eq!(format_uptime(120), "2m");
    }
}
