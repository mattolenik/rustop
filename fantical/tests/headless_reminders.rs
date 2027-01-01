//! The reminders row in an event's card, with the stand-in vdirsyncer, on the private sway
//! of `scripts/test-headless`.
//! Case ids (R1…) are those of the 2027-01-01 reminders plan, task 5; those from R9 on were added to them.

mod headless;

use headless::*;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SEC: Duration = Duration::from_secs(1);

// Click targets in the card of an event with a one-line title and no location or repeat.
/// The `×` of the `n`th reminder, from 0.
const fn x(n: i32) -> (i32, i32) {
    (1241, 226 + LINE * n)
}
/// The add field under `n` reminders.
const fn field(n: i32) -> (i32, i32) {
    (1000, 232 + LINE * n)
}
const LINE: i32 = 26;
/// Nothing to click: below the card's rows.
const BLANK: (i32, i32) = (1060, 560);

// ---- helpers -------------------------------------------------------------------

fn alarm(before: &str) -> String {
    format!("BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Dentist\r\nTRIGGER:-{before}\r\nEND:VALARM\r\n")
}

/// `<uid>.ics` in calendar `a`, today at `hour`, with `extra` lines.
fn event(w: &World, uid: &str, hour: u32, extra: &str) -> PathBuf {
    w.calendar("a", "Home");
    w.event_with("a", uid, "Dentist", now().date().and_hms_opt(hour, 0, 0).unwrap(), 60, extra)
}

fn text(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap()
}

/// Waits until vdirsyncer has been called exactly `n` times and every call has ended.
#[track_caller]
fn calls_done(w: &World, n: usize) {
    let done = eventually(10 * SEC, || w.calls().len() >= n && w.calls().iter().all(|c| c.exit.is_some()));
    assert!(done && w.calls().len() == n, "wanted {n} finished vdirsyncer calls, got {:?}", w.calls());
}

/// The lower half of the window once it has not changed for 300 ms: animations and
/// reloads are over.
#[track_caller]
fn steady() -> u64 {
    for _ in 0..15 {
        let hash = list_hash();
        if !eventually(Duration::from_millis(300), || list_hash() != hash) {
            return hash;
        }
    }
    panic!("the window never stopped changing");
}

/// The popup with the first event's card open and at rest, and `steady` of the list behind it.
#[track_caller]
fn open_card(w: &World) -> (App, u64) {
    let app = w.open();
    calls_done(w, 1);
    let list = next_card();
    (app, list)
}

/// Makes the opening sync wait for `end_sync`, and so the reload that follows every sync.
fn hold_sync(w: &World) {
    // It gives up in the end: a failed test must not leave it running.
    w.scenario("sync", "i=0; while [ ! -e \"$WORLD/go\" ] && [ $i -lt 2000 ]; do sleep 0.01; i=$((i+1)); done");
}

fn end_sync(w: &World) {
    std::fs::write(w.dir.join("go"), "").unwrap();
}

/// Opens the card of the event below the highlighted one; returns `steady` of the list.
#[track_caller]
fn next_card() -> u64 {
    let before = steady();
    key("down");
    wait_until("the next row to be highlighted", 2 * SEC, || list_hash() != before);
    let list = steady();
    key("enter");
    wait_until("the card to cover the list", 2 * SEC, || list_hash() != list);
    steady();
    list
}

/// The file's text after up to a second in which it may change, and the card at rest again.
fn settled(file: &Path, before: &str) -> String {
    eventually(SEC, || text(file) != before);
    steady();
    text(file)
}

/// Adds `1d` in the field under `n` reminders, then clicks the first `×`: the file's text
/// after each. The new reminder is the last one, so the first `×` stays where it is.
fn add_then_remove(file: &Path, n: i32) -> [String; 2] {
    let before = text(file);
    click(field(n));
    type_text("1d\n");
    let added = settled(file, &before);
    click(x(0));
    let removed = settled(file, &added);
    [added, removed]
}

