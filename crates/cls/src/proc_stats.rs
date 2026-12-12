//! On-demand `/proc` and DRM GPU sampler for the CPU, RAM, VRAM bar widget flyouts
//! and the standalone Process Monitor (`SUPER + M`).
//! Never polls in the background; only sampled while a system UI is open (or on the bar
//! widget's configured interval).

use std::collections::{HashMap, HashSet};
use std::path::Path;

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
    /// System RAM used, excluding GPU GTT allocations and reclaimable GPU TTM pools
    /// so System RAM and GPU VRAM stay strictly separated.
    pub used_kb: u64,
    /// Sum of per-process RAM (PSS / RSS fallback) when sampled by `ProcessSampler`.
    pub apps_kb: u64,
    /// Unreclaimable kernel/slab/page-table overhead (`used_kb - apps_kb` when sampled).
    pub kernel_kb: u64,
    pub cached_kb: u64,
    /// Active shared GPU GTT memory currently backed by system RAM.
    pub gpu_gtt_kb: u64,
    /// Reclaimable GPU TTM page pool cached in system RAM (`GPUReclaim` in `/proc/meminfo`).
    pub gpu_reclaim_kb: u64,
    pub swap_total_kb: u64,
    pub swap_used_kb: u64,
}

#[derive(Debug, Clone, Default)]
pub struct VramSnapshot {
    /// Total GPU memory in use (dedicated VRAM + shared GTT on APUs) in KiB.
    pub used_kb: u64,
    /// Total GPU memory pool in KiB.
    pub total_kb: u64,
    /// Dedicated VRAM used / total in KiB.
    pub dedicated_used_kb: u64,
    pub dedicated_total_kb: u64,
    /// Shared GTT memory used / total in KiB (allocated from system RAM on APUs).
    pub gtt_used_kb: u64,
    pub gtt_total_kb: u64,
    /// GPU render/compute busy percentage, if exposed by the driver.
    pub busy_pct: Option<u32>,
    /// Short GPU vendor/device label.
    pub gpu_name: String,
}

impl VramSnapshot {
    pub fn available(&self) -> bool {
        self.total_kb > 0
    }

    pub fn is_apu(&self) -> bool {
        self.gtt_total_kb > 0
            && self.dedicated_total_kb <= 2 * 1024 * 1024
            && self.gtt_total_kb > self.dedicated_total_kb
    }

