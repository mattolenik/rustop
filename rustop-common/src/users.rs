//! uid → user name, and gid → group name.

use std::collections::HashMap;

pub fn parse_passwd(s: &str) -> HashMap<u32, String> {
    s.lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            let name = f.next()?;
            let uid = f.nth(1)?.parse().ok()?;
            Some((uid, name.to_string()))
        })
        .collect()
}

/// uid → user name, read from /etc/passwd once.
pub struct Users(HashMap<u32, String>);

impl Users {
    pub fn load() -> Self {
        Users(parse_passwd(&std::fs::read_to_string("/etc/passwd").unwrap_or_default()))
    }

    /// The same of the groups: /etc/group has the name and the number in the same places.
    pub fn groups() -> Self {
        Users(parse_passwd(&std::fs::read_to_string("/etc/group").unwrap_or_default()))
    }

    pub fn name(&self, uid: u32) -> String {
        self.0.get(&uid).cloned().unwrap_or_else(|| uid.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwd() {
        let u = Users(parse_passwd("root:x:0:0::/root:/bin/bash\nmatt:x:1000:1000::/home/matt:/bin/zsh\n"));
        assert_eq!((u.name(1000), u.name(7)), ("matt".into(), "7".into()));
        let groups = Users(parse_passwd("wheel:x:998:matt\nmatt:x:1000:\n"));
        assert_eq!((groups.name(998), groups.name(1000)), ("wheel".into(), "matt".into()));
    }
}