// ---- the cases -----------------------------------------------------------------

/// R1: `×` takes out that reminder and nothing else, and the change is synced.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r1_x_removes_that_reminder_and_syncs() {
    let w = World::new("r1");
    // Not in the order shown: the nearest one is listed first.
    let file = event(&w, "r1", 12, &(alarm("PT2H") + &alarm("PT30M")));
    let before = text(&file);
    let (_app, _) = open_card(&w);
    w.shot("card");
    click(x(0));
    wait_until("the 30 minutes reminder to be gone", 2 * SEC, || text(&file) != before);
    assert_eq!(text(&file), before.replace(&alarm("PT30M"), ""));
    calls_done(&w, 2);
    assert_eq!(w.calls()[1].args, ["sync"]);
    holds_for("one sync is enough", SEC, || w.calls().len() == 2);
}

/// R2: an amount typed into the field becomes a reminder, and the field is ready for the next.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r2_typing_an_amount_adds_it() {
    let w = World::new("r2");
    let file = event(&w, "r2", 12, &(alarm("PT30M") + &alarm("PT2H")));
    let before = text(&file);
    let with = |new: &str| before.replace("END:VEVENT", &format!("{new}END:VEVENT"));
    let (_app, _) = open_card(&w);
    click(field(2));
    type_text("15m\n");
    wait_until("the 15 minutes reminder", 2 * SEC, || text(&file) == with(&alarm("PT15M")));
    calls_done(&w, 2);
    steady();
    type_text("45m\n");
    let both = with(&(alarm("PT15M") + &alarm("PT45M")));
    wait_until("the 45 minutes reminder, without another click", 2 * SEC, || text(&file) == both);
    calls_done(&w, 3);
    steady();
    // One that is listed already is not added again, and the field is cleared for the next.
    type_text("2h\n");
    holds_for("2 hours is there already", SEC, || text(&file) == both && w.calls().len() == 3);
    type_text("1d\n");
    wait_until("the 1 day reminder", 2 * SEC, || text(&file).contains("TRIGGER:-PT1440M"));
}

/// R3: text that is no amount writes nothing; Escape clears it before it closes the card.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r3_bad_text_writes_nothing_and_stays() {
    let w = World::new("r3");
    let file = event(&w, "r3", 12, &alarm("PT30M"));
    let before = text(&file);
    let (app, list) = open_card(&w);
    click(field(1));
    type_text("soon\n");
    wait_until("the hint", SEC, card_warns);
    holds_for("nothing is written or synced", SEC, || text(&file) == before && w.calls().len() == 1);
    key("escape");
    holds_for("the card stays open", SEC, || list_hash() != list);
    key("escape");
    wait_until("the list again", 2 * SEC, || list_hash() == list);
    assert!(app.window().is_some());
}

/// R4: an event in a read-only calendar cannot be changed.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r4_read_only_shows_no_controls() {
    for read_only in [false, true] {
        let w = World::new("r4");
        let file = event(&w, "r4", 12, &(alarm("PT30M") + &alarm("PT2H")));
        let before = text(&file);
        if read_only {
            std::fs::write(w.fantical_config("readonly"), "a\n").unwrap();
        }
        let (_app, _) = open_card(&w);
        w.shot("card");
        let [added, removed] = add_then_remove(&file, 2);
        if read_only {
            assert_eq!([&added, &removed], [&before; 2]);
            assert_eq!(w.calls().len(), 1, "a sync without a change");
        } else {
            // The same clicks do work where editing is allowed.
            assert!(added.contains("TRIGGER:-PT1440M"), "{added}");
            assert_eq!(removed, added.replace(&alarm("PT30M"), ""));
        }
    }
}

