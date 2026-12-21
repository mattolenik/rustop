//! nmcli/iw invocations as data, and the runner that executes them.
//!
//! Passwords never go into `args`: they travel only on the child's stdin.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::process::{Child, Command, Output, Stdio};

#[derive(Debug, Clone, PartialEq)]
pub struct NmCmd {
    pub program: &'static str,
    pub args: Vec<String>,
    pub stdin: Option<String>,
}

fn nmcli(args: &[&str]) -> NmCmd {
    NmCmd {
        program: "nmcli",
        args: args.iter().map(|s| s.to_string()).collect(),
        stdin: None,
    }
}

fn yes_no(on: bool) -> &'static str {
    if on { "yes" } else { "no" }
}

// --- reads ---

pub fn wifi_list(rescan: bool) -> NmCmd {
    nmcli(&[
        "-t",
        "-f",
        "IN-USE,SSID,BSSID,FREQ,CHAN,SIGNAL,SECURITY",
        "device",
        "wifi",
        "list",
        "--rescan",
        yes_no(rescan),
    ])
}

pub fn connections() -> NmCmd {
    nmcli(&["-t", "-f", "NAME,UUID,TYPE,TIMESTAMP", "connection", "show"])
}

pub fn devices() -> NmCmd {
    nmcli(&["-t", "-f", "DEVICE,TYPE,STATE", "device"])
}

pub fn radio() -> NmCmd {
    nmcli(&["radio", "wifi"])
}

pub fn device_show(dev: &str) -> NmCmd {
    nmcli(&["-t", "device", "show", dev])
}

pub fn profile_ssid(uuid: &str) -> NmCmd {
    nmcli(&[
        "-t",
        "-g",
        "802-11-wireless.ssid",
        "connection",
        "show",
        "uuid",
        uuid,
    ])
}

/// The profile's own `key-mgmt` (`wpa-psk`, `sae`, `wpa-eap`, `none` for WEP…).
pub fn profile_key_mgmt(uuid: &str) -> NmCmd {
    nmcli(&[
        "-t",
        "-g",
        "802-11-wireless-security.key-mgmt",
        "connection",
        "show",
        "uuid",
        uuid,
    ])
}

/// The secret comes back on stdout, `-g` escaped (`\:` and `\\`).
pub fn get_psk(uuid: &str) -> NmCmd {
    nmcli(&[
        "-s",
        "-g",
        "802-11-wireless-security.psk",
        "connection",
        "show",
        "uuid",
        uuid,
    ])
}

pub fn iw_link(dev: &str) -> NmCmd {
    NmCmd {
        program: "iw",
        args: ["dev", dev, "link"].iter().map(|s| s.to_string()).collect(),
        stdin: None,
    }
}

// --- actions ---

pub fn up(uuid: &str) -> NmCmd {
    nmcli(&["--wait", "30", "connection", "up", "uuid", uuid])
}

pub fn connect_open(dev: &str, ssid: &str) -> NmCmd {
    nmcli(&[
        "--wait", "30", "device", "wifi", "connect", ssid, "ifname", dev,
    ])
}

/// Creates a profile without a secret; set it afterwards with [`set_psk`].
pub fn add_profile(dev: &str, ssid: &str, key_mgmt: &str) -> NmCmd {
    nmcli(&[
        "connection",
        "add",
        "type",
        "wifi",
        "ifname",
        dev,
        "con-name",
        ssid,
        "ssid",
        ssid,
        "wifi-sec.key-mgmt",
        key_mgmt,
        "connection.autoconnect",
        "no",
    ])
}

pub fn set_autoconnect(uuid: &str, on: bool) -> NmCmd {
    nmcli(&[
        "connection",
        "modify",
        "uuid",
        uuid,
        "connection.autoconnect",
        yes_no(on),
    ])
}

