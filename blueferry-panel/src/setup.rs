//! First-run setup, shown while BlueFerry has no iPhone configured: check the adapter,
//! scan, pair. The work is BlueFerry's own (`blueferry pairing-*`, see worker); this is
//! the state those helpers' answers lead through, and its screens.

use crate::wire::{Compat, Device, PairEvent};
use crate::worker::{Reply, Req, SCAN_SECONDS};
use eframe::egui::{self, Align, Label, Layout, RichText};

#[derive(Debug, Default)]
pub struct Setup {
    /// None while the adapter check runs.
    compat: Option<Result<Compat, String>>,
    devices: Vec<Device>,
    scanning: bool,
    /// Name of the phone being paired.
    pairing: Option<String>,
    /// A code the helper wants a yes or no for (empty: an approval without a code).
    confirm: Option<String>,
    /// A code to compare, with nothing to answer.
    code: String,
    /// Messages, contacts, notifications: which answer so far.
    transports: Option<(bool, bool, bool)>,
    note: String,
    error: Option<String>,
    /// Pairing finished: the steps left to do on the iPhone.
    done: Option<Vec<String>>,
}

impl Setup {
    /// Pairing is under way: the window must not close under it.
    pub fn busy(&self) -> bool {
        self.pairing.is_some()
    }

    pub fn finished(&self) -> bool {
        self.done.is_some()
    }

    /// Takes a worker reply about setup and says what to ask the worker next.
    pub fn on_reply(&mut self, reply: Reply) -> Vec<Req> {
        match reply {
            Reply::Compat(c) => {
                self.compat = Some(c);
                match &self.compat {
                    Some(Ok(c)) if c.blocked.is_empty() => vec![Req::Devices { adapter: c.adapter.clone(), scan: false }],
                    _ => Vec::new(),
                }
            }
            Reply::Devices(found) => {
                let scanned = std::mem::take(&mut self.scanning);
                match found {
                    Ok(devices) => {
                        self.note = if scanned && devices.is_empty() {
                            "No iPhone found. Keep its Bluetooth settings open and scan again.".into()
                        } else {
                            String::new()
                        };
                        self.devices = devices;
                    }
                    Err(e) => self.error = Some(e),
                }
                Vec::new()
            }
            Reply::Pair(event) => match event {
                // The helper asks whether this client started the pairing: the click on
                // Pair, which is the only thing that starts the helper, was that.
                PairEvent::Confirm { bind: true, .. } => vec![Req::PairAnswer(true)],
                PairEvent::Confirm { passkey, .. } => {
                    self.confirm = Some(passkey);
                    Vec::new()
                }
                PairEvent::Display(code) => {
                    self.code = code;
                    Vec::new()
                }
                PairEvent::Transports { map, pbap, ancs } => {
                    self.transports = Some((map, pbap, ancs));
                    Vec::new()
                }
                PairEvent::Done(Ok(steps)) => {
                    self.pairing = None;
                    self.done = Some(steps);
                    vec![Req::Refresh]
                }
                PairEvent::Done(Err(e)) => {
                    self.pairing = None;
                    self.confirm = None;
                    // The scanned phones stay listed, to try again without another scan.
                    self.error = Some(e);
                    Vec::new()
                }
            },
            _ => Vec::new(),
        }
    }

