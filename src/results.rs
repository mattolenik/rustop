//! Merges apps, windows, commands, run and web rows for a query.

use crate::apps::App;
use crate::clipboard::Entry;
use crate::commands::Commands;
use crate::matcher;
use crate::windows::Win;
use std::collections::HashSet;

pub const MAX_COMMANDS: usize = 5;

#[derive(Debug, PartialEq)]
pub enum Row {
    App { idx: usize, running: bool, hl: Vec<usize> },
    Window { con_id: i64, hl: Vec<usize> },
    Command(String),
    Run(String),
    Web(String),
    /// The query's arithmetic result; Enter copies it.
    Calc(String),
    /// `system::ACTIONS[idx]`.
    System { idx: usize, hl: Vec<usize> },
    /// A clipboard history entry; `hl` indexes its preview.
    Clip { id: u64, hl: Vec<usize> },
    /// An emoji; `hl` indexes its name.
    Emoji { e: &'static str, hl: Vec<usize> },
    /// The file worker's hit at this index (`Daemon::file`).
    File(usize),
    /// `snippets[idx]`; `hl` indexes its name.
    Snippet { idx: usize, hl: Vec<usize> },
    /// A dmenu item.
    Dmenu { idx: usize, hl: Vec<usize> },
}

pub struct Inputs<'a> {
    pub apps: &'a [App],
    pub running: &'a HashSet<String>,
    /// Most recent first.
    pub windows: &'a [Win],
    pub commands: &'a Commands,
    pub usage: &'a dyn Fn(&str) -> u32,
    /// How strongly the typed query led to picking this key before (0: never).
    pub adaptive: &'a dyn Fn(&str) -> u32,
    /// Apps to list first on an empty query, most recent first.
    pub recents: &'a [usize],
    /// The clipboard history, as listed (pins first, newest first).
    pub clips: &'a [&'a Entry],
    /// Some when the query asks for files: the worker's latest hits.
    pub files: Option<usize>,
    /// Name and text.
    pub snippets: &'a [(String, String)],
    /// Some while a script's dmenu is shown: its lines are the only rows.
    pub dmenu: Option<&'a [String]>,
}

