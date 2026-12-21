//! Which calendars the server lets us only read (subscribed feeds, holidays). vdirsyncer
//! does not sync this, so the Discover button asks the server itself: one PROPFIND, with
//! the account from vdirsyncer's config.
//! Also the one reader of vdirsyncer's config and cached collection list: `known` serves
//! the sync (`write.rs`) from the same cache.
// shortcut: reads only what Matt's vdirsyncer config uses: one-line values, basic auth, a
// password that is plain or `password.fetch = ["command", …]`, a `status_path` that is
// absolute or starts with `~/`, and vdirsyncer's cached collection list for the ids and
// URLs; widen it if the config grows past that.

use crate::write::PAIR;
use base64::Engine;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ASK: &str = r#"<?xml version="1.0"?><d:propfind xmlns:d="DAV:"><d:prop><d:current-user-privilege-set/></d:prop></d:propfind>"#;
/// Any of these lets us add an event; servers list `bind` itself, the others contain it.
const MAY_ADD: [&str; 3] = ["bind", "write", "all"];

/// The keys of one `[name]` section of vdirsyncer's config, whose values are JSON.
fn section(config: &str, name: &str) -> HashMap<String, Value> {
    let (mut inside, mut keys) = (false, HashMap::new());
    for line in config.lines().map(str::trim) {
        if let Some(head) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = head == name;
        } else if inside
            && let Some((key, value)) = line.split_once('=')
            && let Ok(value) = serde_json::from_str(value.trim())
        {
            keys.insert(key.trim().to_string(), value);
        }
    }
    keys
}

/// The entries of vdirsyncer's cached collection list for the pair, each
/// [id, [our side, the server's side]]; none if the text is not such a list.
fn entries(cache: &str) -> Vec<Value> {
    let cache: Value = serde_json::from_str(cache).unwrap_or_default();
    cache["collections"].as_array().cloned().unwrap_or_default()
}

/// (collection id, server URL) from vdirsyncer's cached collection list for the pair.
fn collections(cache: &str) -> Vec<(String, String)> {
    entries(cache).iter().filter_map(|c| Some((c[0].as_str()?.to_string(), c[1][1]["url"].as_str()?.to_string()))).collect()
}

/// Where vdirsyncer keeps the pair's collection list (what its last `discover` found),
/// by the `status_path` of its config's text; None if the config names none.
fn cache_path(config: &str) -> Option<PathBuf> {
    let status = section(config, "general").get("status_path")?.as_str()?.to_string();
    let status = match status.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(rest),
        None => PathBuf::from(status),
    };
    Some(status.join(format!("{PAIR}.collections")))
}

/// `known` with the config at this path.
fn known_with(config: &Path) -> Vec<String> {
    let cache = std::fs::read_to_string(config).ok().and_then(|text| cache_path(&text)).and_then(|path| std::fs::read_to_string(path).ok());
    // Only the id: a folder-to-folder pair has no URLs.
    entries(&cache.unwrap_or_default()).iter().filter_map(|c| Some(c[0].as_str()?.to_string())).collect()
}

/// The ids of the collections vdirsyncer knows for the pair: the only ones `sync` and
/// `metasync` accept by name. Empty if its config or cache cannot be read.
pub fn known() -> Vec<String> {
    known_with(&config_path())
}

fn last_part(url: &str) -> &str {
    url.trim_end_matches('/').rsplit('/').next().unwrap_or_default()
}

/// For each collection in the server's answer, by the last part of its URL: true if the
/// answer lists our privileges and adding an event is not among them. No list at all (the
/// server did not say) counts as writable.
fn read_only(answer: &str) -> Result<HashMap<String, bool>, String> {
    let doc = roxmltree::Document::parse(answer).map_err(|e| format!("the server's answer: {e}"))?;
    let named = |n: &roxmltree::Node, name: &str| n.has_tag_name(("DAV:", name));
    let responses = doc.descendants().filter(|n| named(n, "response"));
    Ok(responses
        .filter_map(|response| {
            let href = response.children().find(|n| named(n, "href"))?.text()?;
            let privileges = response.descendants().filter(|n| named(n, "privilege")).flat_map(|p| p.children());
            let held: Vec<&str> = privileges.filter(|n| n.has_tag_name(("DAV:", n.tag_name().name()))).map(|n| n.tag_name().name()).collect();
            Some((last_part(href).to_string(), !held.is_empty() && !held.iter().any(|p| MAY_ADD.contains(p))))
        })
        .collect())
}

