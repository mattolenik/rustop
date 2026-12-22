//! Parsing of `nmcli -t` (terse) output: fields separated by unescaped `:`,
//! with `\:` and `\\` as escapes.

/// Split a terse line on unescaped `:` and unescape `\:` and `\\`.
pub fn split(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(n) => cur.push(n),
                None => cur.push('\\'),
            },
            ':' => fields.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    fields.push(cur);
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_unescapes() {
        assert_eq!(split(r"*:x\:y:72\:CF:5"), ["*", "x:y", "72:CF", "5"]);
        assert_eq!(split(r"a\\:b"), ["a\\", "b"]);
    }
}