/// R5: until Fastmail's default reminders have arrived, an edit would be lost: none is offered.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r5_waiting_defaults_cannot_be_edited() {
    for waiting in [false, true] {
        let w = World::new("r5");
        let marker = if waiting { "X-JMAP-USEDEFAULTALERTS;VALUE=BOOLEAN:TRUE\r\n" } else { "" };
        let file = event(&w, "r5", 12, marker);
        let before = text(&file);
        let (_app, _) = open_card(&w);
        w.shot("card");
        let [added, removed] = add_then_remove(&file, 0);
        if waiting {
            assert_eq!([&added, &removed], [&before; 2]);
            assert_eq!(w.calls().len(), 1, "a sync without a change");
        } else {
            assert!(added.contains("TRIGGER:-PT1440M"), "{added}");
            assert_eq!(removed, before);
        }
    }
}

/// R6: with text in the field, a lost focus does not close the popup; without, it does.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r6_typed_text_keeps_the_popup_open() {
    let w = World::new("r6");
    w.click_to_focus(true);
    event(&w, "r6", 12, &alarm("PT30M"));
    // As in W6, and before the card's keys: without it, the end of any input call is a lost focus.
    let _keyboard = hold_keyboard(&w);
    let (app, list) = open_card(&w);
    click(field(1));
    type_text("15");
    click(at::FILLER);
    wait_until("the popup to lose focus", SEC, || app.window().is_some_and(|w| !w.focused));
    holds_for("the popup stays open with text in the field", SEC, || app.window().is_some());
    click(BLANK);
    wait_until("the popup to have the focus again", SEC, || app.window().is_some_and(|w| w.focused));
    key("escape");
    holds_for("Escape clears the text only", SEC / 2, || list_hash() != list);
    click(at::FILLER);
    wait_until("the popup to close", SEC, || app.window().is_none() && !app.alive());
}

/// R7: text typed in one event's card is not in the next one's.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r7_text_does_not_follow_to_another_event() {
    let w = World::new("r7");
    let files = [event(&w, "r7a", 12, ""), event(&w, "r7b", 14, "")];
    let before = files.each_ref().map(|f| text(f));
    let (_app, _) = open_card(&w);
    click(field(0));
    type_text("15");
    click(at::BACK);
    next_card();
    click(field(0));
    key("enter");
    // If the 15 had come along, this would make it 15m.
    type_text("m\n");
    holds_for("neither file changes", SEC, || files.each_ref().map(|f| text(f)) == before);
    // The keys did go into the second event's field.
    key("escape");
    click(field(0));
    type_text("15m\n");
    wait_until("the second event's reminder", 2 * SEC, || text(&files[1]).contains("TRIGGER:-PT15M"));
    assert_eq!(text(&files[0]), before[0]);
}

/// R8: the later clicks of a fast series do not remove the rows that moved up under them.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r8_fast_clicks_remove_one() {
    for kind in ["double-click", "triple-click"] {
        let w = World::new("r8");
        let file = event(&w, "r8", 12, &(alarm("PT30M") + &alarm("PT2H") + &alarm("P2D")));
        let before = text(&file);
        let (_app, _) = open_card(&w);
        fast_clicks(kind, x(0));
        wait_until("the first reminder to be gone", 2 * SEC, || text(&file) != before);
        let left = before.replace(&alarm("PT30M"), "");
        holds_for(&format!("the other two stay after a {kind}"), SEC, || text(&file) == left);
    }
}

/// R9: what may be edited is decided when editing, not when the card was drawn.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r9_a_change_under_the_open_card_is_respected() {
    for read_only in [false, true] {
        let w = World::new("r9");
        let file = event(&w, "r9", 12, &alarm("PT30M"));
        let (_app, _) = open_card(&w);
        if read_only {
            std::fs::write(w.fantical_config("readonly"), "a\n").unwrap();
        } else {
            event(&w, "r9", 12, &(alarm("PT30M") + "X-JMAP-USEDEFAULTALERTS;VALUE=BOOLEAN:TRUE\r\n"));
        }
        let before = text(&file);
        let [added, removed] = add_then_remove(&file, 1);
        assert_eq!([&added, &removed], [&before; 2], "read-only: {read_only}");
        assert_eq!(w.calls().len(), 1, "a sync without a change");
        w.shot("after");
    }
}

