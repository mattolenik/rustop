//! The popup window: renders worker replies and sends requests. It never runs
//! a command itself.

use crate::model::{self, Network, Snapshot};
use crate::sway_focus;
use crate::worker::{self, Handle, Reply, Req};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Key, Layout, RichText, Sense, Stroke, Vec2, vec2,
};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const ROW_H: f32 = 30.0;
const REFOCUS_EVERY: Duration = Duration::from_secs(10);
const SCANNING: &str = "Scanning…";
const RESCAN: &str = "\u{F0450}";
const LOCK: &str = "\u{F033E}";
const SETTINGS: &str = "\u{F0493}";

#[derive(Debug, Clone, PartialEq)]
pub enum View {
    List,
    Details { ssid: String },
    ConfirmForget { ssid: String, uuid: String },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EscapeAction {
    ClearField,
    CloseField,
    Back,
    Close,
}

/// Escape goes back one level: password text, password field, card, window.
pub fn escape(view: &View, field_text: &str, field_open: bool) -> EscapeAction {
    match (field_open, view) {
        (true, _) if !field_text.is_empty() => EscapeAction::ClearField,
        (true, _) => EscapeAction::CloseField,
        (false, View::List) => EscapeAction::Close,
        (false, _) => EscapeAction::Back,
    }
}

/// On focus gain, refresh unless the data is under [`REFOCUS_EVERY`] old.
pub fn should_refocus_refresh(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= REFOCUS_EVERY)
}

/// A password goes to nmcli on stdin one line at a time.
pub fn password_ok(pw: &str) -> bool {
    !pw.is_empty() && !pw.contains(['\n', '\r'])
}

/// Long IPv6 addresses keep their first and last group: `fd47:…:32e1/64`.
fn short_addr(a: &str) -> String {
    let (addr, prefix) = a.split_once('/').map_or((a, None), |(x, p)| (x, Some(p)));
    let groups: Vec<&str> = addr.split(':').collect();
    if addr.len() <= 20 || groups.len() < 3 {
        return a.to_string();
    }
    let mut out = format!("{}:…:{}", groups[0], groups[groups.len() - 1]);
    if let Some(p) = prefix {
        out.push('/');
        out.push_str(p);
    }
    out
}

fn signal_text(signal: u8, dbm: Option<i32>) -> String {
    match dbm {
        Some(d) if d < 0 => format!("{signal} %  (\u{2212}{} dBm)", d.unsigned_abs()),
        Some(d) => format!("{signal} %  ({d} dBm)"),
        None => format!("{signal} %"),
    }
}

