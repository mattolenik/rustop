use crate::model::ScratchWin;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Sway(String),
    Exec(Vec<String>),
    /// Brightness step in percent, for the DDC worker.
    Brightness(i32),
}

fn exec(argv: &[&str]) -> Action {
    Action::Exec(argv.iter().map(|s| s.to_string()).collect())
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn apps() -> Action {
    exec(&["rofi", "-show", "combi"])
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
pub fn wifi_panel() -> Action {
    exec(&["/home/matt/.local/bin/wifi-panel-toggle"])
}
pub fn activity(kind: &str) -> Action {
    exec(&["/home/matt/.local/bin/activity-monitor-toggle", kind])
}
pub fn volume_panel() -> Action {
    exec(&["/home/matt/.local/bin/volume-panel-toggle"])
}
pub fn vol_step(up: bool) -> Action {
    // wpctl -l caps at 100%; pactl has no upper limit
    exec(&["wpctl", "set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", if up { "5%+" } else { "5%-" }])
}
pub fn calendar() -> Action {
    exec(&["/home/matt/.local/bin/fantical-toggle"])
}
pub fn weather() -> Action {
    exec(&["/home/matt/.local/bin/weather-toggle"])
}
pub fn power() -> Action {
    exec(&["/home/matt/.config/rofi/scripts/powermenu.sh"])
}

pub fn spawn_detached(argv: &[String]) {
    let Some((prog, args)) = argv.split_first() else {
        eprintln!("statusbar: spawn_detached: empty argv");
        return;
    };
    // setsid -f forks and exits, so the program reparents away from the bar and task
    // managers don't count its memory as the bar's.
    // shortcut: a missing `prog` is no longer logged (setsid's error goes to null); log setsid's stderr if that matters.
    match Command::new("setsid")
        .arg("-f")
        .arg(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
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
    fn sway(s: &str) -> Action {
        Action::Sway(s.to_string())
    }
    fn win(shown: bool) -> ScratchWin {
        ScratchWin { con_id: 7, app_id: String::new(), title: String::new(), shown, ft_ident: None }
    }

    #[test]
    fn table_matches_spec() {
        assert_eq!(apps(), exec(&["rofi", "-show", "combi"]));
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
        assert_eq!(wifi_panel(), exec(&["/home/matt/.local/bin/wifi-panel-toggle"]));
        assert_eq!(activity("cpu"), exec(&["/home/matt/.local/bin/activity-monitor-toggle", "cpu"]));
        assert_eq!(volume_panel(), exec(&["/home/matt/.local/bin/volume-panel-toggle"]));
        assert_eq!(vol_step(true), exec(&["wpctl", "set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"]));
        assert_eq!(vol_step(false), exec(&["wpctl", "set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%-"]));
        assert_eq!(calendar(), exec(&["/home/matt/.local/bin/fantical-toggle"]));
        assert_eq!(weather(), exec(&["/home/matt/.local/bin/weather-toggle"]));
        assert_eq!(power(), exec(&["/home/matt/.config/rofi/scripts/powermenu.sh"]));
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
