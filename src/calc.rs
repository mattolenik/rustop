//! Arithmetic typed straight into the launcher: `+ - * / % ^` (also `**`), parentheses,
//! unary minus and decimals. Only text with at least one binary operator counts, so plain
//! numbers and app names never turn into a calculation.

/// The result of `s` for display and copying, or None when `s` is not an expression or
/// has no finite value.
pub fn eval(s: &str) -> Option<String> {
    let mut p = Parser { s: s.as_bytes(), i: 0, ops: 0 };
    let v = p.expr()?;
    p.ws();
    if p.i != p.s.len() || p.ops == 0 || !v.is_finite() {
        return None;
    }
    // 12 significant digits hide float noise (0.1+0.2 is 0.3).
    let r: f64 = format!("{v:.11e}").parse().ok()?;
    Some(format!("{}", if r == 0.0 { 0.0 } else { r }))
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    /// Binary operators seen.
    ops: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    /// Consumes `tok` (after whitespace) if it is next.
    fn eat(&mut self, tok: &str) -> bool {
        self.ws();
        let hit = self.s[self.i..].starts_with(tok.as_bytes());
        if hit {
            self.i += tok.len();
        }
        hit
    }

    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        loop {
            if self.eat("+") {
                v += self.term()?;
            } else if self.eat("-") {
                v -= self.term()?;
            } else {
                return Some(v);
            }
            self.ops += 1;
        }
    }

    fn term(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            // `**` is power, not two multiplications.
            if self.s[self.i..].trim_ascii_start().starts_with(b"**") {
                return Some(v);
            }
            if self.eat("*") {
                v *= self.unary()?;
            } else if self.eat("/") {
                v /= self.unary()?;
            } else if self.eat("%") {
                v %= self.unary()?;
            } else {
                return Some(v);
            }
            self.ops += 1;
        }
    }

    fn unary(&mut self) -> Option<f64> {
        if self.eat("-") {
            return Some(-self.unary()?);
        }
        if self.eat("+") {
            return self.unary();
        }
        self.power()
    }

    /// Right-associative, and binds tighter than unary minus: -2^2 is -4.
    fn power(&mut self) -> Option<f64> {
        let base = self.atom()?;
        if self.eat("^") || self.eat("**") {
            self.ops += 1;
            return Some(base.powf(self.unary()?));
        }
        Some(base)
    }

    fn atom(&mut self) -> Option<f64> {
        if self.eat("(") {
            let v = self.expr()?;
            return self.eat(")").then_some(v);
        }
        self.ws();
        let start = self.i;
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::eval;

    #[test]
    fn evaluates() {
        let cases = [
            ("3*3+2", "11"),
            ("2 + 3 * 4", "14"),
            ("(2+3)*4", "20"),
            ("10/4", "2.5"),
            ("0.1+0.2", "0.3"),
            ("1/3", "0.333333333333"),
            ("2^10", "1024"),
            ("2**3**2", "512"),
            ("-2^2", "-4"),
            ("2^-1", "0.5"),
            ("7 % 3", "1"),
            ("-3*2", "-6"),
            ("1-1", "0"),
            (".5*4", "2"),
        ];
        for (q, want) in cases {
            assert_eq!(eval(q).as_deref(), Some(want), "{q}");
        }
    }

    #[test]
    fn not_expressions() {
        for q in ["", "42", "-5", "(7)", "firefox", "7zip", "x264", "1+", "2*(3", "1/0", "3 3", "1..2+1", "ls -la"] {
            assert_eq!(eval(q), None, "{q}");
        }
    }
}
