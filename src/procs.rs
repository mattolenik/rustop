//! Per-process data from /proc/<pid>, plus uid → user name lookup.

use std::collections::HashMap;
use std::fs;

/// (pid, starttime): identifies a process even if its pid is reused.
pub type ProcKey = (i32, u64);

/// The kernel truncates `comm` to this many bytes.
const COMM_MAX: usize = 15;

#[derive(Clone, Debug, PartialEq)]
pub struct ProcStat {
    pub pid: i32,
    pub comm: String,
    pub state: char,
    pub ppid: i32,
    /// utime + stime, in clock ticks.
    pub ticks: u64,
    pub starttime: u64,
}

/// Parses `/proc/<pid>/stat`. `comm` runs to the *last* `)`, since names can
/// contain spaces and parentheses.
pub fn parse_pid_stat(s: &str) -> Option<ProcStat> {
    let open = s.find('(')?;
    let close = s.rfind(')')?;
    if close < open {
        return None;
    }
    let pid = s[..open].trim().parse().ok()?;
    let comm = s[open + 1..close].to_string();
    let rest: Vec<&str> = s[close + 1..].split_whitespace().collect();
    let num = |i: usize| rest.get(i)?.parse::<u64>().ok();
    Some(ProcStat {
        pid,
        comm,
        state: rest.first()?.chars().next()?,
        ppid: rest.get(1)?.parse().ok()?,
        ticks: num(11)? + num(12)?,
        starttime: num(19)?,
    })
}

/// Resident pages: the second field of `/proc/<pid>/statm`.
pub fn parse_statm_rss_pages(s: &str) -> Option<u64> {
    s.split_whitespace().nth(1)?.parse().ok()
}

/// Real uid: the first number on the `Uid:` line of `/proc/<pid>/status`.
pub fn parse_status_uid(s: &str) -> Option<u32> {
    s.lines()
        .find_map(|l| l.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// `comm`, unless the kernel truncated it, in which case argv[0]'s basename.
pub fn display_name(comm: &str, cmdline: &[u8]) -> String {
    if comm.len() == COMM_MAX {
        let argv0 = cmdline.split(|&b| b == 0).next().unwrap_or_default();
        let base = argv0.rsplit(|&b| b == b'/').next().unwrap_or_default();
        if !base.is_empty() {
            return String::from_utf8_lossy(base).into_owned();
        }
    }
    comm.to_string()
}

/// CPU use as a percent of one core (one busy core = 100%). 0 for a process
/// seen for the first time or when no time passed.
pub fn proc_cpu_pct(prev_ticks: Option<u64>, cur_ticks: u64, total_delta: u64, ncores: usize) -> f32 {
    let Some(prev) = prev_ticks else { return 0.0 };
    if total_delta == 0 || ncores == 0 {
        return 0.0;
    }
    let per_core = total_delta as f64 / ncores as f64;
    (cur_ticks.saturating_sub(prev) as f64 / per_core * 100.0) as f32
}

#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub key: ProcKey,
    pub pid: i32,
    pub ppid: i32,
    pub name: String,
    pub state: char,
    pub uid: u32,
    /// Resident set size in bytes.
    pub rss: u64,
    pub cpu_pct: f32,
}

fn page_size() -> u64 {
    // SAFETY: sysconf has no preconditions.
    let n = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if n > 0 { n as u64 } else { 4096 }
}

/// (stat, uid, rss bytes, display name), or `None` if the process is gone.
pub fn read_process(pid: i32) -> Option<(ProcStat, u32, u64, String)> {
    let dir = format!("/proc/{pid}");
    let stat = parse_pid_stat(&fs::read_to_string(format!("{dir}/stat")).ok()?)?;
    let uid = parse_status_uid(&fs::read_to_string(format!("{dir}/status")).ok()?)?;
    let rss = parse_statm_rss_pages(&fs::read_to_string(format!("{dir}/statm")).ok()?)? * page_size();
    let cmdline = fs::read(format!("{dir}/cmdline")).unwrap_or_default();
    let name = display_name(&stat.comm, &cmdline);
    Some((stat, uid, rss, name))
}

/// Lists processes and computes CPU% from tick deltas between calls.
#[derive(Default)]
pub struct ProcSampler {
    prev: HashMap<ProcKey, u64>,
}

impl ProcSampler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sample(&mut self, total_delta: u64, ncores: usize) -> Vec<Process> {
        let mut out = Vec::new();
        let mut ticks = HashMap::new();
        let Ok(dir) = fs::read_dir("/proc") else { return out };
        for entry in dir.flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else {
                continue;
            };
            let Some((stat, uid, rss, name)) = read_process(pid) else { continue };
            let key = (stat.pid, stat.starttime);
            let cpu_pct = proc_cpu_pct(self.prev.get(&key).copied(), stat.ticks, total_delta, ncores);
            ticks.insert(key, stat.ticks);
            out.push(Process {
                key,
                pid: stat.pid,
                ppid: stat.ppid,
                name,
                state: stat.state,
                uid,
                rss,
                cpu_pct,
            });
        }
        self.prev = ticks;
        out
    }
}