/// Opens nmtui in its own terminal, detached from the popup.
fn open_settings() -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let mut child = Command::new("ghostty")
        .args(["--class=me.olenik.nmtui", "-e", "nmtui"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("Couldn't start ghostty: {e}"))?;
    // Reap it when it exits so it doesn't linger as a zombie.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The inline password field under a row.
struct PwField {
    ssid: String,
    text: String,
    /// The worker said the saved password failed; this one replaces it.
    retry_saved: bool,
    error: Option<String>,
    /// Focus it (and select its text) on the next frame.
    focus: bool,
    select: bool,
    /// Sent to the worker; a successful `Done` closes it.
    sent: bool,
}

pub struct App {
    handle: Option<Handle>,
    snap: Option<Snapshot>,
    busy: Option<String>,
    status: Option<Result<String, String>>,
    view: View,
    pw: Option<PwField>,
    /// Network that needs the settings app (enterprise etc.).
    unsupported: Option<String>,
    focused: bool,
    /// Whether sway focuses on click only (read off-thread), and when focus was lost.
    click_to_focus: Arc<AtomicBool>,
    blurred: Option<Instant>,
    last_refresh: Option<Instant>,
    /// Set when `WIFI_PANEL_TIMING=1`: launch time, reported on the first frame.
    timing: Option<Instant>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, started: Instant) -> App {
        rustop_common::init(&cc.egui_ctx);
        let timing =
            (std::env::var_os("WIFI_PANEL_TIMING").is_some_and(|v| v == "1")).then_some(started);
        App {
            // The worker refreshes and rescans on its own when it starts.
            handle: Some(worker::spawn(cc.egui_ctx.clone())),
            snap: None,
            busy: None,
            status: None,
            view: View::List,
            pw: None,
            unsupported: None,
            focused: false,
            click_to_focus: sway_focus::click_to_focus(),
            blurred: None,
            last_refresh: Some(Instant::now()),
            timing,
        }
    }

    fn send(&mut self, req: Req) {
        self.status = None;
        if let Some(h) = &self.handle {
            h.send(req);
        }
    }

    /// A scan is running: the rescan button's own, or the one after the
    /// radio was switched on.
    fn scanning(&self) -> bool {
        matches!(self.busy.as_deref(), Some(SCANNING | worker::LOOKING))
    }

    fn network(&self, ssid: &str) -> Option<&Network> {
        self.snap.as_ref()?.networks.iter().find(|n| n.ssid == ssid)
    }

    /// Why the list can't be shown, if it can't.
    fn unavailable(&self) -> Option<(&'static str, Option<String>)> {
        let snap = self.snap.as_ref()?;
        if let Some(e) = &snap.error {
            Some(("NetworkManager isn't running", Some(e.clone())))
        } else if snap.device.is_none() {
            Some(("No Wi-Fi device", None))
        } else if snap.radio == Some(false) {
            Some(("Wi-Fi is off", None))
        } else {
            None
        }
    }

    fn receive(&mut self) {
        let Some(h) = &self.handle else { return };
        let replies: Vec<Reply> = h.rx.try_iter().collect();
        for reply in replies {
            // A busy status lasts until the next reply of any other kind.
            if !matches!(reply, Reply::Busy(_)) {
                self.busy = None;
            }
            match reply {
                Reply::Busy(text) => self.busy = Some(text),
                Reply::Snapshot(s) => {
                    self.snap = Some(s);
                    self.last_refresh = Some(Instant::now());
                    self.settle();
                }
                Reply::Done(r) => {
                    // The answer to a sent password: success closes the field,
                    // any other failure leaves it open for another try.
                    if self.pw.as_ref().is_some_and(|p| p.sent) {
                        if r.is_ok() {
                            self.pw = None;
                        } else if let Some(p) = &mut self.pw {
                            p.sent = false;
                        }
                    }
                    self.status = Some(r);
                }
                Reply::NeedPassword {
                    ssid,
                    retry_saved,
                    error,
                } => {
                    let text = match self.pw.take() {
                        Some(p) if p.ssid == ssid => p.text,
                        _ => String::new(),
                    };
                    self.view = View::List;
                    self.pw = Some(PwField {
                        ssid,
                        select: !text.is_empty(),
                        text,
                        retry_saved,
                        error,
                        focus: true,
                        sent: false,
                    });
                }
                Reply::Unsupported { ssid } => {
                    self.pw = None;
                    self.unsupported = Some(ssid);
                }
            }
        }
    }

    /// After a snapshot: drop views and fields for networks that are gone.
    fn settle(&mut self) {
        let gone = |app: &App, ssid: &str| app.network(ssid).is_none();
        let back = match &self.view {
            View::List => false,
            View::Details { ssid } | View::ConfirmForget { ssid, .. } => {
                gone(self, ssid) || self.unavailable().is_some()
            }
        };
        if back {
            self.view = View::List;
        }
        if self.pw.as_ref().is_some_and(|p| gone(self, &p.ssid)) {
            self.pw = None;
        }
        if self.unsupported.as_deref().is_some_and(|s| gone(self, s)) {
            self.unsupported = None;
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }
        let field_open = self.view == View::List && self.pw.is_some();
        let text = self.pw.as_ref().map_or("", |p| p.text.as_str());
        match escape(&self.view, text, field_open) {
            EscapeAction::ClearField => {
                if let Some(p) = &mut self.pw {
                    p.text.clear();
                    p.error = None;
                    p.focus = true;
                }
            }
            EscapeAction::CloseField => self.pw = None,
            EscapeAction::Back => {
                self.view = match &self.view {
                    View::ConfirmForget { ssid, .. } => View::Details { ssid: ssid.clone() },
                    _ => View::List,
                }
            }
            EscapeAction::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    /// Refreshes on regaining focus, rate-limited. Closes after focus is lost, but
    /// only when sway focuses on click (see sway_focus), and not while a password
    /// is being asked for: that is when you click away to copy one.
    fn refocus(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        let now = Instant::now();
        if focused && !self.focused && should_refocus_refresh(self.last_refresh, now) {
            self.last_refresh = Some(now);
            if let Some(h) = &self.handle {
                h.send(Req::Refresh);
            }
        }
        self.blurred = sway_focus::blur_since(self.blurred, self.focused, focused, now);
        if let Some(gone) = self.blurred.map(|t| t.elapsed())
            && self.pw.is_none()
        {
            let click_to_focus = self.click_to_focus.load(Ordering::Relaxed);
            if sway_focus::closes_on_blur(click_to_focus, false, Some(gone)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if click_to_focus {
                ctx.request_repaint_after(sway_focus::BLUR_GRACE.saturating_sub(gone));
            }
        }
        self.focused = focused;
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.set_height(28.0);
            ui.label(RichText::new("Wi-Fi").size(17.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let radio = self.snap.as_ref().and_then(|s| {
                    if s.error.is_some() || s.device.is_none() {
                        None
                    } else {
                        s.radio
                    }
                });
                if let Some(on) = radio
                    && toggle(ui, on).clicked()
                {
                    self.send(Req::Radio(!on));
                }
                ui.add_space(6.0);
                if self.scanning() {
                    ui.add_sized(vec2(24.0, 24.0), egui::Spinner::new().size(16.0));
                } else {
                    let enabled = self.snap.is_some() && self.unavailable().is_none();
                    let b = egui::Button::new(RichText::new(RESCAN).size(17.0)).frame(false);
                    if ui.add_enabled(enabled, b).on_hover_text("Rescan").clicked() {
                        self.send(Req::Rescan);
                    }
                }
            });
        });
    }

    fn footer(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        ui.add_space(4.0);
        let line = if let Some(b) = &self.busy {
            Some((b.clone(), t.dim))
        } else {
            match &self.status {
                Some(Ok(m)) => Some((m.clone(), t.dim)),
                Some(Err(e)) => Some((e.clone(), t.error)),
                None => None,
            }
        };
        if let Some((text, color)) = line {
            ui.add(egui::Label::new(RichText::new(text).size(13.0).color(color)).truncate());
        }
        let b = egui::Button::new(
            RichText::new(format!("{SETTINGS} Network settings"))
                .size(13.5)
                .color(t.dim),
        )
        .frame(false);
        if ui.add(b).clicked()
            && let Err(e) = open_settings()
        {
            self.status = Some(Err(e));
        }
        ui.add_space(2.0);
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let Some(snap) = &self.snap else {
            ui.label(RichText::new("Loading…").color(t.dim));
            return;
        };
        if let Some((line, detail)) = self.unavailable() {
            ui.add_space(8.0);
            ui.label(RichText::new(line).size(15.0));
            if let Some(d) = detail {
                ui.add(egui::Label::new(RichText::new(d).size(12.5).color(t.error)).wrap());
            }
            return;
        }
        if snap.networks.is_empty() {
            let text = if self.scanning() {
                worker::LOOKING
            } else {
                "No networks found"
            };
            ui.add_space(8.0);
            ui.label(RichText::new(text).color(t.dim));
            return;
        }
        let networks = snap.networks.clone();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for net in &networks {
                    let r = row(ui, net);
                    if r.clicked() {
                        self.unsupported = None;
                        if net.current {
                            self.view = View::Details {
                                ssid: net.ssid.clone(),
                            };
                        } else if self.pw.as_ref().is_some_and(|p| p.ssid == net.ssid) {
                            self.pw.as_mut().unwrap().focus = true;
                        } else {
                            self.pw = None;
                            self.send(Req::Connect {
                                ssid: net.ssid.clone(),
                            });
                        }
                    } else if r.secondary_clicked() && net.saved.is_some() {
                        self.view = View::Details {
                            ssid: net.ssid.clone(),
                        };
                    }
                    if self.pw.as_ref().is_some_and(|p| p.ssid == net.ssid) {
                        self.password_field(ui);
                    }
                    if self.unsupported.as_deref() == Some(net.ssid.as_str()) {
                        indented(ui, |ui| {
                            ui.label(
                                RichText::new("Use Network settings for this network")
                                    .size(13.0)
                                    .color(t.warn),
                            );
                        });
                    }
                }
            });
    }

    fn password_field(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let mut submit = None;
        indented(ui, |ui| {
            let Some(p) = &mut self.pw else { return };
            let id = ui.make_persistent_id(("password", &p.ssid));
            let hint = if p.retry_saved {
                "New password"
            } else {
                "Password"
            };
            // At rest a field has a button's fill; the outline tells them apart.
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, t.raised);
            let mut out = egui::TextEdit::singleline(&mut p.text)
                .id(id)
                .password(true)
                .hint_text(hint)
                .desired_width(ui.available_width() - 8.0)
                .show(ui);
            if p.focus {
                out.response.request_focus();
                p.focus = false;
            }
            if p.select {
                let n = p.text.chars().count();
                out.state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(n),
                    )));
                out.state.store(ui.ctx(), id);
                p.select = false;
            }
            if out.response.changed() {
                p.error = None;
            }
            if out.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                if password_ok(&p.text) {
                    p.sent = true;
                    p.error = None;
                    submit = Some(Req::Password {
                        ssid: p.ssid.clone(),
                        password: p.text.clone(),
                    });
                } else {
                    p.error = Some("Enter a password".into());
                    p.focus = true;
                }
            }
            if let Some(e) = &p.error {
                ui.add(egui::Label::new(RichText::new(e).size(12.5).color(t.error)).wrap());
            }
        });
        if let Some(req) = submit {
            self.send(req);
        }
    }

    fn details(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let (ssid, confirm) = match &self.view {
            View::Details { ssid } => (ssid.clone(), None),
            View::ConfirmForget { ssid, uuid } => (ssid.clone(), Some(uuid.clone())),
            View::List => return,
        };
        let Some(net) = self.network(&ssid).cloned() else {
            self.view = View::List;
            return;
        };
        ui.horizontal(|ui| {
            let back = egui::Button::new(RichText::new(format!("← {}", net.ssid)).size(16.0))
                .frame(false)
                .truncate();
            if ui.add(back).clicked() {
                self.view = View::List;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if net.current {
                    ui.label(RichText::new("✓ Connected").color(t.accent));
                } else {
                    ui.label(RichText::new("Saved").color(t.dim));
                }
            });
        });
        ui.add_space(6.0);
        let mut rows: Vec<(&str, String)> = Vec::new();
        let security = if net.secured() {
            net.security.clone()
        } else {
            "Open".to_string()
        };
        if net.current {
            let details = self.snap.as_ref().and_then(|s| s.details.clone());
            let link = details.as_ref().map(|d| d.link.clone()).unwrap_or_default();
            rows.push((
                "Band",
                format!("{} · channel {}", model::band(net.freq_mhz), net.chan),
            ));
            rows.push(("Signal", signal_text(net.signal, link.dbm)));
            let rates: Vec<String> = [("RX", &link.rx), ("TX", &link.tx)]
                .into_iter()
                .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k} {v}")))
                .collect();
            if !rates.is_empty() {
                rows.push(("Link", rates.join(" · ")));
            }
            rows.push(("Security", security));
            if let Some(d) = details.map(|d| d.info) {
                if let Some(v) = d.ipv4 {
                    rows.push(("IPv4", v));
                }
                if let Some(v) = d.gateway {
                    rows.push(("Gateway", v));
                }
                for (i, v) in d.dns.into_iter().enumerate() {
                    rows.push((if i == 0 { "DNS" } else { "" }, v));
                }
                for (i, v) in d.ipv6.iter().enumerate() {
                    rows.push((if i == 0 { "IPv6" } else { "" }, short_addr(v)));
                }
            }
        } else {
            rows.push(("Security", security));
        }
        egui::Grid::new("details")
            .num_columns(2)
            .spacing(vec2(12.0, 5.0))
            .show(ui, |ui| {
                for (k, v) in rows {
                    ui.label(RichText::new(k).color(t.dim));
                    ui.add(egui::Label::new(v).truncate());
                    ui.end_row();
                }
            });
        ui.add_space(10.0);
        if let Some(uuid) = confirm {
            ui.label(format!("Forget {}?", net.ssid));
            ui.horizontal(|ui| {
                // egui knows the button's state, and so its fill, beforehand.
                let last = ui.ctx().read_response(ui.next_auto_id());
                let state = last.map(|r| r.widget_state()).unwrap_or_default();
                let fill = ui.visuals().widgets.state(state).weak_bg_fill;
                let forget = egui::Button::new(RichText::new("Forget").color(t.on(fill, t.error)));
                if ui.add(forget).clicked() {
                    self.view = View::List;
                    self.send(Req::Forget { uuid });
                }
                if ui.button("Cancel").clicked() {
                    self.view = View::Details { ssid: ssid.clone() };
                }
            });
            return;
        }
        ui.horizontal(|ui| {
            if net.current {
                if ui.button("Disconnect").clicked() {
                    self.view = View::List;
                    self.send(Req::Disconnect);
                }
            } else if ui.button("Connect").clicked() {
                self.view = View::List;
                self.send(Req::Connect {
                    ssid: net.ssid.clone(),
                });
            }
            if let Some(p) = &net.saved
                && ui.button("Forget").clicked()
            {
                self.view = View::ConfirmForget {
                    ssid: net.ssid.clone(),
                    uuid: p.uuid.clone(),
                };
            }
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if let Some(t) = self.timing.take() {
            eprintln!(
                "wifi-panel: first frame after {} ms",
                t.elapsed().as_millis()
            );
        }
        let t = rustop_common::cur();
        let ctx = ui.ctx().clone();
        self.receive();
        self.refocus(&ctx);
        self.handle_keys(&ctx);
        // The list's state lines take over from any card.
        if self.view != View::List && self.unavailable().is_some() {
            self.view = View::List;
        }
        let frame = |m: f32| egui::Frame::new().fill(t.bg).inner_margin(vec2(12.0, m));
        egui::Panel::top("header")
            .frame(frame(8.0))
            .show_separator_line(true)
            .show(ui, |ui| self.header(ui));
        egui::Panel::bottom("footer")
            .frame(frame(6.0))
            .show_separator_line(true)
            .show(ui, |ui| self.footer(ui));
        egui::CentralPanel::default()
            .frame(frame(6.0))
            .show(ui, |ui| match self.view {
                View::List => self.list(ui),
                _ => self.details(ui),
            });
    }

    fn on_exit(&mut self) {
        // Kills `nmcli monitor` and stops the worker without waiting, so the
        // window closes at once; main waits for the worker afterwards.
        // (ViewportCommand::Visible(false) is a no-op on Wayland.)
        if let Some(h) = self.handle.take() {
            h.shutdown();
        }
    }
}

