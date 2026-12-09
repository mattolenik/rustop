//! Launch actions: web search URL, detached spawns, sway focus commands.
use crate::commands::path_dirs;
use std::path::Path;
use std::process::{Command, Stdio};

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

/// `setsid prog args…` with null stdio and `~/.local/bin` on PATH; errors are logged.
fn spawn(args: &[&str], cwd: Option<&Path>) {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    let path = std::env::var("PATH").unwrap_or_default();
    let dirs = path_dirs(&path, &home);
    let mut cmd = Command::new("setsid");
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Ok(p) = std::env::join_paths(dirs) {
        cmd.env("PATH", p);
    }
    if let Some(c) = cwd {
        cmd.current_dir(c);
    }
    match cmd.spawn() {
        // Reap the child so exited apps don't linger as zombies of the daemon.
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => eprintln!("woodhouse: spawn {args:?} failed: {e}"),
    }
}

pub fn spawn_shell(cmdline: &str, cwd: Option<&Path>) {
    spawn(&["sh", "-c", cmdline], cwd);
}

pub fn spawn_argv(argv: &[String]) {
    if !argv.is_empty() {
        spawn(&argv.iter().map(String::as_str).collect::<Vec<_>>(), None);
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
    fn spawn_shell_runs() {
        let f = std::env::temp_dir().join(format!("wh-spawn-{}", std::process::id()));
        let _ = std::fs::remove_file(&f);
        spawn_shell(&format!("touch '{}'", f.display()), None);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !f.exists() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let ok = f.exists();
        let _ = std::fs::remove_file(&f);
        assert!(ok);
    }

    #[test]
    fn focus_cmds() {
        assert_eq!(focus_cmd(7, true), "[con_id=7] scratchpad show");
        assert_eq!(focus_cmd(7, false), "[con_id=7] focus");
    }
}