    /// Draws the current screen. Returns what to ask the worker, and true once the user
    /// leaves setup for the conversations.
    pub fn show(&mut self, ui: &mut egui::Ui) -> (Vec<Req>, bool) {
        let t = rustop_theme::cur();
        let mut reqs = Vec::new();
        let mut leave = false;
        if let Some(steps) = &self.done {
            ui.label(RichText::new("Paired").size(15.0).color(t.ok));
            ui.label(dim("Finish on the iPhone:"));
            for (i, step) in steps.iter().enumerate() {
                // The font has no ⓘ.
                ui.add(Label::new(format!("{}. {}", i + 1, step.replace('ⓘ', "(i)"))).wrap());
            }
            ui.add_space(4.0);
            leave = ui.button("Show conversations").clicked();
        } else if let Some(name) = self.pairing.clone() {
            self.pairing_screen(ui, &name, &mut reqs);
        } else {
            match self.compat.clone() {
                None => drop(ui.label(dim("Checking Bluetooth…"))),
                Some(Ok(c)) if c.blocked.is_empty() => self.pick_screen(ui, &c, &mut reqs),
                Some(Ok(Compat { blocked: why, .. })) | Some(Err(why)) => {
                    ui.label(RichText::new("Bluetooth isn't ready to pair").size(15.0));
                    ui.add(Label::new(RichText::new(why).color(t.warn)).wrap());
                    // shortcut: no button for BlueFerry's bluetoothd activation or its pairing
                    // options; `blueferry pair-setup` in a terminal covers those. Add them if this shows up.
                    ui.add(Label::new(dim("Fix that and check again, or run `blueferry pair-setup` in a terminal.")).wrap());
                    if ui.button("Check again").clicked() {
                        self.compat = None;
                        reqs.push(Req::Compat);
                    }
                }
            }
        }
        (reqs, leave)
    }

    fn pick_screen(&mut self, ui: &mut egui::Ui, c: &Compat, reqs: &mut Vec<Req>) {
        let t = rustop_theme::cur();
        ui.label(RichText::new("Pair an iPhone").size(15.0));
        ui.add(Label::new(dim("Unlock the iPhone and open Settings → Bluetooth, then scan.")).wrap());
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.scanning, egui::Button::new("Scan")).clicked() {
                self.scanning = true;
                self.error = None;
                self.note.clear();
                reqs.push(Req::Devices { adapter: c.adapter.clone(), scan: true });
            }
            if self.scanning {
                ui.label(dim(&format!("Looking for {SCAN_SECONDS} seconds…")));
            }
        });
        let mut picked = None;
        for d in &self.devices {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(!self.scanning, egui::Button::new("Pair")).clicked() {
                        picked = Some(d.clone());
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(Label::new(&d.name).truncate());
                        ui.add(Label::new(dim(if d.paired { "paired" } else { &d.mac })).truncate());
                    });
                });
            });
        }
        if let Some(d) = picked {
            self.error = None;
            self.confirm = None;
            self.code.clear();
            self.transports = None;
            self.pairing = Some(d.name);
            reqs.push(Req::Pair {
                mac: d.mac,
                adapter: if d.adapter.is_empty() { c.adapter.clone() } else { d.adapter },
                compatibility_mode: c.compatibility_mode,
                explicit_pairing: c.explicit_pairing,
            });
        }
        if let Some(e) = &self.error {
            ui.add(Label::new(RichText::new(e).color(t.error)).wrap());
        }
        if !self.note.is_empty() {
            ui.add(Label::new(dim(&self.note)).wrap());
        }
    }

    fn pairing_screen(&mut self, ui: &mut egui::Ui, name: &str, reqs: &mut Vec<Req>) {
        let t = rustop_theme::cur();
        ui.add(Label::new(RichText::new(format!("Pairing with {name}")).size(15.0)).truncate());
        let code = self.confirm.as_ref().unwrap_or(&self.code);
        if code.len() == 6 {
            ui.label(RichText::new(format!("{} {}", &code[..3], &code[3..])).size(30.0).color(t.accent));
        } else if !code.is_empty() {
            ui.label(RichText::new(code).size(30.0).color(t.accent));
        }
        match &self.confirm {
            Some(code) => {
                let ask = if code.is_empty() { "Approve pairing with this iPhone?" } else { "Does the iPhone show the same code?" };
                ui.label(ask);
                let mut answer = None;
                ui.horizontal(|ui| {
                    if ui.button("Yes, pair").clicked() {
                        answer = Some(true);
                    }
                    if ui.button("No").clicked() {
                        answer = Some(false);
                    }
                });
                if let Some(yes) = answer {
                    self.code = self.confirm.take().unwrap_or_default();
                    reqs.push(Req::PairAnswer(yes));
                }
            }
            None if self.code.is_empty() => {
                ui.add(Label::new(dim("Approve the pairing request on the iPhone. It can take 15 seconds to appear.")).wrap());
            }
            None => drop(ui.add(Label::new(dim("Confirm the same code on the iPhone.")).wrap())),
        }
        if let Some((map, pbap, ancs)) = self.transports {
            let mark = |on: bool| if on { "✓" } else { "…" };
            ui.label(format!("Messages {}   Contacts {}   Notifications {}", mark(map), mark(pbap), mark(ancs)));
        }
        ui.add_space(4.0);
        ui.add(
            Label::new(dim(
                "Then, on the iPhone: Settings → Bluetooth → (i) beside this computer, and turn on Show Message \
                 Notifications and Sync Contacts. The switches can take a minute to appear; reopen that page if they don't.",
            ))
            .wrap(),
        );
        ui.add_space(4.0);
        if ui.button("Stop pairing").clicked() {
            reqs.push(Req::PairCancel);
        }
    }
}

