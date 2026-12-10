mod actions;
mod apps;
mod calc;
mod clipboard;
mod commands;
mod emoji;
mod files;
mod config;
mod ctl;
mod daemon;
mod history;
mod icons;
mod launcher;
mod lock;
mod matcher;
mod results;
mod sway;
mod switcher;
mod system;
#[cfg(test)]
mod test_util;
mod theme;
mod thumbs;
mod ui;
mod watch;
mod windows;
mod wl;

use smithay_client_toolkit::reexports::calloop::channel;
use std::path::PathBuf;
use std::sync::mpsc;

const USAGE: &str = "usage: woodhouse daemon | apps | clipboard | windows [--prev] | dmenu [-p PROMPT]";

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["daemon"] => {
            let dir = std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            // One daemon per compositor: a second sway (the VNC desktop) shares XDG_RUNTIME_DIR.
            let lock_name = format!("woodhouse-{}.lock", ctl::display_tag(&std::env::var("WAYLAND_DISPLAY").unwrap_or_default()));
            let Some(_lock) = lock::acquire(&dir.join(lock_name))? else {
                return Ok(());
            };
            let (tx, updates) = channel::channel::<daemon::Msg>();
            ctl::listen(&ctl::socket_path(), tx.clone())?;
            sway::worker::spawn(tx.clone());
            let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
            let path = std::env::var("PATH").unwrap_or_default();
            let watch_poke = watch::spawn(apps::app_dirs(), commands::path_dirs(&path, &home), tx.clone());
            let (icon_req, icon_rx) = mpsc::channel::<String>();
            icons::spawn_loader(icon_rx, tx.clone());
            let state = history::state_dir();
            calc::warm();
            system::probe_hibernate();
            calc::fetch_rates();
            let cfg = config::load(&config::path());
            let clip_dir = state.join("clipboard");
            let clips = clipboard::Store::load(&clip_dir, cfg.clipboard, clipboard::now_ms());
            let clip_saver = clipboard::spawn_writer(clip_dir);
            let d = daemon::Daemon::new(history::History::load(&state), Some(state), cfg.recent_items_count)
                .with_clipboard(clips, Some(clip_saver))
                .with_snippets(cfg.snippets);
            return wl::run(d, updates, tx, watch_poke, icon_req).map_err(std::io::Error::other);
        }
        ["apps"] | ["clipboard"] | ["windows"] | ["windows", "--prev"] => {
            let cmd = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                ["apps"] => ctl::Cmd::Apps,
                ["clipboard"] => ctl::Cmd::Clipboard,
                ["windows"] => ctl::Cmd::Windows,
                _ => ctl::Cmd::WindowsPrev,
            };
            if let Err(e) = ctl::send(&ctl::socket_path(), cmd) {
                eprintln!("woodhouse: {e}");
                std::process::exit(1);
            }
        }
        ["dmenu"] | ["dmenu", "-p", _] => {
            use std::io::{Read, Write};
            let prompt = args.get(2).cloned().unwrap_or_default();
            let mut input = Vec::new();
            std::io::stdin().read_to_end(&mut input)?;
            match ctl::dmenu(&ctl::socket_path(), &prompt, &input) {
                Ok(Some(line)) => {
                    let mut out = std::io::stdout();
                    writeln!(out, "{line}")?;
                    out.flush()?;
                }
                Ok(None) => std::process::exit(1),
                Err(e) => {
                    eprintln!("woodhouse: {e}");
                    std::process::exit(1);
                }
            }
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
    Ok(())
}
