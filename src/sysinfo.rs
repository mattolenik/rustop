//! System-wide metrics from /proc, sampled once per second.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::Path;
use std::time::Instant;

const HISTORY_LEN: usize = 60;
const SECTOR: f64 = 512.0;
const SKIP_DISKS: [&str; 4] = ["loop", "ram", "zram", "dm-"];

/// Cumulative CPU ticks from one `/proc/stat` cpu line. `idle` excludes iowait.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CpuTimes {
    pub total: u64,
    pub idle: u64,
    pub iowait: u64,
}

fn parse_cpu_line(line: &str) -> Option<CpuTimes> {
    let v: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .map(|f| f.parse().ok())
        .collect::<Option<_>>()?;
    if v.len() < 4 {
        return None;
    }
    let get = |i: usize| v.get(i).copied().unwrap_or(0);
    // user nice system idle iowait irq softirq steal (guest* are already in user/nice)
    let total = (0..8).map(get).sum();
    Some(CpuTimes { total, idle: get(3), iowait: get(4) })
}

/// The aggregate `cpu` line, then each `cpuN` line in order.
pub fn parse_proc_stat(s: &str) -> Option<(CpuTimes, Vec<CpuTimes>)> {
    let mut all = None;
    let mut cores = Vec::new();
    for line in s.lines() {
        if line.starts_with("cpu ") {
            all = parse_cpu_line(line);
        } else if line.starts_with("cpu") {
            cores.push(parse_cpu_line(line)?);
        }
    }
    Some((all?, cores))
}

/// (busy %, iowait %) between two samples; (0, 0) when no time passed.
pub fn cpu_pct(prev: &CpuTimes, cur: &CpuTimes) -> (f32, f32) {
    let total = cur.total.saturating_sub(prev.total);
    if total == 0 {
        return (0.0, 0.0);
    }
    let idle = cur.idle.saturating_sub(prev.idle);
    let iowait = cur.iowait.saturating_sub(prev.iowait);
    let busy = total.saturating_sub(idle + iowait);
    let pct = |x: u64| x as f32 * 100.0 / total as f32;
    (pct(busy), pct(iowait))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MemInfo {
    pub total_kb: u64,
    pub available_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
}

pub fn parse_meminfo(s: &str) -> Option<MemInfo> {
    let mut m = MemInfo::default();
    let mut seen = 0;
    for line in s.lines() {
        let mut it = line.split_whitespace();
        let (Some(key), Some(val)) = (it.next(), it.next()) else { continue };
        let Ok(val) = val.parse::<u64>() else { continue };
        let slot = match key {
            "MemTotal:" => &mut m.total_kb,
            "MemAvailable:" => &mut m.available_kb,
            "SwapTotal:" => &mut m.swap_total_kb,
            "SwapFree:" => &mut m.swap_free_kb,
            _ => continue,
        };
        *slot = val;
        seen += 1;
    }
    (seen == 4).then_some(m)
}

pub fn parse_loadavg(s: &str) -> Option<[f32; 3]> {
    let mut it = s.split_whitespace().map(|f| f.parse::<f32>().ok());
    Some([it.next()??, it.next()??, it.next()??])
}

pub fn parse_uptime(s: &str) -> Option<u64> {
    s.split_whitespace().next()?.parse::<f64>().ok().map(|f| f as u64)
}

/// The `avg10` value of the `some` line of a /proc/pressure file.
pub fn parse_psi_some_avg10(s: &str) -> Option<f32> {
    let line = s.lines().find(|l| l.starts_with("some "))?;
    line.split_whitespace()
        .find_map(|f| f.strip_prefix("avg10="))?
        .parse()
        .ok()
}

/// Sectors (read, written) per disk name.
pub type DiskCounters = HashMap<String, (u64, u64)>;

/// Sectors (read, written) per whole disk.
pub fn parse_diskstats(s: &str, is_whole_disk: impl Fn(&str) -> bool) -> DiskCounters {
    let mut disks = HashMap::new();
    for line in s.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 10 {
            continue;
        }
        let name = f[2];
        if SKIP_DISKS.iter().any(|p| name.starts_with(p)) || !is_whole_disk(name) {
            continue;
        }
        let (Ok(r), Ok(w)) = (f[5].parse::<u64>(), f[9].parse::<u64>()) else { continue };
        disks.insert(name.to_string(), (r, w));
    }
    disks
}

