mod fmt;
mod kill;
mod lock;
mod procs;
mod sway_focus;
mod sysinfo;
mod theme;
mod tree;
mod ui;
mod view;

use std::path::PathBuf;
use view::{SortSpec, parse_sort};

const APP_ID: &str = "me.olenik.activity-monitor";
const USAGE: &str = "usage: activity-monitor [--sort cpu|mem|name|pid]";

/// The initial sort from `--sort <key>` or `--sort=<key>`; name by default.
fn sort_from_args(args: &[String]) -> Result<SortSpec, String> {
    let mut sort = SortSpec::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let value = match arg.strip_prefix("--sort=") {
            Some(v) => v,
            None if arg == "--sort" => it.next().ok_or("--sort needs a value")?,
            None => return Err(format!("unknown argument: {arg}")),
        };
        sort = parse_sort(value).ok_or_else(|| format!("unknown sort: {value}"))?;
    }
    Ok(sort)
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let sort = sort_from_args(&args).unwrap_or_else(|e| {
        eprintln!("activity-monitor: {e}\n{USAGE}");
        std::process::exit(2);
    });

    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let _lock = match lock::acquire(&dir.join("activity-monitor.lock")) {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(()), // another instance is running
        Err(e) => {
            eprintln!("activity-monitor: cannot take lock: {e}");
            std::process::exit(1);
        }
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Activity Monitor")
            .with_app_id(APP_ID)
            .with_inner_size([640.0, 1100.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Activity Monitor",
        options,
        Box::new(move |cc| Ok(Box::new(ui::App::new(cc, sort)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{SortKey, SortSpec};

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn sort_argument() {
        assert_eq!(sort_from_args(&args(&[])), Ok(SortSpec::default()));
        assert_eq!(sort_from_args(&args(&["--sort", "mem"])), Ok(SortSpec { key: SortKey::Mem, descending: true }));
        assert_eq!(sort_from_args(&args(&["--sort=cpu"])), Ok(SortSpec { key: SortKey::Cpu, descending: true }));
        assert!(sort_from_args(&args(&["--sort", "bogus"])).is_err());
        assert!(sort_from_args(&args(&["--sort"])).is_err());
        assert!(sort_from_args(&args(&["--frobnicate"])).is_err());
    }
}