/// Sets the PSK through nmcli's interactive editor, which reads its commands
/// from stdin, so the password never appears in argv.
///
/// `set` without a value makes the editor prompt for it; the prompted line is
/// taken verbatim, while a one-line `set … <value>` trims surrounding spaces.
/// The stdin is line-oriented editor commands, so a password with a control
/// character (a newline could inject further commands) is refused, as is
/// anything outside WPA's 8–63 characters or 64 hex digits.
pub fn set_psk(uuid: &str, pw: &str) -> Result<NmCmd, String> {
    if pw.chars().any(char::is_control) {
        return Err("The password can't contain control characters".to_string());
    }
    // An empty value at the editor prompt would clear the saved secret.
    let n = pw.chars().count();
    let hex_key = n == 64 && pw.chars().all(|c| c.is_ascii_hexdigit());
    if !(8..=63).contains(&n) && !hex_key {
        return Err("The password must be 8 to 63 characters".to_string());
    }
    let mut c = nmcli(&["connection", "edit", "uuid", uuid]);
    c.stdin = Some(format!(
        "set 802-11-wireless-security.psk\n{pw}\nsave persistent\nquit\n"
    ));
    Ok(c)
}

pub fn delete(uuid: &str) -> NmCmd {
    nmcli(&["connection", "delete", "uuid", uuid])
}

pub fn disconnect(dev: &str) -> NmCmd {
    nmcli(&["device", "disconnect", dev])
}

pub fn set_radio(on: bool) -> NmCmd {
    nmcli(&["radio", "wifi", if on { "on" } else { "off" }])
}

// --- runner ---

/// Run a command: stdout on success, a one-line error otherwise.
pub fn run(c: &NmCmd) -> Result<String, String> {
    run_unless(c, None)
}

/// The error of a command killed by [`run_unless`]'s `stop`.
pub const STOPPED: &str = "Stopped";

/// [`run`], but the command is killed as soon as `stop` returns true.
pub fn run_unless(c: &NmCmd, stop: Option<&dyn Fn() -> bool>) -> Result<String, String> {
    let mut cmd = Command::new(c.program);
    cmd.args(&c.args)
        .stdin(if c.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    english_messages(&mut cmd, std::env::var_os("LC_ALL"));
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    if let Some(input) = &c.stdin {
        // Dropping the handle closes the pipe so the child sees EOF.
        if let Some(mut pipe) = child.stdin.take() {
            // A write error (child exited early) shows up in its exit status.
            let _ = pipe.write_all(input.as_bytes());
        }
    }
    let out = match stop {
        None => child.wait_with_output(),
        Some(stop) => wait_unless(child, stop),
    }
    .map_err(|e| e.to_string())?;
    if !out.status.success() && stop.is_some_and(|s| s()) {
        return Err(STOPPED.to_string());
    }
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr);
    if out.status.success() {
        // The interactive editor exits 0 even when `save` fails.
        if is_edit(c)
            && let Some(e) = edit_failed(&stderr)
        {
            return Err(e);
        }
        return Ok(stdout);
    }
    Err(error_line(&stderr, &stdout, out.status.code()))
}

/// `Child::wait_with_output`, killing the child once `stop` returns true.
fn wait_unless(mut child: Child, stop: &dyn Fn() -> bool) -> std::io::Result<Output> {
    fn drain(pipe: Option<impl Read>) -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    }
    let (out, err) = (child.stdout.take(), child.stderr.take());
    std::thread::scope(|s| {
        // Read both pipes meanwhile, so a full one can't stall the child.
        let out = s.spawn(move || drain(out));
        let err = s.spawn(move || drain(err));
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if stop() {
                let _ = child.kill();
                break child.wait()?;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        Ok(Output {
            status,
            stdout: out.join().unwrap_or_default(),
            stderr: err.join().unwrap_or_default(),
        })
    })
}

/// Error text is matched in English (`parse_added_uuid`, `is_secret_failure`,
/// the NetworkManager-down mapping, device states), so messages are forced to
/// the C locale. The character set is left alone so SSIDs still decode; an
/// `LC_ALL` (which would override `LC_MESSAGES`) is moved to `LC_CTYPE`.
pub fn english_messages(cmd: &mut Command, lc_all: Option<OsString>) {
    if let Some(v) = lc_all.filter(|v| !v.is_empty()) {
        cmd.env_remove("LC_ALL").env("LC_CTYPE", v);
    }
    cmd.env("LC_MESSAGES", "C").env("LANGUAGE", "C");
}

fn is_edit(c: &NmCmd) -> bool {
    c.program == "nmcli"
        && c.args.get(..2) == Some(&["connection".to_string(), "edit".to_string()][..])
}

/// The first `Error:` line of a `connection edit` run's stderr, prefix removed.
fn edit_failed(stderr: &str) -> Option<String> {
    stderr
        .lines()
        .map(str::trim)
        .find_map(|l| l.strip_prefix("Error:"))
        .map(|e| e.trim().to_string())
}