/// The storage's password: plain, or what its `password.fetch` command prints.
fn password(storage: &HashMap<String, Value>) -> Result<String, String> {
    if let Some(plain) = storage.get("password").and_then(Value::as_str) {
        return Ok(plain.to_string());
    }
    let fetch = storage.get("password.fetch").and_then(Value::as_array).into_iter().flatten();
    let fetch: Vec<&str> = fetch.filter_map(Value::as_str).collect();
    let ["command", program, args @ ..] = fetch.as_slice() else {
        return Err("no password or password.fetch command in vdirsyncer's config".into());
    };
    let out = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::inherit()).output();
    let out = out.map_err(|e| format!("{program}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{program}: {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string())
}

/// The ids of the calendars the server lets us only read. An error if it did not answer
/// for every calendar: half an answer is never used.
fn ask_with(config: &Path) -> Result<BTreeSet<String>, String> {
    let text = std::fs::read_to_string(config).map_err(|e| format!("{}: {e}", config.display()))?;
    let get = |section_name: &str, key: &str| {
        let value = section(&text, section_name).get(key).and_then(Value::as_str).map(str::to_string);
        value.ok_or_else(|| format!("no {key} in [{section_name}] of {}", config.display()))
    };
    let storage_name = format!("storage {}", get(&format!("pair {PAIR}"), "b")?);
    let login = format!("{}:{}", get(&storage_name, "username")?, password(&section(&text, &storage_name))?);
    let cache = cache_path(&text).ok_or_else(|| format!("no status_path in [general] of {}", config.display()))?;
    let all = collections(&std::fs::read_to_string(&cache).map_err(|e| format!("{}: {e}", cache.display()))?);
    // The calendars sit side by side under one folder: ask it for all of them at once.
    let (_, first) = all.first().ok_or_else(|| format!("no collections in {}", cache.display()))?;
    let home = first.trim_end_matches('/').rsplit_once('/').map_or("", |(home, _)| home);

    let request = ureq::http::Request::builder()
        .method("PROPFIND")
        .uri(format!("{home}/"))
        .header("Depth", "1")
        .header("Content-Type", "application/xml")
        .header("Authorization", format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(login)))
        .body(ASK)
        .map_err(|e| e.to_string())?;
    let timeout = Some(std::time::Duration::from_secs(30));
    // PROPFIND is WebDAV's, not one of plain HTTP's methods.
    let config = ureq::config::Config::builder().timeout_global(timeout).allow_non_standard_methods(true);
    let agent = config.build().new_agent();
    let answer = agent.run(request).and_then(|mut r| r.body_mut().read_to_string()).map_err(|e| e.to_string())?;

    let found = read_only(&answer)?;
    let verdict = |(id, url): &(String, String)| match found.get(last_part(url)) {
        None => Some(Err(format!("the server did not answer for {id}"))),
        Some(true) => Some(Ok(id.clone())),
        Some(false) => None,
    };
    all.iter().filter_map(verdict).collect()
}

/// Where vdirsyncer looks for its config.
fn config_path() -> PathBuf {
    let env = |name: &str| std::env::var_os(name).map(PathBuf::from);
    env("VDIRSYNCER_CONFIG").unwrap_or_else(|| {
        let config = env("XDG_CONFIG_HOME").unwrap_or_else(|| env("HOME").unwrap_or_default().join(".config"));
        config.join("vdirsyncer/config")
    })
}