/// Read/write bytes per second, summed over disks present in both samples,
/// so a disk appearing or vanishing between samples can't cause a spike.
pub fn disk_rates(prev: &DiskCounters, cur: &DiskCounters, secs: f64) -> (f64, f64) {
    if secs <= 0.0 {
        return (0.0, 0.0);
    }
    let (mut r, mut w) = (0u64, 0u64);
    for (name, &(cr, cw)) in cur {
        if let Some(&(pr, pw)) = prev.get(name) {
            r += cr.saturating_sub(pr);
            w += cw.saturating_sub(pw);
        }
    }
    (r as f64 * SECTOR / secs, w as f64 * SECTOR / secs)
}

/// The last 60 samples of one value.
#[derive(Clone, Debug, Default)]
pub struct History(VecDeque<f32>);

impl History {
    pub fn push(&mut self, v: f32) {
        if self.0.len() == HISTORY_LEN {
            self.0.pop_front();
        }
        self.0.push_back(v);
    }

    pub fn values(&self) -> &VecDeque<f32> {
        &self.0
    }
}

#[derive(Clone, Debug, Default)]
pub struct SystemSnapshot {
    pub cpu_pct: f32,
    pub core_pct: Vec<f32>,
    pub iowait_pct: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub load: [f32; 3],
    pub uptime_secs: u64,
    pub psi_cpu: Option<f32>,
    pub psi_mem: Option<f32>,
    pub psi_io: Option<f32>,
    pub disk_read_bps: Option<f64>,
    pub disk_write_bps: Option<f64>,
}

pub struct SystemSampler {
    pub cpu_history: History,
    pub mem_history: History,
    prev_cpu: Option<(CpuTimes, Vec<CpuTimes>)>,
    prev_disk: Option<(DiskCounters, Instant)>,
    last_total_delta: u64,
    ncores: usize,
}

