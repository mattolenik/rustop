//! Maths typed straight into the launcher, evaluated by numbat: arithmetic, functions
//! (`sqrt(2)*pi`, `sin(30°)`) and units with conversions (`5 km/h -> mph`, `100 °F to °C`).
//! Only text with an operator, a call or a conversion counts, so plain numbers, app names
//! and numbat's one-letter units (`e`, `m`) never turn into a calculation; a leading `=`
//! skips that check. Currencies (`10 USD -> EUR`) work once `fetch_rates` has the ECB's
//! daily rates.

use numbat::module_importer::BuiltinModuleImporter;
use numbat::resolver::CodeSource;
use numbat::{Context, FormatOptions, InterpreterResult, InterpreterSettings, Statement, value::Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const ECB_URL: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";
/// numbat has the exchange rates; until then currency names are unknown identifiers.
static RATES: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// numbat with its prelude loaded (~50 ms); every query runs on a clone (~1 ms), so a
    /// query never changes it.
    static BASE: Context = {
        let mut c = Context::new(BuiltinModuleImporter::default());
        if let Err(e) = c.interpret("use prelude", CodeSource::Internal) {
            eprintln!("woodhouse: calculator: {e}");
        }
        c
    };
}

/// Loads numbat now, so the first calculation does not wait for it.
pub fn warm() {
    BASE.with(|_| ());
}

/// Downloads the ECB's daily rates (~1.5 KB) in the background, retrying every minute
/// until it works (the network may not be up at login), and hands them to numbat.
/// numbat's own fetch is off: it blocks a query on the network and keeps a failure forever.
// shortcut: rates are fetched once per daemon start, so a session left running for weeks keeps old ones; refetch daily if that matters.
pub fn fetch_rates() {
    std::thread::spawn(|| {
        loop {
            let out = std::process::Command::new("curl").args(["-sfL", "--max-time", "20", ECB_URL]).output();
            match out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()) {
                // numbat keeps whatever it is given, so only rates that parse.
                Ok(xml) if xml.contains("currency=") => {
                    Context::set_exchange_rates(&xml);
                    RATES.store(true, Ordering::Release);
                    return;
                }
                Ok(_) => eprintln!("woodhouse: calculator: no exchange rates from {ECB_URL}; retrying in a minute"),
                Err(e) => eprintln!("woodhouse: calculator: curl: {e}; retrying in a minute"),
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
}

/// The result of `s` for display and copying, or None when `s` is not maths numbat can
/// evaluate to a value.
// shortcut: no time or memory limit, so a huge list (`range(1, 1e9)`) would stall the daemon; add a worker with a timeout if that ever bites.
pub fn eval(s: &str) -> Option<String> {
    let (s, forced) = match s.trim().strip_prefix('=') {
        Some(rest) => (rest.trim(), true),
        None => (s.trim(), false),
    };
    let mathy = s.contains(['+', '-', '*', '/', '^', '%', '×', '÷', '·', '(', '→']) || s.contains(" to ");
    if !forced && !mathy {
        return None;
    }
    let mut ctx = BASE.with(Context::clone);
    ctx.load_currency_module_on_demand(RATES.load(Ordering::Acquire));
    // A query may only be an expression: no definitions, and print() output goes nowhere.
    let mut quiet = InterpreterSettings { print_fn: Box::new(|_| {}) };
    let (stmts, result) = ctx.interpret_with_settings(&mut quiet, s, CodeSource::Text).ok()?;
    let (true, InterpreterResult::Value(v)) = (matches!(stmts[..], [Statement::Expression(_)]), result) else {
        return None;
    };
    if !matches!(v, Value::Quantity(_) | Value::DateTime(_)) {
        return None;
    }
    let opts = FormatOptions { significant_digits: 12, digit_separator: String::new(), ..FormatOptions::default() };
    Some(v.pretty_print_with(&opts).to_string())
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
            ("-2^2", "-4"),
            ("2^-1", "0.5"),
            ("-3*2", "-6"),
            ("sqrt(16)", "4"),
            ("sin(30°)", "0.5"),
            ("5 km/h -> mph", "3.10685596119 mph"),
            ("100 °F to °C", "37.7777777778"),
            ("30 min + 2 h", "150 min"),
        ];
        for (q, want) in cases {
            assert_eq!(eval(q).as_deref(), Some(want), "{q}");
        }
    }

    #[test]
    fn equals_prefix_forces_maths() {
        assert_eq!(eval("=e").as_deref(), Some("2.71828182846"));
        assert_eq!(eval(" = 42").as_deref(), Some("42"));
        assert_eq!(eval("=3*3+2").as_deref(), Some("11"));
        assert_eq!(eval("=firefox"), None);
        assert_eq!(eval("="), None);
    }

    #[test]
    fn not_maths() {
        for q in ["", "42", "e", "m", "5 km", "firefox", "7zip", "x264", "gnome-terminal", "1+", "2*(3", "1/0", "ls -la", "let x = 5", "fn f(x) = x", "print(1)"] {
            assert_eq!(eval(q), None, "{q}");
        }
    }
}

#[cfg(test)]
mod app_names {
    /// No installed app's name, or a prefix of it, reads as maths. Run by hand: needs the real app dirs.
    #[test]
    #[ignore]
    fn installed_app_names_are_not_maths() {
        let apps = crate::apps::scan(&crate::apps::app_dirs());
        let hits: Vec<_> = apps
            .iter()
            .flat_map(|a| (1..=a.name.chars().count()).map(move |n| a.name.chars().take(n).collect::<String>()))
            .filter_map(|q| super::eval(&q).map(|v| (q, v)))
            .collect();
        assert!(hits.is_empty(), "{hits:?}");
    }
}

#[cfg(test)]
mod currencies {
    /// Fetches the real rates: needs the network. Run by hand.
    #[test]
    #[ignore]
    fn converts_after_the_fetch() {
        assert_eq!(super::eval("10 USD -> EUR"), None, "no rates yet");
        super::fetch_rates();
        let t = std::time::Instant::now();
        while !super::RATES.load(std::sync::atomic::Ordering::Acquire) {
            assert!(t.elapsed().as_secs() < 30, "no rates after 30 s");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let t = std::time::Instant::now();
        let v = super::eval("10 USD -> EUR").expect("converts");
        assert!(v.ends_with(" €") || v.ends_with(" EUR"), "{v}");
        println!("{v} in {:?}; then {:?}", t.elapsed(), { let t = std::time::Instant::now(); super::eval("2 GBP to USD"); t.elapsed() });
    }
}
