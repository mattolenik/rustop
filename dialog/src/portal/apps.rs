//! The application chooser: a list of applications with their icons.

use super::{Options, Reply, accepted, cancelled, failed, option};
use crate::request::{Answer, Button, Dialog, How, Kind, List, Text, Value};
use rustop_common::icons::{app_dirs, app_name, find_app_icon, find_desktop, icon_name, icon_roots};
use std::path::PathBuf;

/// A row's cells: the icon's path, the name and, not shown, the id.
const ID: usize = 2;
/// Pixels, at least.
const ICON: u32 = 48;

/// `desktop` gives an application's name and icon.
#[allow(clippy::type_complexity, reason = "a name and an icon")]
pub fn apps_request(choices: &[String], options: &Options, desktop: &dyn Fn(&str) -> Option<(String, Option<PathBuf>)>) -> Dialog {
    let row = |id: &String| {
        let (name, icon) = desktop(bare(id)).unwrap_or_else(|| (id.clone(), None));
        vec![icon.and_then(|path| path.into_os_string().into_string().ok()).unwrap_or_default(), name, id.clone()]
    };
    let last: Option<String> = option(options, "last_choice");
    let what = ["filename", "uri", "content_type"].into_iter().find_map(|key| option(options, key).filter(|text: &String| !text.is_empty()));
    let list = List {
        text: Text { s: what.map_or_else(|| "Open with:".into(), |what| format!("Open {what} with:")), markup: false },
        columns: vec![String::new(), "Application".into(), "Id".into()],
        rows: choices.iter().map(row).collect(),
        image_column: true,
        hidden: vec![ID],
        preselect: last.and_then(|last| choices.iter().position(|id| bare(id) == bare(&last))),
        ..Default::default()
    };
    Dialog {
        title: "Open With".into(),
        buttons: vec![Button { label: "Cancel".into(), how: How::Cancel }, Button { label: "Open".into(), how: How::Ok }],
        default: Some(1),
        kind: Kind::List(list),
        ..Default::default()
    }
}

pub fn apps_reply(answer: &Answer) -> Reply {
    if answer.how != How::Ok {
        return cancelled();
    }
    let Value::Rows(rows) = &answer.value else { return failed() };
    let Some(id) = rows.first().and_then(|row| row.get(ID)) else { return failed() };
    accepted(vec![("choice", id.clone().into())])
}

/// The name and the icon in an application's desktop file.
pub fn look_up(id: &str) -> Option<(String, Option<PathBuf>)> {
    let desktop = std::fs::read(find_desktop(id, &app_dirs())?).ok()?;
    let desktop = String::from_utf8_lossy(&desktop);
    let icon = icon_name(&desktop).and_then(|icon| find_app_icon(&icon, &icon_roots(), &["breeze", "hicolor"], ICON));
    Some((app_name(&desktop)?, icon))
}

/// Callers give ids with and without the ending.
fn bare(id: &str) -> &str {
    id.strip_suffix(".desktop").unwrap_or(id)
}

#[cfg(test)]
mod tests {
    use super::super::opts;
    use super::*;

    #[test]
    fn a_row_per_application() {
        let choices = ["org.mozilla.firefox", "gimp.desktop", "gone"].map(String::from);
        let desktop = |id: &str| match id {
            "org.mozilla.firefox" => Some(("Firefox".to_string(), Some(PathBuf::from("/i/firefox.svg")))),
            "gimp" => Some(("GIMP".to_string(), None)),
            _ => None,
        };
        let d = apps_request(&choices, &opts(&[("last_choice", "gimp".into()), ("filename", "a.png".into()), ("content_type", "image/png".into())]), &desktop);
        assert_eq!(d.default, Some(1));
        let Kind::List(l) = &d.kind else { panic!() };
        assert_eq!(l.rows, [["/i/firefox.svg", "Firefox", "org.mozilla.firefox"], ["", "GIMP", "gimp.desktop"], ["", "gone", "gone"]]);
        assert!(l.image_column && !l.show_header);
        assert_eq!((l.hidden.as_slice(), l.preselect, l.text.s.as_str()), (&[2][..], Some(1), "Open a.png with:"));

        let text = |options: &[(&str, zbus::zvariant::Value)]| match apps_request(&choices, &opts(options), &desktop).kind {
            Kind::List(l) => (l.text.s, l.preselect),
            _ => panic!(),
        };
        assert_eq!(text(&[]), ("Open with:".into(), None));
        assert_eq!(text(&[("content_type", "image/png".into()), ("last_choice", "other".into())]), ("Open image/png with:".into(), None));
    }

    #[test]
    fn the_choice_is_the_id() {
        let row = ["", "GIMP", "gimp.desktop"].map(String::from).to_vec();
        let answer = Answer { how: How::Ok, value: Value::Rows(vec![row]), dont_again: false };
        let (code, results) = apps_reply(&answer);
        assert_eq!((code, String::try_from(results["choice"].clone()).unwrap().as_str()), (0, "gimp.desktop"));
        assert_eq!(apps_reply(&Answer { how: How::Closed, ..answer.clone() }).0, 1);
        assert_eq!(apps_reply(&Answer { value: Value::Rows(Vec::new()), ..answer }).0, 2);
    }
}
