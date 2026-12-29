//! Paths as the portal sends them: bytes that a NUL ends.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

/// A path or a file name, up to its NUL; None if it is empty.
pub fn from_bytes(mut bytes: Vec<u8>) -> Option<OsString> {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    bytes.truncate(end);
    (!bytes.is_empty()).then(|| OsString::from_vec(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nul_ends_a_path_of_any_bytes() {
        assert_eq!(from_bytes(b"/a/\xff\0".to_vec()), Some(OsString::from_vec(b"/a/\xff".to_vec())));
        assert_eq!(from_bytes(b"/a".to_vec()), Some("/a".into()));
        assert_eq!(from_bytes(b"/a\0b\0".to_vec()), Some("/a".into()));
        assert_eq!(from_bytes(b"\0".to_vec()), None);
        assert_eq!(from_bytes(Vec::new()), None);
    }
}