/// R10: removing a reminder keeps what is typed in the field.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r10_x_keeps_the_typed_text() {
    let w = World::new("r10");
    let file = event(&w, "r10", 12, &(alarm("PT30M") + &alarm("PT2H")));
    let before = text(&file);
    let (_app, _) = open_card(&w);
    click(field(2));
    type_text("15");
    click(x(0));
    let removed = settled(&file, &before);
    assert_eq!(removed, before.replace(&alarm("PT30M"), ""));
    // A click right of the text puts the cursor at its end.
    click(field(1));
    type_text("m\n");
    let added = removed.replace("END:VEVENT", &(alarm("PT15M") + "END:VEVENT"));
    wait_until("the 15 minutes reminder", 2 * SEC, || text(&file) == added);
}

/// R11: a click removes the reminder that was under the pointer when the button went down,
/// or nothing if a reload has taken that one away since.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r11_a_reload_during_a_click_does_not_move_it_to_another_reminder() {
    let w = World::new("r11");
    hold_sync(&w);
    let file = event(&w, "r11", 12, &(alarm("PT30M") + &alarm("PT2H")));
    let mut cmd = w.command(Path::new(BIN));
    cmd.env("WAYLAND_DEBUG", "1"); // as in W8: shows when the button went down
    let app = w.start(cmd);
    next_card();
    // The sync brings in a file without the first reminder; the second moves up.
    event(&w, "r11", 12, &alarm("PT2H"));
    let synced = text(&file);
    std::thread::scope(|s| {
        // On a desktop too slow to reload in this time the case proves nothing, but passes.
        s.spawn(|| slow_click(x(0), 600));
        let pressed = || app.stderr().lines().any(|l| l.contains("wl_pointer") && l.contains(".button("));
        wait_until("the button to go down", 5 * SEC, pressed);
        end_sync(&w);
    });
    holds_for("the second reminder stays", SEC, || text(&file) == synced);
    // The pointer is on its × all the same: a new click removes it.
    click(x(0));
    wait_until("the second reminder to be gone", 2 * SEC, || !text(&file).contains("VALARM"));
}

/// R12: a `×` reached with Tab takes Enter for its own reminder only, not for the next one.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r12_enter_does_not_go_on_to_the_next_reminder() {
    let w = World::new("r12");
    let file = event(&w, "r12", 12, &(alarm("PT30M") + &alarm("PT2H")));
    let before = text(&file);
    let (_app, _) = open_card(&w);
    key("tab"); // Back
    key("tab");
    key("enter");
    let removed = settled(&file, &before);
    assert_eq!(removed, before.replace(&alarm("PT30M"), ""));
    key("enter");
    holds_for("the second reminder stays", SEC, || text(&file) == removed);
}

/// R13: the same event in two calendars: after a reload the card is still on the one opened.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r13_the_card_stays_on_its_own_file() {
    let w = World::new("r13");
    let first = event(&w, "r13", 12, &alarm("PT30M"));
    w.calendar("b", "Work");
    let second = w.event_with("b", "r13", "Dentist", now().date().and_hms_opt(12, 0, 0).unwrap(), 60, &alarm("PT30M"));
    let before = text(&first);
    let _app = w.open();
    calls_done(&w, 1);
    let list = steady();
    key("down");
    wait_until("the first row to be highlighted", 2 * SEC, || list_hash() != list);
    next_card();
    click(field(1));
    type_text("1d\n");
    let added = settled(&second, &before);
    assert!(added.contains("TRIGGER:-PT1440M"), "the second event was not the one opened");
    calls_done(&w, 2);
    steady();
    click(x(0));
    let removed = settled(&second, &added);
    assert_eq!(text(&first), before);
    assert_eq!(removed, added.replace(&alarm("PT30M"), ""));
}