pub fn parse_passwd(s: &str) -> HashMap<u32, String> {
    s.lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            let name = f.next()?;
            let uid = f.nth(1)?.parse().ok()?;
            Some((uid, name.to_string()))
        })
        .collect()
}

/// uid → user name, read from /etc/passwd once.
pub struct Users(HashMap<u32, String>);

impl Users {
    pub fn load() -> Self {
        Users(parse_passwd(&fs::read_to_string("/etc/passwd").unwrap_or_default()))
    }

    pub fn name(&self, uid: u32) -> String {
        self.0.get(&uid).cloned().unwrap_or_else(|| uid.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_line() {
        let p = parse_pid_stat("7546 (Isolated Web Co) S 7127 7012 7012 0 -1 4194560 100 0 0 0 1500 300 0 0 20 0 30 0 123456 1000000 5000").unwrap();
        assert_eq!(
            (p.pid, p.comm.as_str(), p.state, p.ppid, p.ticks, p.starttime),
            (7546, "Isolated Web Co", 'S', 7127, 1800, 123456)
        );
    }

    #[test]
    fn stat_line_hostile_name() {
        let p = parse_pid_stat("42 (a) b (c)) R 1 1 1 0 -1 0 0 0 0 0 5 5 0 0 20 0 1 0 99").unwrap();
        assert_eq!((p.comm.as_str(), p.state, p.ppid, p.starttime), ("a) b (c)", 'R', 1, 99));
        assert!(parse_pid_stat("").is_none());
    }

    #[test]
    fn small_parsers() {
        assert_eq!(parse_statm_rss_pages("1000 250 30 1 0 100 0\n"), Some(250));
        assert_eq!(parse_status_uid("Name:\tx\nUid:\t1000\t1000\t1000\t1000\n"), Some(1000));
    }

    #[test]
    fn names() {
        assert_eq!(display_name("firefox", b"/usr/lib/firefox/firefox\0-new\0"), "firefox");
        assert_eq!(display_name("xdg-desktop-por", b"/usr/lib/xdg-desktop-portal-wlr\0"), "xdg-desktop-portal-wlr");
        assert_eq!(display_name("xdg-desktop-por", b""), "xdg-desktop-por");
    }

    #[test]
    fn per_core_cpu() {
        assert_eq!(proc_cpu_pct(Some(100), 150, 1200, 12), 50.0);
        assert_eq!(proc_cpu_pct(Some(0), 1200, 1200, 12), 1200.0); // all 12 cores busy
        assert_eq!(proc_cpu_pct(Some(100), 150, 0, 12), 0.0);
        assert_eq!(proc_cpu_pct(None, 150, 1200, 12), 0.0); // first sighting
    }

    #[test]
    fn vanished_pid_is_none() {
        assert!(read_process(i32::MAX).is_none());
    }

    #[test]
    fn passwd() {
        let u = parse_passwd("root:x:0:0::/root:/bin/bash\nmatt:x:1000:1000::/home/matt:/bin/zsh\n");
        assert_eq!(u.get(&1000).map(String::as_str), Some("matt"));
    }

    #[test]
    fn live_sample_includes_self() {
        let ps = ProcSampler::new().sample(0, 1);
        assert!(ps.iter().any(|p| p.pid == std::process::id() as i32));
    }
}
