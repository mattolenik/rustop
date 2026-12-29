//! Launch actions: web search URL, detached spawns, sway focus commands.
use crate::commands::path_dirs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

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

/// `setsid --fork [systemd-run --user --scope …] prog args…` with the daemon's (sway's)
/// environment, null stdio, `~/.local/bin` on PATH and rustop's dialog shims before it. `--fork` makes setsid exit at once, so
/// the app is orphaned to init instead of staying the daemon's child; the scope gives it its own
/// cgroup instead of the daemon's. Errors are logged.
fn spawn(args: Vec<String>, cwd: Option<&Path>) {
    let cwd = cwd.map(Path::to_path_buf);
    std::thread::spawn(move || {
        let scope = if scope_ok() { &SCOPE[..] } else { &[] };
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
        let dirs = path_dirs(&std::env::var("PATH").unwrap_or_default(), &home);
        let mut cmd = Command::new("setsid");
        cmd.arg("--fork").args(scope).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Ok(p) = std::env::join_paths(dirs) {
            cmd.env("PATH", &p);
            rustop_common::launch_env(&mut cmd, &p, &home);
        }
        if let Some(c) = cwd {
            cmd.current_dir(c);
        }
        // Reap setsid itself, which exits as soon as it has forked the app off.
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
    fn spawn_shell_is_disowned_in_own_scope() {
        let f = std::env::temp_dir().join(format!("wh-spawn-{}", std::process::id()));
        let _ = std::fs::remove_file(&f);
        spawn_shell(&format!("{{ echo $PPID; cat /proc/self/cgroup; }} > '{}.tmp' && mv '{0}.tmp' '{0}'", f.display()), None);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !f.exists() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let out = std::fs::read_to_string(&f);
        let _ = std::fs::remove_file(&f);
        let out = out.expect("spawned command ran");
        let (ppid, cg) = out.split_once('\n').expect("ppid line");
        assert_ne!(ppid, std::process::id().to_string(), "still our child");
        if scope_ok() {
            assert!(cg.trim_end().ends_with(".scope") && cg.contains("/run-"), "{cg}");
            assert_ne!(cg, std::fs::read_to_string("/proc/self/cgroup").unwrap());
        }
    }

    #[test]
    fn focus_cmds() {
        assert_eq!(focus_cmd(7, true), "[con_id=7] scratchpad show");
        assert_eq!(focus_cmd(7, false), "[con_id=7] focus");
    }
}