pub fn build(query: &str, inp: &Inputs) -> Vec<Row> {
    let usage = |k: String| (inp.usage)(&k);
    let row = |idx: usize, hl| Row::App { idx, running: inp.running.contains(&inp.apps[idx].id), hl };
    if let Some(items) = inp.dmenu {
        return dmenu_rows(query, items);
    }
    let mut rows = Vec::new();
    if query.is_empty() {
        let mut order: Vec<usize> = (0..inp.apps.len()).collect();
        order.sort_by_key(|&i| (std::cmp::Reverse(usage(format!("app:{}", inp.apps[i].id))), inp.apps[i].name.to_lowercase()));
        order.retain(|i| !inp.recents.contains(i));
        return inp.recents.iter().chain(&order).map(|&i| row(i, vec![])).collect();
    }
    // Paths and `'` searches list files, and nothing else.
    if let Some(n) = inp.files {
        return (0..n).map(Row::File).collect();
    }
    // `;` lists the clipboard history, and nothing else.
    if let Some(rest) = query.strip_prefix(';') {
        return clip_rows(rest, inp.clips);
    }
    // `:` searches emoji, and nothing else.
    if let Some(rest) = query.strip_prefix(':') {
        return crate::emoji::search(rest, inp.usage).into_iter().map(|(e, hl)| Row::Emoji { e, hl }).collect();
    }
    // `=` asks for maths only: its result, or nothing while it does not evaluate.
    if query.starts_with('=') {
        return crate::calc::eval(query).map(Row::Calc).into_iter().collect();
    }
    // An expression gets its result, with a web search just below for when it was not meant.
    if let Some(v) = crate::calc::eval(query) {
        return vec![Row::Calc(v), Row::Web(query.into())];
    }

    // A snippet named exactly what was typed is what was meant.
    if let Some(i) = inp.snippets.iter().position(|(n, _)| n.eq_ignore_ascii_case(query)) {
        rows.push(Row::Snippet { idx: i, hl: (0..query.chars().count()).collect() });
    }
    let mut apps: Vec<(u32, i32, u32, usize, Vec<usize>)> = Vec::new();
    for (i, a) in inp.apps.iter().enumerate() {
        let exec = a.exec.split_whitespace().next().and_then(|e| e.rsplit('/').next()).unwrap_or("");
        let secondary = a.generic.iter().map(String::as_str).chain(a.keywords.iter().map(String::as_str)).chain([exec]);
        let by_name = matcher::score(query, &a.name);
        let other = secondary.filter_map(|t| matcher::score(query, t)).map(|m| m.score / 3).max();
        let best = by_name.as_ref().map(|m| m.score).max(other);
        if let Some(s) = best {
            let hl = by_name.map(|m| m.positions).unwrap_or_default();
            let key = format!("app:{}", a.id);
            apps.push(((inp.adaptive)(&key), s, usage(key), i, hl));
        }
    }
    // What was picked after typing this before comes first, then the best match, then use.
    apps.sort_by_key(|(ad, s, u, i, _)| (std::cmp::Reverse(*ad), std::cmp::Reverse(*s), std::cmp::Reverse(*u), inp.apps[*i].name.to_lowercase()));
    rows.extend(apps.into_iter().map(|(_, _, _, i, hl)| row(i, hl)));

    let mut wins: Vec<(i32, i64, Vec<usize>)> = inp
        .windows
        .iter()
        .filter_map(|w| matcher::score(query, &w.title).map(|m| (m.score, w.con_id, m.positions)))
        .collect();
    wins.sort_by_key(|w| std::cmp::Reverse(w.0)); // stable: keeps most-recent order on ties
    rows.extend(wins.into_iter().map(|(_, con_id, hl)| Row::Window { con_id, hl }));
    if query.chars().count() >= 2 {
        let mut snips: Vec<(i32, usize, Vec<usize>)> =
            inp.snippets.iter().enumerate().filter_map(|(i, (n, _))| matcher::score(query, n).map(|m| (m.score, i, m.positions))).collect();
        snips.retain(|(_, i, _)| !inp.snippets[*i].0.eq_ignore_ascii_case(query));
        snips.sort_by_key(|(s, i, _)| (std::cmp::Reverse(*s), *i));
        rows.extend(snips.into_iter().map(|(_, idx, hl)| Row::Snippet { idx, hl }));
    }
    rows.extend(system_rows(query));

    rows.extend(inp.commands.prefix(query, MAX_COMMANDS).into_iter().map(Row::Command));
    let mut words = query.split_whitespace();
    if words.next().is_some_and(|w| inp.commands.contains(w)) && words.next().is_some() {
        rows.push(Row::Run(query.into()));
    }
    rows.push(Row::Web(query.into()));
    rows
}

/// A dmenu's lines matching `q` (all of them when empty): lines holding it as a substring
/// first, earliest match first, then lines holding its letters in order; the script's order on
/// ties. Linear per line: a script may hand over 50 000 of them, and this runs per keystroke.
fn dmenu_rows(q: &str, items: &[String]) -> Vec<Row> {
    if q.is_empty() {
        return (0..items.len()).map(|idx| Row::Dmenu { idx, hl: Vec::new() }).collect();
    }
    let ql: Vec<char> = q.chars().flat_map(char::to_lowercase).collect();
    let mut hits: Vec<(usize, usize, Vec<usize>)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let tl: Vec<char> = t.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
            if let Some(at) = tl.windows(ql.len()).position(|w| w == ql.as_slice()) {
                return Some((at, i, (at..at + ql.len()).collect()));
            }
            // Letters in order, each at its first chance.
            let mut pos = Vec::with_capacity(ql.len());
            let mut j = 0;
            for &c in &ql {
                j += tl[j..].iter().position(|&x| x == c)?;
                pos.push(j);
                j += 1;
            }
            Some((usize::MAX, i, pos))
        })
        .collect();
    hits.sort_by_key(|(at, i, _)| (*at, *i));
    hits.into_iter().map(|(_, idx, hl)| Row::Dmenu { idx, hl }).collect()
}