fn error_line(stderr: &str, stdout: &str, code: Option<i32>) -> String {
    let text = if stderr.trim().is_empty() {
        stdout
    } else {
        stderr
    };
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let line = line.strip_prefix("Error: ").unwrap_or(line);
    let lower = line.to_ascii_lowercase();
    if lower.contains("could not be found") || lower.contains("connection refused") {
        return "NetworkManager isn't running".to_string();
    }
    if line.is_empty() {
        return match code {
            Some(n) => format!("exited with status {n}"),
            None => "killed by a signal".to_string(),
        };
    }
    line.to_string()
}

/// The UUID in `Connection 'x' (<uuid>) successfully added.`
pub fn parse_added_uuid(out: &str) -> Option<String> {
    let line = out.lines().find(|l| l.contains("successfully added"))?;
    let (_, rest) = line.rsplit_once('(')?;
    let (uuid, _) = rest.split_once(')')?;
    let ok = uuid.len() == 36 && uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    ok.then(|| uuid.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_unless_kills_on_stop_and_otherwise_runs() {
        let sh = |script: &str| NmCmd {
            program: "sh",
            args: vec!["-c".into(), script.into()],
            stdin: None,
        };
        let t = std::time::Instant::now();
        let r = run_unless(&sh("sleep 5"), Some(&|| true));
        assert_eq!(r, Err(STOPPED.to_string()));
        assert!(t.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(
            run_unless(&sh("echo hi"), Some(&|| false)),
            Ok("hi\n".into())
        );
    }

    fn all_text_builders(pw: &str) -> Vec<NmCmd> {
        vec![
            wifi_list(true),
            connections(),
            devices(),
            radio(),
            device_show("wlan0"),
            profile_ssid("u"),
            profile_key_mgmt("u"),
            get_psk("u"),
            iw_link("wlan0"),
            up("u"),
            connect_open("wlan0", "net"),
            add_profile("wlan0", "net", "wpa-psk"),
            set_autoconnect("u", true),
            set_psk("u", pw).unwrap(),
            delete("u"),
            disconnect("wlan0"),
            set_radio(true),
        ]
    }

    #[test]
    fn password_never_in_args() {
        let c = set_psk("u", "s3cret pw").unwrap();
        assert!(c.args.iter().all(|a| !a.contains("s3cret")));
        assert!(c.stdin.as_deref().unwrap().contains("s3cret pw"));

        for c in all_text_builders("s3cret12") {
            assert!(
                c.args.iter().all(|a| !a.contains("s3cret")),
                "password in argv of {c:?}"
            );
        }
        let c = set_psk("u", "s3cret12").unwrap();
        assert!(c.stdin.as_deref().unwrap().contains("s3cret12"));
    }

    #[test]
    fn set_psk_rejects_control_chars() {
        // Long enough that only the control character can be the reason.
        for pw in [
            "a\nb",
            "a\rb",
            "a\u{7f}b",
            "abcd\nefgh",
            "abcd\refgh",
            "abcd\u{7f}efgh",
        ] {
            let err = set_psk("u", pw).expect_err(pw);
            if pw.len() >= 8 {
                assert!(err.contains("control"), "{pw:?}: {err}");
            }
        }
        let c = set_psk("u", "  xxxxxxxx  ").unwrap();
        assert_eq!(
            c.stdin.as_deref(),
            Some("set 802-11-wireless-security.psk\n  xxxxxxxx  \nsave persistent\nquit\n")
        );
    }

    #[test]
    fn set_psk_rejects_invalid_lengths() {
        let hex64 = "0123456789abcdef".repeat(4);
        let bad = [String::new(), "x".repeat(7), "g".repeat(64), "x".repeat(65)];
        for pw in &bad {
            assert!(set_psk("u", pw).is_err(), "{pw:?} accepted");
        }
        for pw in ["x".repeat(8), "x".repeat(63), hex64] {
            assert!(set_psk("u", &pw).is_ok(), "{pw:?} rejected");
        }
    }

    #[test]
    fn edit_errors_detected() {
        let failed = "Error: Failed to save 'wifi-panel-test-probe' \
            (a35015a3-8ead-49df-8f2e-0f1345ab0105) connection: \
            802-11-wireless-security.psk: property is invalid\n";
        assert_eq!(
            edit_failed(failed).as_deref(),
            Some(
                "Failed to save 'wifi-panel-test-probe' \
                 (a35015a3-8ead-49df-8f2e-0f1345ab0105) connection: \
                 802-11-wireless-security.psk: property is invalid"
            )
        );
        let ok = "Connection 'wifi-panel-test-probe' \
            (a35015a3-8ead-49df-8f2e-0f1345ab0105) successfully updated.\n";
        assert_eq!(edit_failed(ok), None);
        assert!(is_edit(&set_psk("u", "password").unwrap()));
        assert!(!is_edit(&delete("u")));
    }

    #[test]
    fn devices_reads_state() {
        assert_eq!(devices().args[2], "DEVICE,TYPE,STATE");
    }

    #[test]
    fn added_uuid() {
        assert_eq!(
            parse_added_uuid(
                "Connection 'x' (0f8b5c32-1111-2222-3333-444455556666) successfully added.\n"
            )
            .as_deref(),
            Some("0f8b5c32-1111-2222-3333-444455556666")
        );
        assert_eq!(parse_added_uuid("garbage\n"), None);
    }

    #[test]
    fn run_reports_spawn_failure() {
        let r = run(&NmCmd {
            program: "/nonexistent/nmcli",
            args: vec![],
            stdin: None,
        });
        assert!(r.is_err());
    }

    fn sh(script: &str) -> NmCmd {
        NmCmd {
            program: "sh",
            args: vec!["-c".into(), script.into()],
            stdin: None,
        }
    }

    #[test]
    fn run_uses_english_messages() {
        let out = run(&sh(
            "printf '%s|%s|%s' \"$LC_MESSAGES\" \"$LANGUAGE\" \"${LC_ALL-unset}\"",
        ))
        .unwrap();
        assert_eq!(out, "C|C|unset");
    }

    #[test]
    fn lc_all_moves_to_ctype() {
        // LC_ALL would override LC_MESSAGES; its character set must survive.
        let c = sh("printf '%s|%s|%s' \"$LC_CTYPE\" \"$LC_MESSAGES\" \"${LC_ALL-unset}\"");
        let mut cmd = Command::new(c.program);
        cmd.args(&c.args);
        english_messages(&mut cmd, Some("de_DE.UTF-8".into()));
        let out = cmd.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "de_DE.UTF-8|C|unset");
    }

    /// Deletes the test profile on every path, including a failed assertion.
    struct Cleanup(String);

    impl Drop for Cleanup {
        fn drop(&mut self) {
            if let Err(e) = run(&delete(&self.0)) {
                eprintln!("cleanup: could not delete {}: {e}", self.0);
            }
        }
    }

    /// Live: creates (autoconnect off), edits and deletes a throwaway profile.
    #[test]
    #[ignore]
    fn psk_roundtrip_tricky() {
        let ssid = format!("wifi-panel-test-{}", std::process::id());
        let dev = run(&devices())
            .ok()
            .and_then(|o| crate::nm::wifi_device(&o))
            .map(|d| d.name)
            .unwrap_or_else(|| "wlan0".to_string());
        let out = run(&add_profile(&dev, &ssid, "wpa-psk")).expect("add profile");
        let uuid = parse_added_uuid(&out).expect("uuid in add output");
        let _guard = Cleanup(uuid.clone());

        for pw in [
            "  lead and trail  ",
            "has # hash",
            "q\"uote's",
            "pässwörd",
            "co:lon\\back1",
        ] {
            set_psk(&uuid, pw)
                .and_then(|c| run(&c))
                .unwrap_or_else(|e| panic!("set {pw:?}: {e}"));
            let out = run(&get_psk(&uuid)).expect("get psk");
            let got = crate::terse::split(out.strip_suffix('\n').unwrap_or(&out)).join(":");
            assert_eq!(got, pw, "round trip of {pw:?}");
            // The exact path a failed password update restores from.
            assert_eq!(
                crate::connect::old_psk_from_output(&out).as_deref(),
                Some(pw),
                "restore path for {pw:?}"
            );
        }

        // A PSK NM rejects (63 chars but 126 bytes): the editor exits 0, but
        // `run` must report the failure.
        let long = "ä".repeat(63);
        let err = run(&set_psk(&uuid, &long).unwrap()).expect_err("invalid psk saved");
        assert!(err.contains("property is invalid"), "{err}");
    }
}