/// Content indented to line up with the SSIDs.
fn indented(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.add_space(30.0);
        ui.vertical(add);
    });
    ui.add_space(4.0);
}

/// One network: signal, SSID, then fixed columns for saved, lock and ✓.
fn row(ui: &mut egui::Ui, net: &Network) -> egui::Response {
    let t = rustop_common::cur();
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter();
    let fill = if resp.hovered() { t.surface } else { t.bg };
    p.rect_filled(rect, 6.0, fill);
    let color = t.on(fill, if net.current { t.accent } else { t.text });
    let y = rect.center().y;
    let font = FontId::proportional(14.5);
    p.text(
        egui::pos2(rect.left() + 6.0, y),
        Align2::LEFT_CENTER,
        model::signal_icon(net.signal),
        FontId::proportional(17.0),
        color,
    );
    let right = rect.right() - 8.0;
    if net.current {
        p.text(
            egui::pos2(right, y),
            Align2::RIGHT_CENTER,
            "✓",
            font.clone(),
            color,
        );
    }
    if net.secured() {
        p.text(
            egui::pos2(right - 26.0, y),
            Align2::RIGHT_CENTER,
            LOCK,
            font.clone(),
            color,
        );
    }
    if net.saved.is_some() {
        p.text(
            egui::pos2(right - 50.0, y),
            Align2::RIGHT_CENTER,
            "saved",
            FontId::proportional(11.5),
            t.on(fill, t.dim),
        );
    }
    let x = rect.left() + 30.0;
    let width = (right - 96.0 - x).max(10.0);
    let mut job = egui::text::LayoutJob::simple_singleline(net.ssid.clone(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    p.galley(egui::pos2(x, y - galley.size().y / 2.0), galley, color);
    resp
}

/// The radio switch: a small pill with a knob.
fn toggle(ui: &mut egui::Ui, on: bool) -> egui::Response {
    let t = rustop_common::cur();
    let size = Vec2::new(34.0, 18.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_text(if on {
        "Turn Wi-Fi off"
    } else {
        "Turn Wi-Fi on"
    });
    let p = ui.painter();
    let r = rect.height() / 2.0;
    let (fill, knob): (Color32, Color32) = if on {
        (t.accent, t.bg)
    } else {
        (t.raised, t.on(t.raised, t.dim))
    };
    p.rect(rect, r, fill, Stroke::NONE, egui::StrokeKind::Inside);
    let cx = if on {
        rect.right() - r
    } else {
        rect.left() + r
    };
    p.circle_filled(egui::pos2(cx, rect.center().y), r - 3.0, knob);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn escape_levels() {
        assert_eq!(escape(&View::List, "abc", true), EscapeAction::ClearField);
        assert_eq!(escape(&View::List, "", true), EscapeAction::CloseField);
        let details = View::Details { ssid: "A".into() };
        assert_eq!(escape(&details, "", false), EscapeAction::Back);
        let confirm = View::ConfirmForget {
            ssid: "A".into(),
            uuid: "u".into(),
        };
        assert_eq!(escape(&confirm, "", false), EscapeAction::Back);
        assert_eq!(escape(&View::List, "", false), EscapeAction::Close);
    }

    #[test]
    fn refocus_rate_limit() {
        let now = Instant::now() + Duration::from_secs(60);
        assert!(should_refocus_refresh(None, now));
        assert!(!should_refocus_refresh(
            Some(now - Duration::from_secs(9)),
            now
        ));
        assert!(should_refocus_refresh(
            Some(now - Duration::from_secs(10)),
            now
        ));
    }

    #[test]
    fn password_rules() {
        assert!(!password_ok(""));
        assert!(!password_ok("a\nb"));
        assert!(!password_ok("a\rb"));
        assert!(password_ok("  x  "));
    }

    #[test]
    fn long_ipv6_is_shortened() {
        assert_eq!(
            short_addr("fd47:1c0:4a01:5c30:1234:5678:9abc:32e1/64"),
            "fd47:…:32e1/64"
        );
        assert_eq!(short_addr("fe80::1/64"), "fe80::1/64");
        assert_eq!(short_addr("192.168.4.205/16"), "192.168.4.205/16");
    }

    #[test]
    fn signal_with_dbm() {
        assert_eq!(signal_text(45, Some(-74)), "45 %  (\u{2212}74 dBm)");
        assert_eq!(signal_text(45, None), "45 %");
    }
}