/// Entries containing every word of `q` (any case), as listed; `hl` marks the first word.
fn clip_rows(q: &str, clips: &[&Entry]) -> Vec<Row> {
    let words: Vec<String> = q.split_whitespace().map(str::to_lowercase).collect();
    clips
        .iter()
        .filter_map(|e| {
            if words.is_empty() {
                return Some(Row::Clip { id: e.id, hl: Vec::new() });
            }
            let lower = e.preview.to_lowercase();
            if !words.iter().all(|w| lower.contains(w.as_str())) {
                return None;
            }
            // Char positions of the first word; lowercasing can change byte lengths, so count chars.
            let start = lower.find(words[0].as_str()).map(|b| lower[..b].chars().count())?;
            Some(Row::Clip { id: e.id, hl: (start..start + words[0].chars().count()).collect() })
        })
        .collect()
}

/// Session commands whose name or an alias matches from a word start; two characters at least,
/// so a stray letter never offers to power off.
fn system_rows(query: &str) -> Vec<Row> {
    if query.chars().count() < 2 {
        return Vec::new();
    }
    let at_word = |t: &str, m: &matcher::Match| m.positions.first().is_some_and(|&p| p == 0 || !t.chars().nth(p - 1).is_some_and(char::is_alphanumeric));
    let hit = |t: &str| matcher::score(query, t).filter(|m| at_word(t, m));
    let mut out: Vec<(i32, usize, Vec<usize>)> = crate::system::ACTIONS
        .iter()
        .enumerate()
        .filter(|(_, a)| crate::system::listed(a))
        .filter_map(|(i, a)| {
            let alias = a.aliases.iter().filter_map(|t| hit(t)).map(|m| m.score / 2).max();
            match hit(a.name) {
                Some(m) if alias.is_none_or(|s| m.score >= s) => Some((m.score, i, m.positions)),
                _ => alias.map(|s| (s, i, Vec::new())),
            }
        })
        .collect();
    out.sort_by_key(|(s, i, _)| (std::cmp::Reverse(*s), *i));
    out.into_iter().map(|(_, idx, hl)| Row::System { idx, hl }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn app(id: &str, name: &str) -> App {
        App {
            id: id.into(),
            name: name.into(),
            generic: None,
            comment: None,
            keywords: vec![],
            exec: name.to_lowercase(),
            icon: None,
            terminal: false,
            path: None,
            wm_class: None,
        }
    }

    fn win(con_id: i64, title: &str) -> Win {
        Win { con_id, app_id: String::new(), title: title.into(), workspace: None, ft_ident: None, size: (1, 1), on_screen: None }
    }

    fn cmds(names: &[&str]) -> Commands {
        let mut c = Commands::default();
        c.set_dir(PathBuf::from("/d"), names.iter().map(|s| s.to_string()).collect());
        c
    }

    fn run(q: &str, apps: &[App], wins: &[Win], c: &Commands, running: &[&str], usage: &[(&str, u32)]) -> Vec<Row> {
        run_with_recents(q, apps, wins, c, running, usage, &[])
    }

    fn run_with_recents(q: &str, apps: &[App], wins: &[Win], c: &Commands, running: &[&str], usage: &[(&str, u32)], recents: &[usize]) -> Vec<Row> {
        run_all(q, apps, wins, c, running, usage, recents, &[])
    }

    #[allow(clippy::too_many_arguments)]
    fn run_all(q: &str, apps: &[App], wins: &[Win], c: &Commands, running: &[&str], usage: &[(&str, u32)], recents: &[usize], clips: &[&Entry]) -> Vec<Row> {
        let running = running.iter().map(|s| s.to_string()).collect();
        let f = |k: &str| usage.iter().find(|(n, _)| *n == k).map_or(0, |(_, v)| *v);
        build(q, &Inputs { apps, running: &running, windows: wins, commands: c, usage: &f, adaptive: &|_| 0, recents, clips, files: None, snippets: &[], dmenu: None })
    }

    fn clip_store(texts: &[&str]) -> crate::clipboard::Store {
        let mut s = crate::clipboard::Store::empty(crate::clipboard::Limits { max_items: 50, days: 30 });
        for (i, t) in texts.iter().enumerate() {
            s.record(crate::clipboard::ClipData::Text(t.to_string()), 1 + i as u64);
        }
        s
    }

    fn clip_ids(rows: &[Row]) -> Vec<u64> {
        rows.iter().filter_map(|r| match r { Row::Clip { id, .. } => Some(*id), _ => None }).collect()
    }

    #[test]
    fn clip_prefix_lists_all_newest_first() {
        let s = clip_store(&["one", "two", "three"]);
        let rows = run_all(";", &[], &[], &cmds(&[]), &[], &[], &[], &s.ordered());
        assert_eq!(clip_ids(&rows), [3, 2, 1]);
        assert_eq!(rows.len(), 3, "nothing but the clipboard");
    }

    #[test]
    fn clip_query_filters_text() {
        let s = clip_store(&["apple pie", "banana", "pineapple"]);
        let rows = run_all("; apple", &[], &[], &cmds(&[]), &[], &[], &[], &s.ordered());
        assert_eq!(clip_ids(&rows), [3, 1], "newest first");
        assert!(matches!(&rows[0], Row::Clip { hl, .. } if hl == &vec![4, 5, 6, 7, 8]));
        let rows = run_all("; PIE ap", &[], &[], &cmds(&[]), &[], &[], &[], &s.ordered());
        assert_eq!(clip_ids(&rows), [1], "every word, any case");
    }

    #[test]
    fn emoji_prefix_lists_emoji_only() {
        let rows = run(":tada", &[app("t.desktop", "Tada")], &[], &cmds(&[]), &[], &[]);
        assert_eq!(rows[0], Row::Emoji { e: "🎉", hl: vec![] });
        assert!(rows.iter().all(|r| matches!(r, Row::Emoji { .. })));
    }

    #[test]
    fn clip_prefix_is_not_calculated() {
        let s = clip_store(&["1+1"]);
        assert_eq!(clip_ids(&run_all(";1+1", &[], &[], &cmds(&[]), &[], &[], &[], &s.ordered())), [1]);
    }

    #[test]
    fn recents_head_the_empty_query_only() {
        let apps = [app("a.desktop", "A"), app("b.desktop", "B")];
        let a = |idx| Row::App { idx, running: false, hl: vec![] };
        let rows = run_with_recents("", &apps, &[], &cmds(&[]), &[], &[], &[1]);
        assert_eq!(rows, vec![a(1), a(0)], "listed once, first");
        assert_eq!(run_with_recents("", &apps, &[], &cmds(&[]), &[], &[], &[]), vec![a(0), a(1)]);
        assert_eq!(run_with_recents("a", &apps, &[], &cmds(&[]), &[], &[], &[1])[0], Row::App { idx: 0, running: false, hl: vec![0] });
    }

    #[test]
    fn expression_gets_result_then_web() {
        let apps = [app("a.desktop", "Alpha")];
        assert_eq!(run("3*3+2", &apps, &[], &cmds(&["ls"]), &[], &[]), vec![Row::Calc("11".into()), Row::Web("3*3+2".into())]);
    }

    #[test]
    fn equals_prefix_is_calculation_only() {
        let apps = [app("e.desktop", "Eye of GNOME")];
        assert_eq!(run("=e", &apps, &[], &cmds(&[]), &[], &[]), vec![Row::Calc("2.71828182846".into())]);
        assert_eq!(run("=3*", &apps, &[], &cmds(&[]), &[], &[]), vec![]);
    }

    #[test]
    fn web_only_when_nothing_matches() {
        let apps = [app("a.desktop", "Alpha")];
        assert_eq!(run("qqzzyx", &apps, &[], &cmds(&["ls"]), &[], &[]), vec![Row::Web("qqzzyx".into())]);
    }

    #[test]
    fn section_order() {
        let apps = [app("g.desktop", "Gimp")];
        let wins = [win(7, "gimp notes")];
        let rows = run("gim", &apps, &wins, &cmds(&["gimp-console"]), &[], &[]);
        assert_eq!(
            rows,
            vec![
                Row::App { idx: 0, running: false, hl: vec![0, 1, 2] },
                Row::Window { con_id: 7, hl: vec![0, 1, 2] },
                Row::Command("gimp-console".into()),
                Row::Web("gim".into()),
            ]
        );
    }

    #[test]
    fn system_rows_after_windows() {
        let apps = [app("l.desktop", "Lockdown")];
        let rows = run("lock", &apps, &[win(7, "lock notes")], &cmds(&["lockfile"]), &[], &[]);
        let at = |f: &dyn Fn(&Row) -> bool| rows.iter().position(f).unwrap();
        let sys = at(&|r| matches!(r, Row::System { idx: 0, .. }));
        assert!(at(&|r| matches!(r, Row::App { .. })) < sys && at(&|r| matches!(r, Row::Window { .. })) < sys);
        assert!(sys < at(&|r| matches!(r, Row::Command(_))), "{rows:?}");
    }

    #[test]
    fn system_alias_matches() {
        let rows = run("shutdown", &[], &[], &cmds(&[]), &[], &[]);
        assert!(matches!(rows[0], Row::System { idx: 5, .. }), "{rows:?}");
    }

    #[test]
    fn no_system_rows_for_one_char_or_mid_word() {
        let sys = |q| run(q, &[], &[], &cmds(&[]), &[], &[]).into_iter().filter(|r| matches!(r, Row::System { .. })).count();
        assert_eq!(sys("l"), 0);
        assert_eq!(sys("ock"), 0, "must start at a word");
        assert_eq!(sys("hibernate"), 0, "only when logind allows it");
    }

    #[test]
    fn run_row_for_command_with_args() {
        let rows = run("ls -la", &[], &[], &cmds(&["ls"]), &[], &[]);
        assert_eq!(rows, vec![Row::Run("ls -la".into()), Row::Web("ls -la".into())]);
        let rows = run("ls", &[], &[], &cmds(&["ls"]), &[], &[]);
        assert!(!rows.contains(&Row::Run("ls".into())));
    }

    #[test]
    fn commands_capped() {
        let names: Vec<String> = (0..20).map(|i| format!("g{i:02}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let rows = run("g", &[], &[], &cmds(&refs), &[], &[]);
        assert_eq!(rows.iter().filter(|r| matches!(r, Row::Command(_))).count(), MAX_COMMANDS);
    }

    #[test]
    fn empty_query_lists_apps_by_usage() {
        let apps = [app("a.desktop", "A"), app("b.desktop", "B"), app("c.desktop", "C")];
        let rows = run("", &apps, &[win(1, "x")], &cmds(&["ls"]), &[], &[("app:b.desktop", 3)]);
        let idx: Vec<usize> = rows.iter().map(|r| match r { Row::App { idx, .. } => *idx, _ => 99 }).collect();
        assert_eq!(idx, [1, 0, 2]);
    }

    #[test]
    fn adaptive_beats_match_score() {
        let apps = [app("ff.desktop", "Firefox"), app("files.desktop", "Gnome Files")];
        let running = HashSet::new();
        let ad = |k: &str| u32::from(k == "app:files.desktop") * 190;
        let rows = build("fi", &Inputs { apps: &apps, running: &running, windows: &[], commands: &cmds(&[]), usage: &|_| 0, adaptive: &ad, recents: &[], clips: &[], files: None, snippets: &[], dmenu: None });
        assert!(matches!(rows[0], Row::App { idx: 1, .. }), "{rows:?}");
        let rows = run("fi", &apps, &[], &cmds(&[]), &[], &[]);
        assert!(matches!(rows[0], Row::App { idx: 0, .. }), "without it, the match decides: {rows:?}");
    }

    #[test]
    fn snippet_rows_after_windows() {
        let snippets = [("sig".to_string(), "Matt".to_string()), ("address".to_string(), "1 Main St".to_string())];
        let running = HashSet::new();
        let inp = |s| Inputs { apps: &[], running: &running, windows: &[], commands: s, usage: &|_| 0, adaptive: &|_| 0, recents: &[], clips: &[], files: None, snippets: &snippets, dmenu: None };
        let c = cmds(&["signal"]);
        let rows = build("sig", &inp(&c));
        assert_eq!(rows[0], Row::Snippet { idx: 0, hl: vec![0, 1, 2] });
        assert!(rows.iter().position(|r| matches!(r, Row::Command(_))).is_some_and(|c| c > 0), "{rows:?}");
        assert!(!build("s", &inp(&c)).iter().any(|r| matches!(r, Row::Snippet { .. })), "two characters at least");
        let apps = [app("s.desktop", "Signal")];
        let rows = build("SIG", &Inputs { apps: &apps, ..inp(&c) });
        assert_eq!(rows[0], Row::Snippet { idx: 0, hl: vec![0, 1, 2] }, "the exact name leads: {rows:?}");
        let rows = build("si", &Inputs { apps: &apps, ..inp(&c) });
        assert!(matches!(rows[0], Row::App { .. }), "a partial one does not");
    }

    #[test]
    fn dmenu_rows_substring_first_and_cheap() {
        let items: Vec<String> = ["mozilla/firefox", "fire.txt", "f-i-r-e", "nothing"].iter().map(|s| s.to_string()).collect();
        let rows = dmenu_rows("fire", &items);
        assert_eq!(rows, [
            Row::Dmenu { idx: 1, hl: vec![0, 1, 2, 3] },
            Row::Dmenu { idx: 0, hl: vec![8, 9, 10, 11] },
            Row::Dmenu { idx: 2, hl: vec![0, 2, 4, 6] },
        ], "a substring at the start, then later, then scattered letters");
        let many: Vec<String> = (0..50_000).map(|i| format!("/home/user/projects/some/deep/path/file-{i:05}.rs")).collect();
        let t = std::time::Instant::now();
        dmenu_rows("lorem", &many);
        dmenu_rows("pth", &many);
        // Timed only when optimized, as the daemon runs: a debug build is ~6x slower.
        assert!(cfg!(debug_assertions) || t.elapsed() < std::time::Duration::from_millis(150), "{:?}", t.elapsed());
    }

    #[test]
    fn usage_breaks_ties() {
        let apps = [app("a.desktop", "Foo"), app("b.desktop", "Foo")];
        let rows = run("foo", &apps, &[], &Commands::default(), &[], &[("app:b.desktop", 2)]);
        assert!(matches!(rows[0], Row::App { idx: 1, .. }));
    }

    #[test]
    fn name_order_ignores_case() {
        let apps = [app("z.desktop", "Zathura"), app("t.desktop", "thunar")];
        let rows = run("", &apps, &[], &Commands::default(), &[], &[]);
        assert!(matches!(rows[0], Row::App { idx: 1, .. }));
        let rows = run("a", &[app("z.desktop", "Zata"), app("t.desktop", "tata")], &[], &Commands::default(), &[], &[]);
        assert!(matches!(rows[0], Row::App { idx: 1, .. }), "{rows:?}");
    }

    #[test]
    fn keyword_only_match_has_no_highlight() {
        let mut a = app("a.desktop", "Alpha");
        a.keywords = vec!["browser".into()];
        let rows = run("brow", &[a], &[], &Commands::default(), &[], &[]);
        assert_eq!(rows[0], Row::App { idx: 0, running: false, hl: vec![] });
    }

    #[test]
    fn running_flag() {
        let apps = [app("firefox.desktop", "Firefox")];
        let rows = run("fire", &apps, &[], &Commands::default(), &["firefox.desktop"], &[]);
        assert!(matches!(rows[0], Row::App { running: true, .. }));
    }
}
