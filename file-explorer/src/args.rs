//! The command line: `file-explorer [--new-window] [--select] [--service] [PATH…]`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rustop_common::dialog::files::absolute;

#[derive(Debug, PartialEq, Default)]
pub struct Launch {
    /// A window of its own, which takes nothing over from later launches.
    pub new_window: bool,
    /// Started by D-Bus for a call that says what to show.
    pub service: bool,
    /// Show each path selected in its folder, also when it is a folder.
    pub select: bool,
    pub paths: Vec<PathBuf>,
}

/// What the program starts itself with to draw an SVG (`svg`): no option of the command line, and nothing of a launch.
pub const DRAWS: &str = "--draw-svg-for-files";

/// How many pixels a side and which file, if all of the arguments are such a start's: that one, a number and a path.
pub fn draws(args: &[OsString]) -> Option<(u32, PathBuf)> {
    match args {
        [draws, side, path] if draws == DRAWS => Some((side.to_str()?.parse().ok()?, path.into())),
        _ => None,
    }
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
        // The start that draws an SVG is told from every other by all of its arguments, and is no option among others.
        let draws = |args: &[&str]| draws(&args.iter().map(OsString::from).collect::<Vec<_>>());
        assert_eq!(draws(&[DRAWS, "128", "/a/b.svg"]), Some((128, "/a/b.svg".into())));
        for not in [&[DRAWS][..], &[DRAWS, "x", "/a/b.svg"], &[DRAWS, "128"], &["/a/b.svg", DRAWS, "128"], &[DRAWS, "128", "/a", "/b"], &[]] {
            assert_eq!(draws(not), None, "{not:?}");
        }
        assert_eq!(parse(&[DRAWS]).paths, paths(&[&format!("/home/m/{DRAWS}")]));
        // After a path too, and what is no option is a path.
        assert_eq!(parse(&["a/../b/", "--select", "--what", "--", "--select"]), Launch { select: true, paths: paths(&["/home/m/b", "/home/m/--what", "/home/m/--select"]), ..Default::default() });
    }
}
