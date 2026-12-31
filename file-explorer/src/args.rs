//! The command line: `file-explorer [--new-window] [--select] [PATH…]`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rustop_common::dialog::files::absolute;

#[derive(Debug, PartialEq, Default)]
pub struct Launch {
    /// A window of its own, which takes nothing over from later launches.
    // Task 19 reads these two.
    #[allow(dead_code)]
    pub new_window: bool,
    /// Started by D-Bus for a call that says what to show.
    #[allow(dead_code)]
    pub service: bool,
    /// Show each path selected in its folder, also when it is a folder.
    pub select: bool,
    pub paths: Vec<PathBuf>,
}

/// `--` ends the options, and an option that is not known is a path: a file may be named so.
pub fn parse(args: impl Iterator<Item = OsString>, cwd: &Path) -> Launch {
    let mut launch = Launch::default();
    let mut options = true;
    for arg in args {
        match arg.to_str().filter(|_| options) {
            Some("--") => options = false,
            Some("--new-window") => launch.new_window = true,
            Some("--service") => launch.service = true,
            Some("--select") => launch.select = true,
            _ => launch.paths.push(absolute(&cwd.join(arg))),
        }
    }
    launch
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let parse = |args: &[&str]| parse(args.iter().map(OsString::from), "/home/m".as_ref());
        let paths = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(parse(&[]), Launch::default());
        assert_eq!(parse(&["--new-window", "a", "/b"]), Launch { new_window: true, paths: paths(&["/home/m/a", "/b"]), ..Default::default() });
        assert_eq!(parse(&["--select", "x"]), Launch { select: true, paths: paths(&["/home/m/x"]), ..Default::default() });
        assert_eq!(parse(&["--", "--odd"]), Launch { paths: paths(&["/home/m/--odd"]), ..Default::default() });
        assert_eq!(parse(&["--service"]), Launch { service: true, ..Default::default() });
        // After a path too, and what is no option is a path.
        assert_eq!(parse(&["a/../b/", "--select", "--what", "--", "--select"]), Launch { select: true, paths: paths(&["/home/m/b", "/home/m/--what", "/home/m/--select"]), ..Default::default() });
    }
}
