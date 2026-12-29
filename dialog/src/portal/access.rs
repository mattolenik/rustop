//! The permission prompt: a question with Deny and Allow.

use super::{Options, Reply, accepted, cancelled, option};
use crate::request::{Answer, Button, Dialog, How, Icon, Kind, Text};

pub fn access_request(title: &str, subtitle: &str, body: &str, options: &Options) -> Dialog {
    let given = |key| option(options, key).filter(|text: &String| !text.is_empty());
    let label = |key, default: &str| given(key).unwrap_or_else(|| default.into());
    let text = [subtitle, body].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n");
    // A symbolic icon is one dark colour that a toolkit would replace: drawn as it is, it can't be seen.
    let icon = given("icon").filter(|name| !name.ends_with("-symbolic")).map_or(Icon::Question, Icon::Named);
    Dialog {
        title: title.into(),
        buttons: vec![
            Button { label: label("deny_label", "Deny"), how: How::Cancel },
            Button { label: label("grant_label", "Allow"), how: How::Ok },
        ],
        default: Some(0),
        kind: Kind::Message { icon, text: Text { s: text, ..Default::default() }, details: None, wrap: true, dont_again: false },
        ..Default::default()
    }
}

pub fn access_reply(answer: &Answer) -> Reply {
    if answer.how == How::Ok { accepted(Vec::new()) } else { cancelled() }
}

#[cfg(test)]
mod tests {
    use super::super::opts;
    use super::*;

    #[test]
    fn deny_is_the_default() {
        let d = access_request("Use the microphone?", "Recorder <b>wants</b> it", "You can change this later.", &opts(&[]));
        assert_eq!(d.title, "Use the microphone?");
        assert_eq!(d.buttons, [Button { label: "Deny".into(), how: How::Cancel }, Button { label: "Allow".into(), how: How::Ok }]);
        assert_eq!(d.default, Some(0));
        let Kind::Message { icon, text, .. } = d.kind else { panic!() };
        assert_eq!((icon, text), (Icon::Question, Text { s: "Recorder <b>wants</b> it\n\nYou can change this later.".into(), ..Default::default() }));

        let d = access_request("", "Only this", "", &opts(&[("deny_label", "No".into()), ("grant_label", "Yes".into()), ("icon", "camera".into())]));
        assert_eq!((d.buttons[0].label.as_str(), d.buttons[1].label.as_str()), ("No", "Yes"));
        assert!(matches!(d.kind, Kind::Message { icon: Icon::Named(i), text, .. } if i == "camera" && text.s == "Only this"));
        let d = access_request("", "", "", &opts(&[("icon", "camera-symbolic".into())]));
        assert!(matches!(d.kind, Kind::Message { icon: Icon::Question, .. }));
    }

    #[test]
    fn only_allow_allows() {
        let reply = |how| access_reply(&Answer { how, ..Default::default() }).0;
        assert_eq!([How::Ok, How::Cancel, How::Closed].map(reply), [0, 1, 1]);
    }
}
