use crate::model::ScratchWin;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Sway(String),
    Exec(Vec<String>),
    /// Brightness step in percent, for the DDC worker.
    Brightness(i32),
    /// Run a popup's toggle script; the window it opens is moved centred under bar x `center`,
    /// kept inside a bar `right` px wide.
    Popup { argv: Vec<String>, app_id: String, center: f32, right: f32 },
    Tray(crate::tray::Cmd),
    /// A drag in rearrange mode ended: write the layout to its file.
    SaveLayout,
}

/// `~/.local/bin/<name>-toggle args…`, whose window has app id `me.olenik.<name>`.
fn popup(name: &str, args: &[&str], center: f32, right: f32) -> Action {
    let mut argv = vec![format!("/home/matt/.local/bin/{name}-toggle")];
    argv.extend(args.iter().map(|s| s.to_string()));
    Action::Popup { argv, app_id: format!("me.olenik.{name}"), center, right }
}

pub fn exec(argv: &[&str]) -> Action {
    Action::Exec(argv.iter().map(|s| s.to_string()).collect())
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn apps() -> Action {
    exec(&["/home/matt/.local/bin/woodhouse", "apps"])
}
pub fn ws_switch(name: &str) -> Action {
    Action::Sway(format!("workspace {}", quoted(name)))
}
pub fn ws_move_here(name: &str) -> Action {
    Action::Sway(format!("move container to workspace {}", quoted(name)))
}
pub fn ws_prev() -> Action {
    Action::Sway("workspace prev_on_output".into())
}
pub fn ws_next() -> Action {
    Action::Sway("workspace next_on_output".into())
}
pub fn ws_new(take: bool) -> Action {
    let script = "/home/matt/.config/sway/scripts/new-workspace.sh";
    if take { exec(&[script, "move"]) } else { exec(&[script]) }
}
pub fn scratch_click(w: &ScratchWin) -> Action {
    let verb = if w.shown { "focus" } else { "scratchpad show" };
    Action::Sway(format!("[con_id={}] {verb}", w.con_id))
}
pub fn scratch_restore(w: &ScratchWin) -> Action {
    let verb = if w.shown { "floating disable" } else { "scratchpad show, floating disable" };
    Action::Sway(format!("[con_id={}] {verb}", w.con_id))
}
pub fn wifi_panel(center: f32, right: f32) -> Action {
    popup("wifi-panel", &[], center, right)
}
pub fn activity(kind: &str, center: f32, right: f32) -> Action {
    popup("activity-monitor", &[kind], center, right)
}
pub fn bluetooth_panel(center: f32, right: f32) -> Action {
    popup("bluetooth-panel", &[], center, right)
}
pub fn airdrop_panel(center: f32, right: f32) -> Action {
    popup("airdrop-panel", &[], center, right)
}
pub fn volume_panel(center: f32, right: f32) -> Action {
    popup("volume-panel", &[], center, right)
}
pub fn brightness_panel(center: f32, right: f32) -> Action {
    popup("brightness-panel", &[], center, right)
}
pub fn maccel_panel(center: f32, right: f32) -> Action {
    popup("maccel-panel", &[], center, right)
}
pub fn blueferry_panel(center: f32, right: f32) -> Action {
    popup("blueferry-panel", &[], center, right)
}
pub fn signal_panel(center: f32, right: f32) -> Action {
    popup("signal-panel", &[], center, right)
}
pub fn theme_panel(center: f32, right: f32) -> Action {
    popup("theme-panel", &[], center, right)
}
pub fn vol_step(up: bool) -> Action {
    // wpctl -l caps at 100%; pactl has no upper limit
    exec(&["wpctl", "set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", if up { "5%+" } else { "5%-" }])
}
pub fn calendar(center: f32, right: f32) -> Action {
    popup("fantical", &[], center, right)
}
pub fn weather(center: f32, right: f32) -> Action {
    popup("weather", &[], center, right)
}
pub fn about_computer(center: f32, right: f32) -> Action {
    popup("about-computer", &[], center, right)
}
/// The settings app, on `page` if given. It is a window of its own, not a popup under the bar.
pub fn settings(page: Option<&str>) -> Action {
    let argv: Vec<&str> = ["/home/matt/.local/bin/system-settings"].into_iter().chain(page).collect();
    exec(&argv)
}

/// Toggles the notifications panel (`dnd`: do-not-disturb) over D-Bus; the panel places itself.
pub fn notifications(dnd: bool) -> Action {
    let script = "/home/matt/.local/bin/notifications-toggle";
    if dnd { exec(&[script, "dnd"]) } else { exec(&[script]) }
}

pub fn spawn_detached(argv: &[String]) {
    let Some((prog, args)) = argv.split_first() else {
        eprintln!("statusbar: spawn_detached: empty argv");
        return;
    };
    // setsid -f forks and exits, so the program reparents away from the bar and task
    // managers don't count its memory as the bar's.
    // shortcut: a missing `prog` is no longer logged (setsid's error goes to null); log setsid's stderr if that matters.
    let mut cmd = Command::new("setsid");
    cmd.arg("-f").arg(prog).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let (Some(path), Some(home)) = (std::env::var_os("PATH"), std::env::var_os("HOME")) {
        rustop_common::launch_env(&mut cmd, &path, home.as_ref());
    }
    match cmd.spawn() {
        // Reap on a throwaway thread so the child never lingers as a zombie.
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => eprintln!("statusbar: spawn {prog}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exec(v: &[&str]) -> Action {
        Action::Exec(v.iter().map(|s| s.to_string()).collect())
    }
    fn pop(argv: &[&str], app_id: &str) -> Action {
        let argv = argv.iter().map(|s| s.to_string()).collect();
        Action::Popup { argv, app_id: app_id.into(), center: 1.0, right: 2.0 }
    }
    fn sway(s: &str) -> Action {
        Action::Sway(s.to_string())
    }
    fn win(shown: bool) -> ScratchWin {
        ScratchWin { con_id: 7, app_id: String::new(), title: String::new(), shown, ft_ident: None }
    }

    #[test]
    fn table_matches_spec() {
        assert_eq!(apps(), exec(&["/home/matt/.local/bin/woodhouse", "apps"]));
        assert_eq!(ws_switch("3"), sway("workspace \"3\""));
        assert_eq!(ws_move_here("3"), sway("move container to workspace \"3\""));
        assert_eq!(ws_prev(), sway("workspace prev_on_output"));
        assert_eq!(ws_next(), sway("workspace next_on_output"));
        let nw = "/home/matt/.config/sway/scripts/new-workspace.sh";
        assert_eq!(ws_new(false), exec(&[nw]));
        assert_eq!(ws_new(true), exec(&[nw, "move"]));
        assert_eq!(scratch_click(&win(false)), sway("[con_id=7] scratchpad show"));
        assert_eq!(scratch_click(&win(true)), sway("[con_id=7] focus"));
        assert_eq!(scratch_restore(&win(false)), sway("[con_id=7] scratchpad show, floating disable"));
        assert_eq!(scratch_restore(&win(true)), sway("[con_id=7] floating disable"));
        let wifi = pop(&["/home/matt/.local/bin/wifi-panel-toggle"], "me.olenik.wifi-panel");
        assert_eq!(wifi_panel(1.0, 2.0), wifi);
        let act = pop(&["/home/matt/.local/bin/activity-monitor-toggle", "cpu"], "me.olenik.activity-monitor");
        assert_eq!(activity("cpu", 1.0, 2.0), act);
        let vol = pop(&["/home/matt/.local/bin/volume-panel-toggle"], "me.olenik.volume-panel");
        assert_eq!(volume_panel(1.0, 2.0), vol);
        let b = pop(&["/home/matt/.local/bin/brightness-panel-toggle"], "me.olenik.brightness-panel");
        assert_eq!(brightness_panel(1.0, 2.0), b);
        let m = pop(&["/home/matt/.local/bin/maccel-panel-toggle"], "me.olenik.maccel-panel");
        assert_eq!(maccel_panel(1.0, 2.0), m);
        let f = pop(&["/home/matt/.local/bin/blueferry-panel-toggle"], "me.olenik.blueferry-panel");
        assert_eq!(blueferry_panel(1.0, 2.0), f);
        assert_eq!(signal_panel(1.0, 2.0), pop(&["/home/matt/.local/bin/signal-panel-toggle"], "me.olenik.signal-panel"));
        assert_eq!(theme_panel(1.0, 2.0), pop(&["/home/matt/.local/bin/theme-panel-toggle"], "me.olenik.theme-panel"));
        assert_eq!(vol_step(true), exec(&["wpctl", "set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"]));
        assert_eq!(vol_step(false), exec(&["wpctl", "set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%-"]));
        assert_eq!(calendar(1.0, 2.0), pop(&["/home/matt/.local/bin/fantical-toggle"], "me.olenik.fantical"));
        assert_eq!(weather(1.0, 2.0), pop(&["/home/matt/.local/bin/weather-toggle"], "me.olenik.weather"));
        assert_eq!(about_computer(1.0, 2.0), pop(&["/home/matt/.local/bin/about-computer-toggle"], "me.olenik.about-computer"));
        assert_eq!(settings(Some("statusbar")), exec(&["/home/matt/.local/bin/system-settings", "statusbar"]));
        let bt = pop(&["/home/matt/.local/bin/bluetooth-panel-toggle"], "me.olenik.bluetooth-panel");
        assert_eq!(bluetooth_panel(1.0, 2.0), bt);
        let airdrop = pop(&["/home/matt/.local/bin/airdrop-panel-toggle"], "me.olenik.airdrop-panel");
        assert_eq!(airdrop_panel(1.0, 2.0), airdrop);
        assert_eq!(notifications(false), Action::Exec(vec!["/home/matt/.local/bin/notifications-toggle".into()]));
        assert_eq!(notifications(true), Action::Exec(vec!["/home/matt/.local/bin/notifications-toggle".into(), "dnd".into()]));
    }

    #[test]
    fn workspace_name_quotes_escaped() {
        assert_eq!(ws_switch("a\"b"), sway("workspace \"a\\\"b\""));
        assert_eq!(ws_switch("a\\b"), sway("workspace \"a\\\\b\""));
    }

    #[test]
    fn spawn_detached_is_safe() {
        spawn_detached(&[]);
        spawn_detached(&["/nonexistent/x".into()]);
        spawn_detached(&["true".into()]);
    }
}
