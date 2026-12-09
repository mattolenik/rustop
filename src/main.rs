#[allow(dead_code)] // spawn_* used from Task 10
mod actions;
#[allow(dead_code)] // scan/app_dirs used from Task 10
mod apps;
#[allow(dead_code)] // path_dirs used from Task 10
mod commands;
#[allow(dead_code)] // listen used from Task 10
mod ctl;
#[allow(dead_code)] // used from Task 10
mod daemon;
#[allow(dead_code)] // load/state_dir used from Task 10
mod history;
#[allow(dead_code)] // Key constructed by the UI, used from Task 10
mod launcher;
#[allow(dead_code)] // used from Task 2
mod icons;
mod lock;
mod matcher;
mod results;
#[allow(dead_code)] // used from Task 10
mod sway;
mod switcher;
#[cfg(test)]
mod test_util;
#[allow(dead_code)] // used from Task 4
mod theme;
#[allow(dead_code)] // used from Task 10
mod watch;
mod windows;

use std::path::PathBuf;

const USAGE: &str = "usage: woodhouse daemon | apps | windows [--prev]";

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["daemon"] => {
            let dir = std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            let Some(_lock) = lock::acquire(&dir.join("woodhouse.lock"))? else {
                return Ok(());
            };
            println!("woodhouse: daemon stub");
        }
        ["apps"] | ["windows"] | ["windows", "--prev"] => {
            let cmd = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                ["apps"] => ctl::Cmd::Apps,
                ["windows"] => ctl::Cmd::Windows,
                _ => ctl::Cmd::WindowsPrev,
            };
            if let Err(e) = ctl::send(&ctl::socket_path(), cmd) {
                eprintln!("woodhouse: {e}");
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
    Ok(())
}