fn read(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

impl SystemSampler {
    pub fn new() -> Self {
        SystemSampler {
            cpu_history: History::default(),
            mem_history: History::default(),
            prev_cpu: None,
            prev_disk: None,
            last_total_delta: 0,
            ncores: 1,
        }
    }

    /// Ticks of the aggregate cpu line between the last two samples.
    pub fn last_total_delta(&self) -> u64 {
        self.last_total_delta
    }

    pub fn ncores(&self) -> usize {
        self.ncores
    }

    pub fn sample(&mut self, now: Instant) -> SystemSnapshot {
        let mut snap = SystemSnapshot::default();

        if let Some((all, cores)) = parse_proc_stat(&read("/proc/stat")) {
            self.ncores = cores.len().max(1);
            match &self.prev_cpu {
                Some((pall, pcores)) => {
                    (snap.cpu_pct, snap.iowait_pct) = cpu_pct(pall, &all);
                    snap.core_pct = cores
                        .iter()
                        .enumerate()
                        .map(|(i, c)| pcores.get(i).map_or(0.0, |p| cpu_pct(p, c).0))
                        .collect();
                    self.last_total_delta = all.total.saturating_sub(pall.total);
                }
                None => snap.core_pct = vec![0.0; cores.len()],
            }
            self.prev_cpu = Some((all, cores));
        }

        if let Some(m) = parse_meminfo(&read("/proc/meminfo")) {
            snap.mem_total = m.total_kb * 1024;
            snap.mem_used = m.total_kb.saturating_sub(m.available_kb) * 1024;
            snap.swap_total = m.swap_total_kb * 1024;
            snap.swap_used = m.swap_total_kb.saturating_sub(m.swap_free_kb) * 1024;
        }
        snap.load = parse_loadavg(&read("/proc/loadavg")).unwrap_or_default();
        snap.uptime_secs = parse_uptime(&read("/proc/uptime")).unwrap_or(0);
        snap.psi_cpu = parse_psi_some_avg10(&read("/proc/pressure/cpu"));
        snap.psi_mem = parse_psi_some_avg10(&read("/proc/pressure/memory"));
        snap.psi_io = parse_psi_some_avg10(&read("/proc/pressure/io"));

        if let Ok(text) = fs::read_to_string("/proc/diskstats") {
            let disk = parse_diskstats(&text, |n| Path::new("/sys/block").join(n).exists());
            let (r, w) = match &self.prev_disk {
                Some((prev, at)) => disk_rates(prev, &disk, now.duration_since(*at).as_secs_f64()),
                None => (0.0, 0.0),
            };
            snap.disk_read_bps = Some(r);
            snap.disk_write_bps = Some(w);
            self.prev_disk = Some((disk, now));
        }

        self.cpu_history.push(snap.cpu_pct);
        let mem_pct = if snap.mem_total > 0 {
            snap.mem_used as f32 * 100.0 / snap.mem_total as f32
        } else {
            0.0
        };
        self.mem_history.push(mem_pct);
        snap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAT_A: &str = "cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 50 0 25 400 25 0 0 0 0 0\ncpu1 50 0 25 400 25 0 0 0 0 0\nintr 1 2\n";
    const STAT_B: &str = "cpu  200 0 100 1500 100 0 0 0 0 0\ncpu0 100 0 50 750 50 0 0 0 0 0\ncpu1 100 0 50 750 50 0 0 0 0 0\n";

    #[test]
    fn stat_parses() {
        let (all, cores) = parse_proc_stat(STAT_A).unwrap();
        assert_eq!((all.total, all.idle, all.iowait), (1000, 800, 50));
        assert_eq!(cores.len(), 2);
    }

    #[test]
    fn cpu_delta() {
        let (a, _) = parse_proc_stat(STAT_A).unwrap();
        let (b, _) = parse_proc_stat(STAT_B).unwrap();
        let (busy, io) = cpu_pct(&a, &b);
        assert!((busy - 16.67).abs() < 0.01 && (io - 5.56).abs() < 0.01);
        assert_eq!(cpu_pct(&a, &a), (0.0, 0.0)); // zero delta, no NaN
    }

    #[test]
    fn meminfo_parses() {
        let m = parse_meminfo("MemTotal: 32000000 kB\nMemFree: 1 kB\nMemAvailable: 22000000 kB\nSwapTotal: 8000000 kB\nSwapFree: 8000000 kB\n").unwrap();
        assert_eq!(
            (m.total_kb, m.available_kb, m.swap_total_kb, m.swap_free_kb),
            (32000000, 22000000, 8000000, 8000000)
        );
    }

    #[test]
    fn small_files() {
        assert_eq!(parse_loadavg("2.10 1.80 1.50 3/900 1234\n"), Some([2.1, 1.8, 1.5]));
        assert_eq!(parse_uptime("273600.55 1000.0\n"), Some(273600));
        assert_eq!(
            parse_psi_some_avg10("some avg10=12.50 avg60=1.00 avg300=0.00 total=5\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"),
            Some(12.5)
        );
        assert_eq!(parse_psi_some_avg10(""), None);
    }

    #[test]
    fn diskstats_per_whole_disk() {
        let s = " 259 0 nvme0n1 100 0 2000 0 50 0 4000 0 0 0 0\n 259 1 nvme0n1p1 10 0 200 0 5 0 400 0 0 0 0\n 7 0 loop0 1 0 99 0 1 0 99 0 0 0 0\n 8 0 sda 1 0 10 0 1 0 20 0 0 0 0\n";
        let m = parse_diskstats(s, |n| n == "nvme0n1" || n == "loop0" || n == "sda");
        assert_eq!(m.len(), 2);
        assert_eq!(m["nvme0n1"], (2000, 4000));
    }

    #[test]
    fn disk_rates_ignore_appearing_and_vanishing_disks() {
        use std::collections::HashMap;
        let prev = HashMap::from([("a".to_string(), (100, 200)), ("gone".to_string(), (9, 9))]);
        let cur = HashMap::from([("a".to_string(), (300, 200)), ("new".to_string(), (1_000_000, 1_000_000))]);
        assert_eq!(disk_rates(&prev, &cur, 2.0), (100.0 * 512.0, 0.0));
        assert_eq!(disk_rates(&prev, &cur, 0.0), (0.0, 0.0));
    }

    #[test]
    fn first_sample_reports_zero_disk_rate() {
        let snap = SystemSampler::new().sample(std::time::Instant::now());
        assert_eq!((snap.disk_read_bps, snap.disk_write_bps), (Some(0.0), Some(0.0)));
    }

    #[test]
    fn history_caps_at_60() {
        let mut h = History::default();
        for i in 0..70 {
            h.push(i as f32);
        }
        assert_eq!(h.values().len(), 60);
        assert_eq!(h.values()[0], 10.0);
    }

    #[test]
    fn live_sample_smoke() {
        // runs against real /proc
        let mut s = SystemSampler::new();
        let snap = s.sample(std::time::Instant::now());
        assert!(snap.mem_total > 0 && !snap.core_pct.is_empty() && snap.cpu_pct.is_finite());
    }
}
