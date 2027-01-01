//! What a job asks: about a name that is taken, about what failed, and about what cannot go to a Trash.

use std::time::SystemTime;

use eframe::egui::{self, vec2};
use rustop_common::cur;
use rustop_common::dialog::files::{bytes_text, date_text, unix_seconds};
use rustop_common::dialog::frame::Icon;

use super::super::jobs::shown;
use crate::names;
use crate::ops::{Answer, Question};
use crate::worker::Side;

/// A job's question, as its sheet has it.
pub struct Asked {
    pub job: u64,
    /// What the job is called.
    pub title: String,
    pub question: Question,
    /// The answer is for every such question the job has yet.
    pub for_all: bool,
    /// Of a conflict: what is coming and what is there, once the worker has looked at both.
    pub sides: Option<[Option<Side>; 2]>,
    /// There is no rest that the answer could be for (`Progress::alone`).
    pub alone: bool,
}

impl Asked {
    /// The question in a line.
    pub fn title(&self) -> String {
        match &self.question {
            Question::Conflict { to, .. } => format!("“{}” is already in “{}”", shown(to), to.parent().map(shown).unwrap_or_default()),
            Question::Failed { path, .. } => format!("{} stopped at “{}”", self.title, shown(path)),
            Question::NoTrash { path } => format!("“{}” can't be moved to the Trash", shown(path)),
        }
    }
}

/// Which of the two was changed last, if both can be read and one was: the one coming (0) or the one there (1).
fn newer(sides: Option<[Option<Side>; 2]>) -> Option<usize> {
    match sides {
        Some([Some(coming), Some(there)]) if coming.modified != there.modified => Some(usize::from(there.modified > coming.modified)),
        _ => None,
    }
}

/// The answer, and whether it is for all the rest. Nothing is an answer, nor ticks the box, until the sheet is `ready`.
pub fn show(ui: &mut egui::Ui, asked: &mut Asked, ready: bool) -> Option<(Answer, bool)> {
    let t = cur();
    let title = asked.title();
    let (labels, answers, outlined): (&[&str], &[Answer], usize) = match &asked.question {
        Question::Conflict { merge, mixed, .. } => {
            super::head(ui, Some(Icon::Question), &title);
            sides(ui, asked.sides);
            if *merge {
                super::note(ui, "Both are folders. Merging puts the contents of one folder into the other; files with the same name are asked about.", t.subtle);
                (&["Cancel", "Keep both", "Skip", "Merge"], &[Answer::Cancel, Answer::KeepBoth, Answer::Skip, Answer::Replace], 2)
            } else if *mixed {
                // Replace is not offered: the job would only leave the thing out.
                super::note(ui, "One is a folder and the other is not: neither can take the other's place.", t.subtle);
                (&["Cancel", "Keep both", "Skip"], &[Answer::Cancel, Answer::KeepBoth, Answer::Skip], 2)
            } else {
                (&["Cancel", "Keep both", "Skip", "Replace"], &[Answer::Cancel, Answer::KeepBoth, Answer::Skip, Answer::Replace], 2)
            }
        }
        Question::Failed { path, error, helps } => {
            super::head(ui, Some(Icon::Error), &title);
            super::note(ui, &names::plain(error), t.error);
            super::note(ui, &crate::ui::list::folder_text(path, &rustop_common::home_dir()), t.dim);
            (&["Cancel", "Skip", "Retry"], &[Answer::Cancel, Answer::Skip, Answer::Retry], if *helps { 2 } else { 1 })
        }
        Question::NoTrash { .. } => {
            super::head(ui, Some(Icon::Warning), &title);
            super::note(ui, "Its file system has no Trash. Deleted for good, it cannot be brought back.", t.subtle);
            (&["Cancel", "Skip", "Delete for good"], &[Answer::Cancel, Answer::Skip, Answer::Delete], 1)
        }
    };
    if !asked.alone {
        ui.add_space(8.0);
        let mut for_all = asked.for_all;
        crate::ui::marks::check(ui, &mut for_all, "For all the rest");
        if ready {
            asked.for_all = for_all;
        }
    }
    super::buttons(ui, labels, outlined, ready).map(|pressed| (answers[pressed], asked.for_all))
}

/// The size and the date of both, with the newer one marked.
fn sides(ui: &mut egui::Ui, sides: Option<[Option<Side>; 2]>) {
    let t = cur();
    let now = unix_seconds(SystemTime::now());
    let newer = newer(sides);
    egui::Grid::new("sides").spacing(vec2(14.0, 3.0)).show(ui, |ui| {
        for (which, label) in [(1, "Already there"), (0, "Coming")] {
            ui.colored_label(t.dim, label);
            match sides.map(|sides| sides[which]) {
                None => drop(ui.colored_label(t.dim, "…")),
                Some(None) => drop(ui.colored_label(t.dim, "can't be read")),
                Some(Some(side)) => {
                    ui.label(match side {
                        _ if side.link => "Link".into(),
                        _ if side.folder => "Folder".into(),
                        _ => bytes_text(side.size),
                    });
                    ui.label(side.modified.map(|at| date_text(unix_seconds(at), now)).unwrap_or_default());
                    if newer == Some(which) {
                        ui.colored_label(t.accent, "newer");
                    }
                }
            }
            ui.end_row();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_newer_of_the_two_is_marked() {
        let at = |secs: u64| Some(Side { folder: false, link: false, size: 1, modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)) });
        assert_eq!(newer(Some([at(5), at(3)])), Some(0), "the one coming");
        assert_eq!(newer(Some([at(3), at(5)])), Some(1), "the one there");
        assert_eq!(newer(Some([at(3), at(3)])), None);
        // Not before both are looked at, and not if one cannot be read.
        assert_eq!((newer(None), newer(Some([at(3), None]))), (None, None));
    }

    #[test]
    fn the_question_in_a_line() {
        let asked = |question| Asked { job: 1, title: "Copying 3 items".into(), question, for_all: false, sides: None, alone: false }.title();
        assert_eq!(asked(Question::Conflict { from: "/a/x.txt".into(), to: "/b/in here/x.txt".into(), merge: false, mixed: false }), "“x.txt” is already in “in here”");
        assert_eq!(asked(Question::Failed { path: "/a/two\nlines".into(), error: "No".into(), helps: true }), "Copying 3 items stopped at “two lines”");
        assert_eq!(asked(Question::NoTrash { path: "/a/x".into() }), "“x” can't be moved to the Trash");
    }
}