fn dim(text: &str) -> RichText {
    let t = rustop_theme::cur();
    RichText::new(text).size(12.5).color(t.dim)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> Compat {
        Compat { adapter: "hci0".into(), blocked: String::new(), compatibility_mode: false, explicit_pairing: false }
    }

    #[test]
    fn adapter_check_leads_to_the_known_devices() {
        let mut s = Setup::default();
        assert_eq!(s.on_reply(Reply::Compat(Ok(ready()))), [Req::Devices { adapter: "hci0".into(), scan: false }]);
        let mut s = Setup::default();
        assert_eq!(s.on_reply(Reply::Compat(Ok(Compat { blocked: "Bluetooth is off.".into(), ..ready() }))), []);
        assert_eq!(s.on_reply(Reply::Compat(Err("no adapter".into()))), []);
    }

    #[test]
    fn an_empty_scan_says_so() {
        let mut s = Setup { scanning: true, ..Setup::default() };
        s.on_reply(Reply::Devices(Ok(Vec::new())));
        assert!(!s.scanning && s.note.contains("No iPhone found"));
        s.on_reply(Reply::Devices(Ok(Vec::new())));
        assert!(s.note.is_empty(), "the plain listing isn't a failed scan");
        s.on_reply(Reply::Devices(Err("Bluetooth adapter not found".into())));
        assert_eq!(s.error.as_deref(), Some("Bluetooth adapter not found"));
    }

    #[test]
    fn pairing_answers_the_bind_question_and_asks_about_the_code() {
        let mut s = Setup { compat: Some(Ok(ready())), pairing: Some("iPhone".into()), ..Setup::default() };
        assert_eq!(s.on_reply(Reply::Pair(PairEvent::Confirm { passkey: String::new(), bind: true })), [Req::PairAnswer(true)]);
        assert_eq!(s.confirm, None, "nothing to ask the user yet");
        assert_eq!(s.on_reply(Reply::Pair(PairEvent::Confirm { passkey: "012345".into(), bind: false })), []);
        assert_eq!(s.confirm.as_deref(), Some("012345"), "the code is the user's to confirm");
        s.on_reply(Reply::Pair(PairEvent::Transports { map: true, pbap: false, ancs: false }));
        assert_eq!(s.transports, Some((true, false, false)));
        assert!(s.busy() && !s.finished());

        assert_eq!(s.on_reply(Reply::Pair(PairEvent::Done(Ok(vec!["Open Settings".into()])))), [Req::Refresh]);
        assert!(!s.busy() && s.finished());
    }

    #[test]
    fn a_failed_pairing_returns_to_the_list_with_the_reason() {
        let mut s = Setup { compat: Some(Ok(ready())), pairing: Some("iPhone".into()), confirm: Some("1".into()), ..Setup::default() };
        assert_eq!(s.on_reply(Reply::Pair(PairEvent::Done(Err("Pairing was cancelled on the iPhone".into())))), []);
        assert!(!s.busy() && !s.finished() && s.confirm.is_none());
        assert_eq!(s.error.as_deref(), Some("Pairing was cancelled on the iPhone"));
    }
}
