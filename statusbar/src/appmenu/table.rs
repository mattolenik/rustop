//! What apps registered by X11 window id, and the file that keeps it.
use crate::model::MenuAddr;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

pub struct Entry {
    pub xid: u32,
    pub service: String,
    pub path: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct Table(BTreeMap<u32, MenuAddr>);

impl Table {
    /// True if the table changed. An X id has one owner: a new one replaces it.
    pub fn register(&mut self, service: &str, xid: u32, path: &str) -> bool {
        let addr = MenuAddr { service: service.into(), path: path.into() };
        self.0.insert(xid, addr.clone()) != Some(addr)
    }

    /// Only the service that owns the entry removes it.
    pub fn unregister(&mut self, service: &str, xid: u32) -> bool {
        let own = self.0.get(&xid).is_some_and(|a| a.service == service);
        if own {
            self.0.remove(&xid);
        }
        own
    }

    pub fn drop_service(&mut self, service: &str) -> bool {
        let before = self.0.len();
        self.0.retain(|_, a| a.service != service);
        self.0.len() != before
    }

    pub fn services(&self) -> Vec<String> {
        let set: BTreeSet<&String> = self.0.values().map(|a| &a.service).collect();
        set.into_iter().cloned().collect()
    }

    pub fn get(&self, xid: u32) -> Option<MenuAddr> {
        self.0.get(&xid).cloned()
    }

    /// A line each: "<xid>\t<service>\t<path>\n".
    pub fn to_text(&self) -> String {
        self.0.iter().map(|(x, a)| format!("{x}\t{}\t{}\n", a.service, a.path)).collect()
    }

    /// Lines that are not three such fields are skipped.
    pub fn parse(text: &str) -> Table {
        let mut t = Table::default();
        for line in text.lines() {
            if let [xid, service, path] = line.split('\t').collect::<Vec<_>>()[..]
                && let Ok(xid) = xid.parse()
                && !service.is_empty()
                && !path.is_empty()
            {
                t.register(service, xid, path);
            }
        }
        t
    }
}

pub fn file() -> PathBuf {
    rustop_common::runtime_dir().join("statusbar-appmenu")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qt_registers_twice_and_the_second_stays() { // the sequence seen from Qt on X11
        let mut t = Table::default();
        assert!(t.register(":1.1", 4194311, "/MenuBar/1"));
        assert!(t.unregister(":1.1", 4194311));
        assert!(t.register(":1.1", 4194311, "/MenuBar/2"));
        assert_eq!(t.get(4194311), Some(MenuAddr { service: ":1.1".into(), path: "/MenuBar/2".into() }));
        assert!(!t.unregister(":1.9", 4194311)); // not its entry
        assert!(t.register(":1.9", 4194311, "/m")); // an X id has one owner: the new one replaces
        assert_eq!(t.get(4194311).unwrap().service, ":1.9");
        assert!(t.drop_service(":1.9") && t.get(4194311).is_none());
    }

    #[test]
    fn parse_skips_garbage() {
        let t = Table::parse("12\t:1.4\t/MenuBar/2\nnot a line\n\t\t\nx\t:1.5\t/m\n13\t:1.6\n");
        assert_eq!(t.to_text(), "12\t:1.4\t/MenuBar/2\n");
        assert_eq!(Table::parse(&t.to_text()), t);
    }
}