/// `ask_with` vdirsyncer's own config; None, and the reason on stderr, if it failed.
pub fn ask() -> Option<BTreeSet<String>> {
    ask_with(&config_path()).inspect_err(|e| eprintln!("fantical: calendar permissions: {e}")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn response(href: &str, privileges: &[&str]) -> String {
        let held: String = privileges.iter().map(|p| format!("<d:privilege><d:{p}/></d:privilege>")).collect();
        format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:current-user-privilege-set>{held}</d:current-user-privilege-set></d:prop></d:propstat></d:response>")
    }
    fn multistatus(responses: &[String]) -> String {
        format!(r#"<d:multistatus xmlns:d="DAV:">{}</d:multistatus>"#, responses.concat())
    }
    /// What Fastmail sends for a subscribed feed, and for an ordinary calendar.
    const FEED: [&str; 4] = ["read", "read-free-busy", "write-properties-resource", "admin"];
    const MINE: [&str; 5] = ["read", "write", "write-content", "bind", "unbind"];

    #[test]
    fn a_calendar_is_read_only_when_adding_is_not_among_our_privileges() {
        let answer = multistatus(&[
            response("/dav/calendars/user/me%40x.org/feed/", &FEED),
            response("/dav/calendars/user/me%40x.org/mine/", &MINE),
            response("/dav/calendars/user/me%40x.org/all", &["all"]),
            response("/dav/calendars/user/me%40x.org/unsaid/", &[]),
        ]);
        let want = [("feed", true), ("mine", false), ("all", false), ("unsaid", false)];
        assert_eq!(read_only(&answer), Ok(want.iter().map(|(k, v)| (k.to_string(), *v)).collect()));
        assert!(read_only("not xml").is_err());
    }

    const CONFIG: &str = r#"
[general]
status_path = "STATUS"

# a comment
[pair fastmail_cal]
a = "local"
b = "remote"
collections = ["from b"]

[storage local]
type = "filesystem"
username = "not this one"

[storage remote]
type = "caldav"
  url = "https://example.org/"
username = "me@x.org"
password.fetch = ["command", "echo", "s3cr=t"]
"#;

    #[test]
    fn reads_one_section_of_vdirsyncers_config() {
        let s = section(CONFIG, "storage remote");
        assert_eq!(s.get("username").and_then(Value::as_str), Some("me@x.org"));
        assert_eq!(s.get("url").and_then(Value::as_str), Some("https://example.org/"));
        // Split at the first `=` only.
        assert_eq!(s["password.fetch"], serde_json::json!(["command", "echo", "s3cr=t"]));
        assert_eq!(section(CONFIG, "pair fastmail_cal").get("b").and_then(Value::as_str), Some("remote"));
        assert!(section(CONFIG, "storage gone").is_empty());
    }

    #[test]
    fn reads_ids_and_urls_from_vdirsyncers_cache() {
        let cache = r#"{"cache_key": "k", "collections": [
            ["feed", [{"collection": "feed", "path": "/l/feed"}, {"collection": "feed", "url": "https://x/dav/feed/"}]],
            ["mine", [{"collection": "mine", "path": "/l/mine"}, {"collection": "mine", "url": "https://x/dav/mine/"}]]]}"#;
        let want = [("feed", "https://x/dav/feed/"), ("mine", "https://x/dav/mine/")];
        assert_eq!(collections(cache), want.map(|(a, b)| (a.to_string(), b.to_string())));
        assert!(collections("garbage").is_empty());
    }

    #[test]
    fn knows_the_ids_in_vdirsyncers_cache_or_none() {
        let config = world("known", 0);
        let cache = config.with_file_name("fastmail_cal.collections");
        let mut got = vec![known_with(&config)];
        // Folder against folder, as in the headless tests: no URL on either side. Then not a list.
        for text in [r#"{"collections": [["b", [{"path": "/l/b"}, {"path": "/r/b"}]], ["a", [{"path": "/l/a"}, {"path": "/r/a"}]]]}"#, "garbage"] {
            std::fs::write(&cache, text).unwrap();
            got.push(known_with(&config));
        }
        std::fs::remove_file(&cache).unwrap();
        got.push(known_with(&config));
        std::fs::write(&config, "[general]\n").unwrap(); // no status_path
        got.push(known_with(&config));
        std::fs::remove_dir_all(config.parent().unwrap()).unwrap();
        got.push(known_with(&config));
        assert_eq!(got, [vec!["feed", "mine"], vec!["b", "a"], vec![], vec![], vec![], vec![]]);
    }

    /// A one-request stand-in for the CalDAV server on a free local port: answers with
    /// `status` and `body`, and hands back the request it got.
    fn serve(status: &'static str, body: String) -> (u16, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0; 4096];
            // The request is complete once its body (the ASK text) has arrived.
            while !String::from_utf8_lossy(&got).ends_with("</d:propfind>") {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0, "request ended early: {}", String::from_utf8_lossy(&got));
                got.extend_from_slice(&buf[..n]);
            }
            write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            String::from_utf8_lossy(&got).into_owned()
        });
        (port, handle)
    }

    /// A vdirsyncer config and cache in a fresh folder, with calendars `feed` and `mine` on
    /// the stand-in server at `port`; returns the config's path.
    fn world(name: &str, port: u16) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fantical-permissions-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let url = |id: &str| format!("http://127.0.0.1:{port}/dav/calendars/user/me%40x.org/{id}/");
        let cache = serde_json::json!({"collections": [
            ["feed", [{"collection": "feed", "path": "/l/feed"}, {"collection": "feed", "url": url("feed")}]],
            ["mine", [{"collection": "mine", "path": "/l/mine"}, {"collection": "mine", "url": url("mine")}]],
        ]});
        std::fs::write(dir.join("fastmail_cal.collections"), cache.to_string()).unwrap();
        std::fs::write(dir.join("config"), CONFIG.replace("STATUS", dir.to_str().unwrap())).unwrap();
        dir.join("config")
    }

    /// `ask_with` in a fresh `world`, which is removed again.
    fn ask_in(name: &str, port: u16) -> Result<BTreeSet<String>, String> {
        let config = world(name, port);
        let answer = ask_with(&config);
        std::fs::remove_dir_all(config.parent().unwrap()).unwrap();
        answer
    }

    #[test]
    fn asks_the_server_once_for_all_calendars_with_the_accounts_login() {
        let home = "/dav/calendars/user/me%40x.org/";
        let (port, server) = serve("207 Multi-Status", multistatus(&[
            response(home, &MINE), // the folder itself is in a Depth: 1 answer too
            response(&format!("{home}feed/"), &FEED),
            response(&format!("{home}mine/"), &MINE),
        ]));
        assert_eq!(ask_in("ok", port), Ok(BTreeSet::from(["feed".to_string()])));
        let request = server.join().unwrap().to_lowercase();
        assert!(request.starts_with(&format!("propfind {home} http/1.1\r\n")), "{request}");
        assert!(request.contains("\r\ndepth: 1\r\n"), "{request}");
        // base64 of "me@x.org:s3cr=t", the user name and what the password command printed.
        assert!(request.contains("\r\nauthorization: basic bwvaec5vcmc6cznjcj10\r\n"), "{request}");
        assert!(request.ends_with(&ASK.to_lowercase()), "{request}");
    }

    /// Asks the real server with the real config (read-only):
    /// `cargo test -- --ignored asks_the_real_server --nocapture`.
    #[test]
    #[ignore]
    fn asks_the_real_server() {
        let ids = ask().expect("the server's answer");
        let name = |id: &String| std::fs::read_to_string(crate::events::data_root().join(id).join("displayname")).unwrap_or_default();
        println!("read-only: {:?}", ids.iter().map(|id| name(id).trim().to_string()).collect::<Vec<_>>());
    }

    #[test]
    fn half_an_answer_or_a_refusal_is_an_error() {
        let home = "/dav/calendars/user/me%40x.org/";
        let (port, server) = serve("207 Multi-Status", multistatus(&[response(&format!("{home}feed/"), &FEED)]));
        assert_eq!(ask_in("half", port), Err("the server did not answer for mine".to_string()));
        server.join().unwrap();
        let (port, server) = serve("401 Unauthorized", String::new());
        assert!(ask_in("refused", port).is_err());
        server.join().unwrap();
        assert!(ask_with(Path::new("/nonexistent/config")).is_err());
    }
}