    pub fn ratio(&self) -> f64 {
        if self.total_kb > 0 {
            (self.used_kb as f64 / self.total_kb as f64).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProcessEntry {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f64,
    /// Regular system RAM (PSS when readable, else RSS) in MiB.
    pub mem_mib: f64,
    /// GPU memory (DRM resident VRAM + GTT) in MiB.
    pub vram_mib: f64,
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

    pub fn sample(
        &mut self,
    ) -> (CpuSnapshot, MemSnapshot, VramSnapshot, Vec<ProcessEntry>, Vec<ProcessEntry>, Vec<ProcessEntry>) {
        let (cpu, mem, vram, entries) = self.sample_all();

        let mut top_cpu = entries.clone();
        top_cpu.sort_by(|a, b| b.cpu_pct.total_cmp(&a.cpu_pct).then(b.mem_mib.total_cmp(&a.mem_mib)));
        top_cpu.truncate(8);

        let mut top_mem = entries.clone();
        top_mem.sort_by(|a, b| b.mem_mib.total_cmp(&a.mem_mib));
        top_mem.truncate(8);

        let mut top_vram: Vec<ProcessEntry> = entries.into_iter().filter(|e| e.vram_mib >= 0.5).collect();
        top_vram.sort_by(|a, b| b.vram_mib.total_cmp(&a.vram_mib).then(b.mem_mib.total_cmp(&a.mem_mib)));
        top_vram.truncate(8);

        (cpu, mem, vram, top_cpu, top_mem, top_vram)
    }

    pub fn sample_all(&mut self) -> (CpuSnapshot, MemSnapshot, VramSnapshot, Vec<ProcessEntry>) {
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

                // Prefer PSS (proportional set size, avoids double-counting shared libraries)
                // and fall back to statm RSS for processes owned by other users.
                let mem_kb = std::fs::read_to_string(pdir.join("smaps_rollup"))
                    .ok()
                    .and_then(|s| parse_smaps_pss_kb(&s))
                    .unwrap_or_else(|| {
                        std::fs::read_to_string(pdir.join("statm"))
                            .ok()
                            .and_then(|s| parse_pid_statm(&s))
                            .unwrap_or(0)
                            * self.page_kb
                    });
                let mem_mib = mem_kb as f64 / 1024.0;
                let vram_mib = read_pid_vram_kb(&pdir) as f64 / 1024.0;
                entries.push(ProcessEntry { pid, name, cpu_pct, mem_mib, vram_mib });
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
        let vram = read_vram_snapshot();
        let apps_kb: u64 = entries.iter().map(|e| (e.mem_mib * 1024.0).round() as u64).sum();
        let mem = read_mem_snapshot_with_vram(Some(&vram), Some(apps_kb));
        (cpu, mem, vram, entries)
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

pub fn read_mem_snapshot() -> MemSnapshot {
    read_mem_snapshot_with_vram(None, None)
}

fn read_mem_snapshot_with_vram(vram: Option<&VramSnapshot>, apps_kb: Option<u64>) -> MemSnapshot {
    let Ok(s) = std::fs::read_to_string("/proc/meminfo") else {
        return MemSnapshot::default();
    };
    parse_meminfo(&s, vram, apps_kb)
}

pub fn parse_meminfo(s: &str, vram: Option<&VramSnapshot>, apps_kb: Option<u64>) -> MemSnapshot {
    let field_opt = |name: &str| -> Option<u64> {
        s.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())
    };
    let field = |name: &str| -> u64 { field_opt(name).unwrap_or(0) };

    let total_kb = field("MemTotal:");
    let available_kb = field("MemAvailable:");
    let gpu_active_opt = field_opt("GPUActive:");
    let gpu_reclaim_kb = field("GPUReclaim:");
    let cached_kb = field("Cached:") + field("SReclaimable:") + gpu_reclaim_kb;
    let swap_total_kb = field("SwapTotal:");
    let swap_free_kb = field("SwapFree:");
    let raw_used_kb = total_kb.saturating_sub(available_kb);

    // Separate GPU-backed system RAM so System RAM and VRAM don't overlap:
    // 1) Active GPU GTT allocations (`GPUActive:` in `/proc/meminfo` on modern kernels,
    //    falling back to active APU `mem_info_gtt_used` in sysfs).
    // 2) Reclaimable GPU TTM page pool (`GPUReclaim:` in `/proc/meminfo`), which Linux's
    //    `MemAvailable` does not credit as available even though the kernel reclaims it on demand.
    let apu_gtt_kb = match gpu_active_opt {
        Some(active) => active,
        None => match vram {
            Some(v) if v.is_apu() => v.gtt_used_kb,
            _ => read_apu_gtt_used_kb(),
        },
    };
    let gpu_gtt_kb = apu_gtt_kb.min(raw_used_kb);
    let gpu_reclaim_deduct = gpu_reclaim_kb.min(raw_used_kb.saturating_sub(gpu_gtt_kb));
    let used_kb = raw_used_kb.saturating_sub(gpu_gtt_kb).saturating_sub(gpu_reclaim_deduct);

    let (apps_kb, kernel_kb) = match apps_kb {
        Some(a) => {
            let apps = a.min(used_kb);
            (apps, used_kb.saturating_sub(apps))
        }
        None => (0, 0),
    };

    MemSnapshot {
        total_kb,
        used_kb,
        apps_kb,
        kernel_kb,
        cached_kb,
        gpu_gtt_kb,
        gpu_reclaim_kb: gpu_reclaim_deduct,
        swap_total_kb,
        swap_used_kb: swap_total_kb.saturating_sub(swap_free_kb),
    }
}

/// Sum active GTT usage across all non-suspended APU DRM cards (fallback for kernels
/// that do not expose `GPUActive:` in `/proc/meminfo`).
fn read_apu_gtt_used_kb() -> u64 {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else { continue };
        let Some(rest) = s.strip_prefix("card") else { continue };
        if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let dev = entry.path().join("device");
        if std::fs::read_to_string(dev.join("power/runtime_status"))
            .ok()
            .is_some_and(|st| st.trim() == "suspended")
        {
            continue;
        }
        let read_kb = |f: &str| {
            std::fs::read_to_string(dev.join(f))
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .map(|b| b / 1024)
                .unwrap_or(0)
        };
        let ded_total = read_kb("mem_info_vram_total");
        let gtt_total = read_kb("mem_info_gtt_total");
        if gtt_total > 0 && ded_total <= 2 * 1024 * 1024 && gtt_total > ded_total {
            total += read_kb("mem_info_gtt_used");
        }
    }
    total
}

/// Read live GPU VRAM / GTT usage from `/sys/class/drm/card*/device/` without waking
/// runtime-suspended discrete GPUs.
pub fn read_vram_snapshot() -> VramSnapshot {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return VramSnapshot::default();
    };
    let mut cards: Vec<std::path::PathBuf> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let s = name.to_str()?;
            let rest = s.strip_prefix("card")?;
            (!rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())).then(|| e.path())
        })
        .collect();
    cards.sort();

    let mut best: Option<VramSnapshot> = None;
    let mut active_nvidia = false;

    for card in cards {
        let dev = card.join("device");
        // Never touch a runtime-suspended dGPU (keeps laptop battery idle).
        if std::fs::read_to_string(dev.join("power/runtime_status"))
            .ok()
            .is_some_and(|s| s.trim() == "suspended")
        {
            continue;
        }
        let vendor = std::fs::read_to_string(dev.join("vendor"))
            .ok()
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();

        let read_bytes_kb = |file: &str| -> u64 {
            std::fs::read_to_string(dev.join(file))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
                .map(|b| b / 1024)
                .unwrap_or(0)
        };

        let ded_total = read_bytes_kb("mem_info_vram_total");
        let ded_used = read_bytes_kb("mem_info_vram_used");
        let gtt_total = read_bytes_kb("mem_info_gtt_total");
        let gtt_used = read_bytes_kb("mem_info_gtt_used");
        let busy_pct = std::fs::read_to_string(dev.join("gpu_busy_percent"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .map(|v| v.min(100));

        if ded_total > 0 || gtt_total > 0 {
            let is_apu = gtt_total > 0 && ded_total <= 2 * 1024 * 1024 && gtt_total > ded_total;
            let (used_kb, total_kb) = if is_apu {
                (ded_used + gtt_used, ded_total + gtt_total)
            } else if ded_total > 0 {
                (ded_used, ded_total)
            } else {
                (gtt_used, gtt_total)
            };
            let gpu_name = match vendor.as_str() {
                "0x1002" => if is_apu { "AMD APU" } else { "AMD GPU" },
                "0x8086" => "Intel GPU",
                "0x10de" => "NVIDIA GPU",
                _ => "GPU",
            }
            .to_owned();
            let snap = VramSnapshot {
                used_kb,
                total_kb,
                dedicated_used_kb: ded_used,
                dedicated_total_kb: ded_total,
                gtt_used_kb: gtt_used,
                gtt_total_kb: gtt_total,
                busy_pct,
                gpu_name,
            };
            // Prefer the GPU with active memory usage or larger dedicated VRAM pool.
            let replace = best.as_ref().is_none_or(|b| snap.used_kb > b.used_kb || b.total_kb == 0);
            if replace {
                best = Some(snap);
            }
        } else if vendor == "0x10de" {
            active_nvidia = true;
        }
    }

    // Only query nvidia-smi if an NVIDIA GPU is already active (never wakes a sleeping dGPU).
    if active_nvidia && let Some(nv) = read_active_nvidia_vram() {
        if best.as_ref().is_none_or(|b| nv.used_kb > b.used_kb || b.total_kb == 0) {
            best = Some(nv);
        }
    }

    best.unwrap_or_default()
}

fn read_active_nvidia_vram() -> Option<VramSnapshot> {
    let out = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=memory.used,memory.total,utilization.gpu", "--format=csv,noheader,nounits"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&out.stdout).lines().next()?.to_owned();
    let mut parts = line.split(',').map(|p| p.trim().parse::<u64>().ok());
    let used_mib = parts.next()??;
    let total_mib = parts.next()??;
    if total_mib == 0 {
        return None;
    }
    let busy_pct = parts.next().flatten().map(|v| (v as u32).min(100));
    let used_kb = used_mib * 1024;
    let total_kb = total_mib * 1024;
    Some(VramSnapshot {
        used_kb,
        total_kb,
        dedicated_used_kb: used_kb,
        dedicated_total_kb: total_kb,
        gtt_used_kb: 0,
        gtt_total_kb: 0,
        busy_pct,
        gpu_name: "NVIDIA GPU".into(),
    })
}

/// Format a MiB value cleanly (`466 MiB` below 1 GiB, `1.2 GiB` above).
pub fn format_mib(mib: f64) -> String {
    if mib >= 1024.0 {
        format!("{:.1} GiB", mib / 1024.0)
    } else {
        format!("{:.0} MiB", mib)
    }
}

pub fn parse_smaps_pss_kb(text: &str) -> Option<u64> {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Pss:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

/// Sum GPU memory (resident VRAM + GTT) in KiB across all unique DRM clients held by `pdir`.
fn read_pid_vram_kb(pdir: &Path) -> u64 {
    let fd_dir = pdir.join("fd");
    let Ok(fds) = std::fs::read_dir(&fd_dir) else {
        return 0;
    };
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut total_kb = 0u64;
    for entry in fds.flatten() {
        let Ok(target) = std::fs::read_link(entry.path()) else { continue };
        let Some(t) = target.to_str() else { continue };
        if !t.starts_with("/dev/dri/") {
            continue;
        }
        let info_path = pdir.join("fdinfo").join(entry.file_name());
        let Ok(text) = std::fs::read_to_string(&info_path) else { continue };
        if let Some((pdev, client_id, kb)) = parse_drm_fdinfo_kb(&text)
            && seen.insert((pdev, client_id))
        {
            total_kb += kb;
        }
    }
    total_kb
}

/// Parse one `/proc/<pid>/fdinfo/<fd>` DRM descriptor into `(pdev, client_id, vram_plus_gtt_kb)`.
pub fn parse_drm_fdinfo_kb(text: &str) -> Option<(String, String, u64)> {
    let mut pdev = String::new();
    let mut client_id = String::new();
    let mut res_vram: Option<u64> = None;
    let mut res_gtt: Option<u64> = None;
    let mut mem_vram: Option<u64> = None;
    let mut mem_gtt: Option<u64> = None;

    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let val = v.trim();
        match k.trim() {
            "drm-pdev" => pdev = val.to_owned(),
            "drm-client-id" => client_id = val.to_owned(),
            "drm-resident-vram" => res_vram = parse_drm_size_kb(val),
            "drm-resident-gtt" => res_gtt = parse_drm_size_kb(val),
            "drm-memory-vram" => mem_vram = parse_drm_size_kb(val),
            "drm-memory-gtt" => mem_gtt = parse_drm_size_kb(val),
            _ => {}
        }
    }
    if client_id.is_empty() {
        return None;
    }
    let vram = res_vram.or(mem_vram).unwrap_or(0);
    let gtt = res_gtt.or(mem_gtt).unwrap_or(0);
    Some((pdev, client_id, vram + gtt))
}

/// Parse a DRM fdinfo size string such as `"144864 KiB"`, `"2 MiB"`, `"1 GiB"`, or `"0"`.
pub fn parse_drm_size_kb(raw: &str) -> Option<u64> {
    let mut parts = raw.split_whitespace();
    let num: u64 = parts.next()?.parse().ok()?;
    let unit = parts.next().unwrap_or("B");
    let kb = match unit {
        "KiB" | "KB" | "kB" => num,
        "MiB" | "MB" => num.saturating_mul(1024),
        "GiB" | "GB" => num.saturating_mul(1024 * 1024),
        _ => num / 1024,
    };
    Some(kb)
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

    #[test]
    fn parses_smaps_pss_and_drm_fdinfo() {
        let smaps = "55f0-5600 ---p 0000 00:00 0 [rollup]\nRss:              135976 kB\nPss:               83951 kB\n";
        assert_eq!(parse_smaps_pss_kb(smaps), Some(83_951));

        let fdinfo = "\
drm-driver:\tamdgpu
drm-client-id:\t54
drm-pdev:\t0000:06:00.0
drm-resident-gtt:\t112772 KiB
drm-resident-vram:\t9976 KiB
drm-total-gtt:\t17 MiB
";
        assert_eq!(
            parse_drm_fdinfo_kb(fdinfo),
            Some(("0000:06:00.0".into(), "54".into(), 122_748))
        );
        assert_eq!(parse_drm_size_kb("2 MiB"), Some(2048));
        assert_eq!(parse_drm_size_kb("0"), Some(0));
    }

    #[test]
    fn meminfo_separates_gpu_active_and_reclaim_pool() {
        let meminfo = "\
MemTotal:       15523600 kB
MemFree:         4544300 kB
MemAvailable:   12076968 kB
Cached:          6838764 kB
SReclaimable:    1268412 kB
SwapTotal:      15522812 kB
SwapFree:       15520648 kB
GPUActive:        234092 kB
GPUReclaim:      1165456 kB
";
        let apps_kb = 1_482_000;
        let snap = parse_meminfo(meminfo, None, Some(apps_kb));
        // 15523600 - 12076968 - 234092 - 1165456 = 2047084 kB (~1.95 GiB)
        assert_eq!(snap.used_kb, 2_047_084);
        assert_eq!(snap.apps_kb, apps_kb);
        assert_eq!(snap.kernel_kb, 2_047_084 - apps_kb);
        assert_eq!(snap.gpu_gtt_kb, 234_092);
        assert_eq!(snap.gpu_reclaim_kb, 1_165_456);
        assert_eq!(snap.cached_kb, 6_838_764 + 1_268_412 + 1_165_456);
    }
}
