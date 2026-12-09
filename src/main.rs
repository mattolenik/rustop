#[allow(dead_code)] // used from Task 9
mod actions;
#[allow(dead_code)] // used from Task 6/7
mod apps;
#[allow(dead_code)] // used from Task 6/7/9
mod commands;
#[allow(dead_code)] // used from Task 3
mod daemon;
#[allow(dead_code)] // used from Task 9
mod history;
#[allow(dead_code)] // used from Task 2
mod icons;
mod lock;
#[allow(dead_code)] // used from Task 9
mod matcher;
#[allow(dead_code)] // used from Task 9
mod results;
#[allow(dead_code)] // used from Task 10
mod sway;
#[cfg(test)]
mod test_util;
#[allow(dead_code)] // used from Task 4
mod theme;
#[allow(dead_code)] // used from Task 10
mod watch;
#[allow(dead_code)] // used from Task 6/7/9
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
        // Task 8 wires these to the daemon.
        ["apps"] | ["windows"] | ["windows", "--prev"] => println!("woodhouse: {}", args.join(" ")),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
    Ok(())
}
