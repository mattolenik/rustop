//! Launch actions: web search URL, detached spawns, sway focus commands.
use crate::commands::path_dirs;
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

type Env = HashMap<OsString, OsString>;

/// Set by systemd for the daemon's own unit; children launched from sway never had them.
const SERVICE_VARS: [&str; 6] =
    ["INVOCATION_ID", "JOURNAL_STREAM", "SYSTEMD_EXEC_PID", "MANAGERPID", "MEMORY_PRESSURE_WATCH", "MEMORY_PRESSURE_WRITE"];

/// `KEY=VALUE\0…` as in `/proc/<pid>/environ`; entries without `=` are skipped.
fn parse_environ(bytes: &[u8]) -> Env {
    let os = |b: &[u8]| std::ffi::OsStr::from_bytes(b).to_os_string();
    bytes
        .split(|b| *b == 0)
        .filter_map(|e| e.iter().position(|b| *b == b'=').filter(|&i| i > 0).map(|i| (os(&e[..i]), os(&e[i + 1..]))))
        .collect()
}

/// Sway's pid from its socket path `…/sway-ipc.<uid>.<pid>.sock`.
fn sway_pid(sock: &str) -> Option<u32> {
    let name = sock.rsplit('/').next()?.strip_prefix("sway-ipc.")?.strip_suffix(".sock")?;
    name.split_once('.')?.1.parse().ok()
}

/// Sway's environment (what rofi's children saw), plus the daemon's variables sway set after
/// it started (WAYLAND_DISPLAY, SWAYSOCK, DISPLAY…), minus the service's own.
fn merge(sway: Env, own: impl Iterator<Item = (OsString, OsString)>) -> Env {
    let mut env: Env = own.filter(|(k, _)| !SERVICE_VARS.iter().any(|v| k == v)).collect();
    env.extend(sway);
    env
}

/// The environment for launched apps and the command index, read once from sway's process;
/// the daemon's own if that is unreadable.
pub fn child_env() -> &'static Env {
    static ENV: OnceLock<Env> = OnceLock::new();
    ENV.get_or_init(|| {
        let sock = std::env::var("SWAYSOCK").unwrap_or_default();
        match sway_pid(&sock).and_then(|p| std::fs::read(format!("/proc/{p}/environ")).ok()) {
            Some(b) => merge(parse_environ(&b), std::env::vars_os()),
            None => {
                eprintln!("woodhouse: can't read sway's environment (SWAYSOCK={sock:?}); apps get the daemon's");
                std::env::vars_os().collect()
            }
        }
    })
}

/// PATH of `child_env`.
pub fn child_path() -> String {
    child_env().get(std::ffi::OsStr::new("PATH")).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

const SCOPE: [&str; 6] = ["systemd-run", "--user", "--scope", "--quiet", "--collect", "--"];

/// Whether `systemd-run --user --scope` works here; probed once, the failure logged once.
pub fn scope_ok() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| {
        let ok = Command::new(SCOPE[0])
            .args(&SCOPE[1..])
            .arg("true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            eprintln!("woodhouse: systemd-run --user --scope unavailable; launched apps stay in the daemon's cgroup");
        }
        ok
    })
}

pub fn web_url(query: &str) -> String {
    let mut s = String::from("https://duckduckgo.com/?q=");
    for b in query.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

pub fn focus_cmd(con_id: i64, hidden: bool) -> String {
    let verb = if hidden { "scratchpad show" } else { "focus" };
    format!("[con_id={con_id}] {verb}")
}

/// `setsid [systemd-run --user --scope …] prog args…` with null stdio and `~/.local/bin` on
/// PATH, from a thread that then reaps it. The scope keeps the app alive when the daemon's
/// unit stops. Errors are logged.
fn spawn(args: Vec<String>, cwd: Option<&Path>) {
    let cwd = cwd.map(Path::to_path_buf);
    std::thread::spawn(move || {
        let scope = if scope_ok() { &SCOPE[..] } else { &[] };
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
        let dirs = path_dirs(&child_path(), &home);
        let mut cmd = Command::new("setsid");
        cmd.env_clear().envs(child_env()).args(scope).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Ok(p) = std::env::join_paths(dirs) {
            cmd.env("PATH", p);
        }
        if let Some(c) = cwd {
            cmd.current_dir(c);
        }
        // Reap the child so exited apps don't linger as zombies of the daemon.
        match cmd.spawn() {
            Ok(mut child) => drop(child.wait()),
            Err(e) => eprintln!("woodhouse: spawn {args:?} failed: {e}"),
        }
    });
}

pub fn spawn_shell(cmdline: &str, cwd: Option<&Path>) {
    spawn(vec!["sh".into(), "-c".into(), cmdline.into()], cwd);
}

pub fn spawn_argv(argv: &[String]) {
    if !argv.is_empty() {
        spawn(argv.to_vec(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_url_encodes() {
        assert_eq!(web_url("!w a&b \"c\" ;"), "https://duckduckgo.com/?q=%21w%20a%26b%20%22c%22%20%3B");
    }

    #[test]
    fn web_url_unicode() {
        assert_eq!(web_url("café"), "https://duckduckgo.com/?q=caf%C3%A9");
    }

    #[test]
    fn spawn_shell_runs_in_own_scope() {
        let f = std::env::temp_dir().join(format!("wh-spawn-{}", std::process::id()));
        let _ = std::fs::remove_file(&f);
        spawn_shell(&format!("cat /proc/self/cgroup > '{}.tmp' && mv '{0}.tmp' '{0}'", f.display()), None);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !f.exists() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let cg = std::fs::read_to_string(&f);
        let _ = std::fs::remove_file(&f);
        let cg = cg.expect("spawned command ran");
        if scope_ok() {
            assert!(cg.trim_end().ends_with(".scope") && cg.contains("/run-"), "{cg}");
            assert_ne!(cg, std::fs::read_to_string("/proc/self/cgroup").unwrap());
        }
    }

    #[test]
    fn environ_parsed() {
        let env = parse_environ(b"A=1\0B=x=y\0junk\0=v\0E=\0");
        let get = |k: &str| env.get(std::ffi::OsStr::new(k)).map(|v| v.to_str().unwrap());
        assert_eq!((get("A"), get("B"), get("E"), env.len()), (Some("1"), Some("x=y"), Some(""), 3));
    }

    #[test]
    fn sway_pid_from_socket() {
        assert_eq!(sway_pid("/run/user/1000/sway-ipc.1000.3078900.sock"), Some(3078900));
        assert_eq!(sway_pid("/run/user/1000/wayland-1"), None);
        assert_eq!(sway_pid(""), None);
    }

    #[test]
    fn sway_env_wins_service_vars_dropped() {
        let os = |k: &str, v: &str| (OsString::from(k), OsString::from(v));
        let sway: Env = [os("PATH", "/a:/b"), os("SSH_AUTH_SOCK", "/s")].into();
        let own = [os("PATH", "/usr/bin"), os("WAYLAND_DISPLAY", "wayland-1"), os("INVOCATION_ID", "x")];
        let env = merge(sway, own.into_iter());
        let want: Env = [os("PATH", "/a:/b"), os("SSH_AUTH_SOCK", "/s"), os("WAYLAND_DISPLAY", "wayland-1")].into();
        assert_eq!(env, want);
    }

    #[test]
    fn focus_cmds() {
        assert_eq!(focus_cmd(7, true), "[con_id=7] scratchpad show");
        assert_eq!(focus_cmd(7, false), "[con_id=7] focus");
    }
}