/// R14: whether an amount is there already is read from the file, not from the card.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r14_already_there_is_asked_of_the_file() {
    let w = World::new("r14");
    let file = event(&w, "r14", 12, &alarm("PT30M"));
    let (_app, _) = open_card(&w);
    // Another device's change, not loaded yet: 15 minutes instead of 30.
    event(&w, "r14", 12, &alarm("PT15M"));
    let synced = text(&file);
    click(field(1));
    type_text("15m\n");
    holds_for("it is not added twice", SEC, || text(&file) == synced && w.calls().len() == 1);
    assert!(!card_warns(), "being there already is no error");
    // The field was cleared (or this would be 15m30m), and 30 minutes is gone from the file.
    type_text("30m\n");
    let both = synced.replace("END:VEVENT", &(alarm("PT30M") + "END:VEVENT"));
    wait_until("the 30 minutes reminder", 2 * SEC, || text(&file) == both);
}

/// R15: text in a field that a reload takes away does not go on holding the popup open.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r15_text_goes_with_its_field() {
    for read_only in [false, true] {
        let w = World::new("r15");
        w.click_to_focus(true);
        hold_sync(&w);
        event(&w, "r15", 12, "");
        let _keyboard = hold_keyboard(&w);
        let app = w.open();
        next_card();
        click(field(0));
        type_text("15");
        if read_only {
            std::fs::write(w.fantical_config("readonly"), "a\n").unwrap();
        } else {
            event(&w, "r15", 12, "X-JMAP-USEDEFAULTALERTS;VALUE=BOOLEAN:TRUE\r\n");
        }
        click(at::FILLER);
        holds_for("the popup stays open with text in the field", SEC, || app.window().is_some());
        end_sync(&w);
        wait_until("the popup to close once the field is gone", 2 * SEC, || app.window().is_none());
    }
}

/// R16: a failed write says so and keeps the text.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r16_a_failed_write_shows_and_keeps_the_text() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new("r16");
    let file = event(&w, "r16", 12, &alarm("PT30M"));
    let before = text(&file);
    let (_app, _) = open_card(&w);
    assert!(!card_warns());
    let folder = |mode| std::fs::set_permissions(file.parent().unwrap(), std::fs::Permissions::from_mode(mode)).unwrap();
    folder(0o555);
    click(field(1));
    type_text("15m\n");
    let warned = eventually(2 * SEC, card_warns);
    folder(0o755);
    assert!(warned, "no error is shown");
    assert!(text(&file) == before && w.calls().len() == 1);
    key("enter");
    wait_until("the reminder, from the text that stayed", 2 * SEC, || text(&file).contains("TRIGGER:-PT15M"));
    wait_until("the error to go", 2 * SEC, || !card_warns());
}

/// R17: a click on a reminder that is no longer in the file says so; the next good one clears that.
#[test]
#[ignore = "needs scripts/test-headless"]
fn r17_a_click_on_a_changed_event_shows() {
    let w = World::new("r17");
    let file = event(&w, "r17", 12, &(alarm("PT30M") + &alarm("PT2H")));
    let (_app, _) = open_card(&w);
    event(&w, "r17", 12, &alarm("PT2H"));
    let synced = text(&file);
    assert!(!card_warns());
    click(x(0));
    wait_until("the error", 2 * SEC, card_warns);
    holds_for("nothing is written or synced", SEC, || text(&file) == synced && w.calls().len() == 1);
    // The card was reloaded: the other reminder is the first now.
    click(x(0));
    wait_until("the other reminder to be gone", 2 * SEC, || !text(&file).contains("VALARM"));
    wait_until("the error to go", 2 * SEC, || !card_warns());
}
