//! CPU and memory sampling from /proc.
use crate::model::{Mem, Update};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuTimes {
    busy: u64,
    total: u64,
}

impl CpuTimes {
    /// Parses the aggregate `cpu ` line of /proc/stat.
    pub fn parse(stat: &str) -> Option<CpuTimes> {
        let line = stat.lines().find(|l| l.starts_with("cpu "))?;
        let f: Vec<u64> = line.split_whitespace().skip(1).map(|v| v.parse().ok()).collect::<Option<_>>()?;
        if f.len() < 5 {
            return None;
        }
        let total: u64 = f.iter().sum();
        let idle = f[3] + f[4]; // idle + iowait
        Some(CpuTimes { busy: total - idle, total })
    }

    pub fn usage_since(&self, prev: &CpuTimes) -> u8 {
        let total = self.total.saturating_sub(prev.total);
        if total == 0 {
            return 0;
        }
        (self.busy.saturating_sub(prev.busy) * 100 / total).min(100) as u8
    }
}

/// Same maths as yambar's memswap.sh.
pub fn parse_meminfo(s: &str) -> Option<Mem> {
    let kb = |key: &str| -> Option<f32> {
        s.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':')?.split_whitespace().next()?.parse().ok())
    };
    const G: f32 = 1048576.0;
    Some(Mem {
        used_gib: (kb("MemTotal")? - kb("MemAvailable")?) / G,
        total_gib: kb("MemTotal")? / G,
        swap_used_gib: (kb("SwapTotal")? - kb("SwapFree")?) / G,
        swap_total_gib: kb("SwapTotal")? / G,
    })
}

pub fn spawn_worker(tx: Sender<Update>) {
    std::thread::spawn(move || {
        let mut prev_cpu: Option<CpuTimes> = None;
        let mut last_cpu = None;
        let mut last_mem: Option<Mem> = None;
        loop {
            if let Some(now) = std::fs::read_to_string("/proc/stat").ok().and_then(|s| CpuTimes::parse(&s)) {
                if let Some(p) = prev_cpu {
                    let u = now.usage_since(&p);
                    if last_cpu != Some(u) {
                        last_cpu = Some(u);
                        if tx.send(Update::Cpu(u)).is_err() {
                            return;
                        }
                    }
                }
                prev_cpu = Some(now);
            }
            if let Some(m) = std::fs::read_to_string("/proc/meminfo").ok().and_then(|s| parse_meminfo(&s))
                && last_mem.as_ref() != Some(&m)
            {
                last_mem = Some(m.clone());
                if tx.send(Update::Mem(m)).is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_usage() {
        let prev = CpuTimes::parse("cpu  100 0 100 800 0 0 0 0 0 0").unwrap();
        let now = CpuTimes::parse("cpu  150 0 150 900 0 0 0 0 0 0").unwrap();
        assert_eq!(now.usage_since(&prev), 50);
    }

    #[test]
    fn cpu_zero_delta_is_zero() {
        let t = CpuTimes::parse("cpu  1 2 3 4 5 6 7 8 9 10\ncpu0 1 2 3 4 5 6 7 8 9 10").unwrap();
        assert_eq!(t.usage_since(&t), 0);
    }

    #[test]
    fn meminfo_matches_memswap_sh() {
        let m = parse_meminfo(include_str!("../tests/fixtures/meminfo")).unwrap();
        assert!((m.used_gib - 15.625).abs() < 1e-3);
        assert!((m.total_gib - 31.25).abs() < 1e-3);
        assert_eq!(m.swap_used_gib, 1.0);
        assert_eq!(m.swap_total_gib, 8.0);
    }

    #[test]
    fn meminfo_missing_field_is_none() {
        assert!(parse_meminfo("MemTotal: 1 kB\nMemAvailable: 1 kB\n").is_none());
    }
}
