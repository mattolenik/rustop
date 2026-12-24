//! The line to the bar on this compositor: which item it should highlight.
use rustop_common::bar::{self, Item};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

pub struct BarLink {
    path: PathBuf,
    /// Open while the bar listens. The bar drops the highlight when this closes, so nothing
    /// needs sending on exit.
    stream: Option<UnixStream>,
    /// What the bar was last told.
    told: Option<Item>,
}

impl BarLink {
    pub fn new(path: PathBuf) -> BarLink {
        BarLink { path, stream: None, told: None }
    }

    /// Tells the bar to highlight `item` (or nothing), if that is news. Without a bar it does
    /// nothing; a bar that restarted is found again at the next change.
    pub fn highlight(&mut self, item: Option<Item>) {
        if item == self.told {
            return;
        }
        self.told = item;
        if item.is_none() && self.stream.is_none() {
            return; // no bar holds a highlight of ours
        }
        let line = bar::highlight_line(item);
        // A second try on a new connection: the one held may be to a bar that is gone.
        for _ in 0..2 {
            if self.stream.is_none() {
                self.stream = UnixStream::connect(&self.path).ok();
                if let Some(s) = &self.stream {
                    // The UI thread writes: a bar that is stuck must not hold it up.
                    let _ = s.set_write_timeout(Some(Duration::from_millis(50)));
                }
            }
            if self.stream.as_ref().is_some_and(|mut s| s.write_all(line.as_bytes()).is_ok()) {
                return;
            }
            self.stream = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;

    #[test]
    fn tells_the_bar_only_what_is_news_and_finds_a_restarted_bar() {
        let dir = std::env::temp_dir().join(format!("system-settings-link-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bar.sock");
        let mut link = BarLink::new(path.clone());
        // No bar: nothing happens, and nothing breaks.
        link.highlight(Some(Item::Cpu));
        link.highlight(None);

        let bar = UnixListener::bind(&path).unwrap();
        link.highlight(Some(Item::Cpu));
        link.highlight(Some(Item::Cpu)); // not news
        link.highlight(None);
        link.highlight(Some(Item::Clock));
        let mut lines = BufReader::new(bar.accept().unwrap().0).lines().map(Result::unwrap);
        assert_eq!([lines.next(), lines.next(), lines.next()], [Some("highlight cpu".into()), Some("highlight".into()), Some("highlight clock".into())]);

        // The bar restarts: the old connection is dead, the next change goes to the new bar.
        drop((lines, bar));
        std::fs::remove_file(&path).unwrap();
        let bar = UnixListener::bind(&path).unwrap();
        link.highlight(Some(Item::Volume));
        let mut lines = BufReader::new(bar.accept().unwrap().0).lines().map(Result::unwrap);
        assert_eq!(lines.next(), Some("highlight volume".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
