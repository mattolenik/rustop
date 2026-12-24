//! The eframe application: header with system activity, process tree below.

use crate::kill::{self, LiveSignaller};
use crate::procs::{ProcKey, ProcSampler, Process, Users};
use crate::sysinfo::{History, SystemSampler, SystemSnapshot};
use crate::tree::{Tree, build_tree};
use crate::view::{Row, SortKey, SortSpec, ViewState, first_match, order_map, visible_rows};
use crate::{fmt, theme};
use eframe::egui::{
    self, Align2, Color32, FontId, Id, Key, Rect, RichText, Sense, Stroke, Vec2, pos2,
};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const SAMPLE_EVERY: Duration = Duration::from_secs(1);
const ROW_H: f32 = 20.0;
const FILTER_ID: &str = "filter";

/// Column widths in points. The name column takes what's left.
const COL_PID: f32 = 64.0;
const COL_CPU: f32 = 64.0;
const COL_MEM: f32 = 64.0;
const COL_USER: f32 = 88.0;
const COL_STATE: f32 = 48.0;
const PAD: f32 = 8.0;

pub struct App {
    /// The detach button was used (one-way): it goes away, and Escape no longer
    /// closes the window (the × button still does).
    detached: bool,
    /// sway moves focus only on click, so losing focus means the user clicked off.
    click_to_focus: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// When focus was lost, until it returns or the popup closes.
    blurred: Option<Instant>,
    was_focused: bool,
    sys: SystemSampler,
    snap: SystemSnapshot,
    last_sample: Instant,

    procs: ProcSampler,
    users: Users,
    /// The latest process list, kept so the kernel-thread toggle can rebuild
    /// the tree without waiting for the next sample.
    latest: Vec<Process>,
    tree: Tree,
    view: ViewState,
    rows: Vec<Row>,
    selected: Option<ProcKey>,
    frozen: Option<HashMap<ProcKey, usize>>,
    pointer_over_list: bool,
    show_kernel: bool,
    dying: HashSet<ProcKey>,
    status: String,

    first_frame: bool,
    /// Row index to bring into view on the next frame.
    scroll_to: Option<usize>,
    /// Last list viewport: (scroll offset, height).
    list_viewport: (f32, f32),
    /// Where each row was painted last frame, so tests can aim clicks.
    #[cfg(test)]
    painted: Vec<(ProcKey, Rect)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, sort: SortSpec) -> App {
        rustop_common::init(&cc.egui_ctx);
        let mut app = App::build();
        app.view.sort = sort;
        app
    }

    fn build() -> App {
        let now = Instant::now();
        let mut sys = SystemSampler::new();
        let snap = sys.sample(now);
        let mut procs = ProcSampler::new();
        let latest = procs.sample(sys.last_total_delta(), sys.ncores());
        let tree = build_tree(latest.clone(), false);
        App {
            detached: false,
            click_to_focus: crate::sway_focus::click_to_focus(),
            blurred: None,
            was_focused: false,
            sys,
            snap,
            last_sample: now,
            procs,
            users: Users::load(),
            latest,
            tree,
            view: ViewState::default(),
            rows: Vec::new(),
            selected: None,
            frozen: None,
            pointer_over_list: false,
            show_kernel: false,
            dying: HashSet::new(),
            status: String::new(),
            first_frame: true,
            scroll_to: None,
            list_viewport: (0.0, 0.0),
            #[cfg(test)]
            painted: Vec::new(),
        }
    }

    /// Resamples once at least a second has passed since the last sample.
    fn tick(&mut self, now: Instant) {
        if now.duration_since(self.last_sample) < SAMPLE_EVERY {
            return;
        }
        self.snap = self.sys.sample(now);
        self.latest = self.procs.sample(self.sys.last_total_delta(), self.sys.ncores());
        self.rebuild_tree();
        self.last_sample = now;
    }

    fn rebuild_tree(&mut self) {
        self.tree = build_tree(self.latest.clone(), self.show_kernel);
        if let Some(sel) = self.selected
            && !self.tree.index.contains_key(&sel)
        {
            self.selected = None;
        }
        self.dying.retain(|k| self.tree.index.contains_key(k));
    }

    /// Recomputes the visible rows, freezing their order while the user is
    /// pointing at the list or has a row selected.
    fn refresh_rows(&mut self) {
        let freeze = self.pointer_over_list || self.selected.is_some();
        if freeze && self.frozen.is_none() {
            self.frozen = Some(order_map(&self.rows));
        } else if !freeze {
            self.frozen = None;
        }
        self.rows = visible_rows(&self.tree, &self.view, self.frozen.as_ref());
        // Never keep a selection the user can't see: Kill would hit it.
        if let Some(sel) = self.selected
            && !self.rows.iter().any(|r| r.key == sel)
        {
            self.selected = None;
        }
    }

    fn sort_by(&mut self, key: SortKey) {
        self.view.sort = self.view.sort.clicked(key);
        if self.frozen.is_some() {
            // Re-sort once, then hold the new order.
            let fresh = visible_rows(&self.tree, &self.view, None);
            self.frozen = Some(order_map(&fresh));
        }
    }

    fn selected_index(&self) -> Option<usize> {
        let sel = self.selected?;
        self.rows.iter().position(|r| r.key == sel)
    }

    fn select_index(&mut self, i: usize) {
        if let Some(row) = self.rows.get(i) {
            self.selected = Some(row.key);
            self.scroll_to = Some(i);
        }
    }

    /// A fresh process tree for force kills. A throwaway sampler keeps the
    /// CPU% deltas of the regular sampling undisturbed.
    fn fresh_tree(&self) -> Tree {
        build_tree(ProcSampler::new().sample(0, 1), self.show_kernel)
    }

    /// Delete: one SIGTERM to the selected process, nothing more.
    /// Force: SIGKILL to it and everything below it.
    fn kill_selected(&mut self, force: bool) {
        let Some(key) = self.selected else { return };
        let Some(node) = self.tree.get(key) else { return };
        let (name, user) = (node.proc.name.clone(), self.users.name(node.proc.uid));
        if !force {
            let o = kill::terminate(&mut LiveSignaller, key);
            if o.sent > 0 {
                self.dying.insert(key);
            }
            self.status = kill::message_term(&name, &o, &user);
            return;
        }
        // What's on screen plus a fresh read: children started since the last
        // sample are caught, and a just-exited row still cleans up.
        let own = std::process::id() as i32;
        let targets = kill::merge_targets(
            &kill::snapshot(&self.tree, key, own),
            &kill::snapshot(&self.fresh_tree(), key, own),
        );
        let o = kill::force(&mut LiveSignaller, &targets);
        self.status = kill::message_force(&name, targets.len(), &o, &user);
        self.dying.extend(targets);
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let filter_id = Id::unique(FILTER_ID);
        let filter_focused = ctx.memory(|m| m.has_focus(filter_id));
        let (del, shift) = ctx.input(|i| (i.key_pressed(Key::Delete), i.modifiers.shift));
        if del && !filter_focused {
            self.kill_selected(shift);
        }
        let (up, down, left, right, escape, typed) = ctx.input(|i| {
            let typed: String = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect();
            (
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::ArrowRight),
                i.key_pressed(Key::Escape),
                typed,
            )
        });

        if up || down {
            let next = match (self.selected_index(), up) {
                (None, _) => 0,
                (Some(i), true) => i.saturating_sub(1),
                (Some(i), false) => (i + 1).min(self.rows.len().saturating_sub(1)),
            };
            self.select_index(next);
            // So Delete acts on what's highlighted; typing returns to the filter.
            if filter_focused && self.selected.is_some() {
                ctx.memory_mut(|m| m.surrender_focus(filter_id));
            }
        }

        if !filter_focused {
            // While filtering, expansion follows the filter; don't change
            // `expanded` behind the user's back.
            if let Some(i) = self.selected_index().filter(|_| self.view.filter.is_empty()) {
                let row = &self.rows[i];
                if right && row.count.is_some() {
                    self.view.expanded.insert(row.key);
                }
                if left {
                    self.view.expanded.remove(&row.key);
                }
            }
            // Typing while the list has focus goes to the filter: focusing it
            // is enough, since the filter then takes this frame's text itself.
            if !typed.is_empty() {
                ctx.memory_mut(|m| m.request_focus(filter_id));
            }
        }

        if escape {
            if !self.view.filter.is_empty() {
                self.view.filter.clear();
                ctx.memory_mut(|m| m.request_focus(filter_id));
            } else if self.selected.is_some() {
                self.selected = None;
            } else if !self.detached {
                // A detached window is a normal app: it closes from its × button only.
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn header(&self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let s = &self.snap;
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);

        ui.horizontal(|ui| {
            label(ui, format!("CPU {:>3.0}%", s.cpu_pct), t.text);
            sparkline(ui, &self.sys.cpu_history);
            ui.add_space(12.0);
            label(ui, format!("Load {:.2} {:.2} {:.2}", s.load[0], s.load[1], s.load[2]), t.text);
            ui.add_space(12.0);
            label(ui, format!("Up {}", fmt::uptime(s.uptime_secs)), t.dim);
        });

        ui.horizontal(|ui| {
            core_bars(ui, &s.core_pct);
            ui.add_space(12.0);
            label(ui, format!("iowait {:.0}%", s.iowait_pct), t.dim);
        });

        ui.horizontal(|ui| {
            label(ui, format!("Mem {}/{}", fmt::bytes(s.mem_used), fmt::bytes(s.mem_total)), t.text);
            sparkline(ui, &self.sys.mem_history);
            ui.add_space(12.0);
            let swap_color = if s.swap_used > 0 { t.warn } else { t.dim };
            label(ui, format!("Swap {}/{}", fmt::bytes(s.swap_used), fmt::bytes(s.swap_total)), swap_color);
        });

        ui.horizontal(|ui| {
            let psi = [("cpu", s.psi_cpu), ("mem", s.psi_mem), ("io", s.psi_io)];
            if psi.iter().any(|(_, v)| v.is_some()) {
                label(ui, "Pressure".into(), t.dim);
                for (name, v) in psi {
                    if let Some(v) = v {
                        label(ui, format!("{name} {v:.0}%"), theme::psi_color(&t, v));
                    }
                }
                ui.add_space(12.0);
            }
            if let (Some(r), Some(w)) = (s.disk_read_bps, s.disk_write_bps) {
                label(ui, format!("Disk r {}  w {}", fmt::rate(r), fmt::rate(w)), t.text);
            }
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        ui.horizontal(|ui| {
            label(ui, "Filter".into(), t.dim);
            let field = egui::TextEdit::singleline(&mut self.view.filter)
                .id(Id::unique(FILTER_ID))
                .desired_width(240.0)
                .font(egui::TextStyle::Monospace);
            let resp = ui
                .scope(|ui| {
                    // At rest a field has a button's fill; the outline tells them apart.
                    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, t.raised);
                    ui.add(field)
                })
                .inner;
            if self.first_frame {
                resp.request_focus();
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                match first_match(&self.rows) {
                    Some(key) => {
                        self.selected = Some(key);
                        self.scroll_to = self.rows.iter().position(|r| r.key == key);
                    }
                    None => resp.request_focus(),
                }
            }
            if resp.changed() {
                self.selected = None;
            }

            let mut show_kernel = self.show_kernel;
            if ui.checkbox(&mut show_kernel, "kernel threads").changed() {
                self.show_kernel = show_kernel;
                self.rebuild_tree();
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let has_sel = self.selected.is_some();
                if ui.add_enabled(has_sel, egui::Button::new("Force")).clicked() {
                    self.kill_selected(true);
                }
                if ui.add_enabled(has_sel, egui::Button::new("Kill")).clicked() {
                    self.kill_selected(false);
                }
            });
        });
    }

    fn column_header(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::hover());
        let cols = Columns::new(rect);
        let painter = ui.painter_at(rect);
        let font = FontId::monospace(13.0);
        let sort = self.view.sort;

        let header = |ui: &mut egui::Ui, r: Rect, text: &str, key: Option<SortKey>, right: bool| {
            let arrow = match key {
                Some(k) if k == sort.key => if sort.descending { " ▼" } else { " ▲" },
                _ => "",
            };
            let (pos, align) = if right {
                (pos2(r.right() - PAD, r.center().y), Align2::RIGHT_CENTER)
            } else {
                (pos2(r.left() + PAD, r.center().y), Align2::LEFT_CENTER)
            };
            painter.text(pos, align, format!("{text}{arrow}"), font.clone(), t.dim);
            if let Some(k) = key
                && ui.interact(r, Id::unique(("sort", text)), Sense::click()).clicked()
            {
                return Some(k);
            }
            None
        };

        let clicked = [
            header(ui, cols.pid, "PID", Some(SortKey::Pid), true),
            header(ui, cols.name, "Name", Some(SortKey::Name), false),
            header(ui, cols.cpu, "CPU%", Some(SortKey::Cpu), true),
            header(ui, cols.mem, "Mem", Some(SortKey::Mem), true),
            header(ui, cols.user, "User", None, false),
            header(ui, cols.state, "State", None, false),
        ]
        .into_iter()
        .flatten()
        .next();

        if self.frozen.is_some() {
            painter.text(
                pos2(cols.name.right() - PAD, cols.name.center().y),
                Align2::RIGHT_CENTER,
                "sorting paused",
                FontId::monospace(11.0),
                t.dim,
            );
        }
        if let Some(k) = clicked {
            self.sort_by(k);
        }
    }

    fn table(&mut self, ui: &mut egui::Ui) {
        self.column_header(ui);
        ui.spacing_mut().item_spacing.y = 0.0;

        let mut area = egui::ScrollArea::vertical().auto_shrink(false);
        if let Some(i) = self.scroll_to.take() {
            let (offset, height) = self.list_viewport;
            let (top, bottom) = (i as f32 * ROW_H, (i + 1) as f32 * ROW_H);
            if top < offset {
                area = area.vertical_scroll_offset(top);
            } else if bottom > offset + height {
                area = area.vertical_scroll_offset(bottom - height);
            }
        }

        let mut clicked: Option<(ProcKey, bool)> = None; // (row, on toggle)
        #[cfg(test)]
        self.painted.clear();
        #[cfg(test)]
        let mut painted = Vec::new();
        let out = area.show_rows(ui, ROW_H, self.rows.len(), |ui, range| {
            for i in range {
                let row = &self.rows[i];
                let width = ui.available_width();
                let (rect, _) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::hover());
                // Keyed by process, not position: a click lands on the process
                // that was painted under the pointer even if rows shift.
                let resp = ui.interact(rect, Id::unique(("row", row.key)), Sense::click());
                let toggle = self.draw_row(ui, rect, row, resp.hovered());
                #[cfg(test)]
                painted.push((row.key, rect));
                if resp.clicked() {
                    let on_toggle = toggle.is_some_and(|t| {
                        resp.interact_pointer_pos().is_some_and(|p| t.contains(p))
                    });
                    clicked = Some((row.key, on_toggle));
                }
            }
        });
        self.list_viewport = (out.state.clamped_offset().y, out.inner_rect.height());
        #[cfg(test)]
        {
            self.painted = painted;
        }
        self.pointer_over_list = ui.rect_contains_pointer(out.inner_rect);

        if let Some((key, on_toggle)) = clicked {
            self.selected = Some(key);
            ui.memory_mut(|m| m.surrender_focus(Id::unique(FILTER_ID)));
            if on_toggle && self.view.filter.is_empty() && !self.view.expanded.remove(&key) {
                self.view.expanded.insert(key);
            }
        }
    }

    /// Paints one row. Returns the toggle's hit area if the row has children.
    fn draw_row(&self, ui: &egui::Ui, rect: Rect, row: &Row, hovered: bool) -> Option<Rect> {
        let t = rustop_common::cur();
        let painter = ui.painter_at(rect);
        let cols = Columns::new(rect);
        let font = FontId::monospace(13.0);
        let selected = self.selected == Some(row.key);
        let dying = self.dying.contains(&row.key);

        let fill = if selected {
            t.raised
        } else if hovered {
            t.surface
        } else {
            t.bg
        };
        painter.rect_filled(rect, 0.0, fill);
        let dim = t.on(fill, t.dim);
        let text = if dying { dim } else { t.text };
        let y = rect.center().y;
        let right = |r: Rect| pos2(r.right() - PAD, y);
        let left = |r: Rect| pos2(r.left() + PAD, y);

        painter.text(right(cols.pid), Align2::RIGHT_CENTER, row.pid.to_string(), font.clone(), text);

        // Name cell: tree guides, toggle, name, (count).
        let name_painter = painter.with_clip_rect(cols.name.intersect(rect));
        // Guides are `raised`, which is also a selected row's fill: step to `faint` there.
        let guide = if selected { t.faint } else { t.raised };
        let guides = name_painter.text(left(cols.name), Align2::LEFT_CENTER, &row.prefix, font.clone(), guide);
        let toggle_x = if row.prefix.is_empty() { cols.name.left() + PAD } else { guides.right() };
        let toggle_rect = Rect::from_min_size(pos2(toggle_x, rect.top()), Vec2::new(16.0, ROW_H));
        let toggle = row.count.map(|_| {
            let glyph = if row.expanded { "▾" } else { "▸" };
            name_painter.text(toggle_rect.left_center(), Align2::LEFT_CENTER, glyph, font.clone(), dim);
            toggle_rect
        });
        let name_color = if dying {
            dim
        } else if row.matches {
            t.on(fill, t.accent)
        } else {
            t.text
        };
        let name_end = name_painter.text(
            pos2(toggle_rect.right(), y),
            Align2::LEFT_CENTER,
            &row.name,
            font.clone(),
            name_color,
        );
        if let Some(n) = row.count {
            name_painter.text(
                pos2(name_end.right() + 6.0, y),
                Align2::LEFT_CENTER,
                format!("({n})"),
                font.clone(),
                dim,
            );
        }

        // CPU cell: red fill scaled by usage.
        let cpu_bg = cols.cpu.shrink2(Vec2::new(2.0, 1.0));
        let (cpu_fill, cpu_text) = theme::cpu_cell(&t, fill, row.cpu);
        if let Some(cpu_fill) = cpu_fill {
            painter.rect_filled(cpu_bg, 2.0, cpu_fill);
        }
        painter.text(right(cols.cpu), Align2::RIGHT_CENTER, format!("{:.1}", row.cpu), font.clone(), cpu_text);

        painter.text(right(cols.mem), Align2::RIGHT_CENTER, fmt::bytes(row.rss), font.clone(), text);
        let user = self.users.name(row.uid);
        painter.with_clip_rect(cols.user).text(left(cols.user), Align2::LEFT_CENTER, user, font.clone(), text);
        painter.text(left(cols.state), Align2::LEFT_CENTER, row.state.to_string(), font, text);
        toggle
    }
}

/// Column rectangles for one row of the table.
struct Columns {
    pid: Rect,
    name: Rect,
    cpu: Rect,
    mem: Rect,
    user: Rect,
    state: Rect,
}

impl Columns {
    fn new(r: Rect) -> Columns {
        let col = |x: f32, w: f32| Rect::from_min_size(pos2(x, r.top()), Vec2::new(w, r.height()));
        let pid = col(r.left(), COL_PID);
        let state = col(r.right() - COL_STATE, COL_STATE);
        let user = col(state.left() - COL_USER, COL_USER);
        let mem = col(user.left() - COL_MEM, COL_MEM);
        let cpu = col(mem.left() - COL_CPU, COL_CPU);
        let name = Rect::from_min_max(pos2(pid.right(), r.top()), pos2(cpu.left(), r.bottom()));
        Columns { pid, name, cpu, mem, user, state }
    }
}

fn label(ui: &mut egui::Ui, text: String, color: Color32) {
    ui.label(RichText::new(text).monospace().color(color));
}

/// A 60-sample line on a 0–100 scale.
fn sparkline(ui: &mut egui::Ui, h: &History) {
    let t = rustop_common::cur();
    let (resp, painter) = ui.allocate_painter(Vec2::new(120.0, 18.0), Sense::hover());
    let r = resp.rect;
    painter.rect_filled(r, 2.0, t.surface);
    let vals = h.values();
    if vals.len() < 2 {
        return;
    }
    let step = r.width() / 59.0;
    let x0 = r.right() - step * (vals.len() - 1) as f32;
    let points = vals
        .iter()
        .enumerate()
        .map(|(i, v)| pos2(x0 + step * i as f32, r.bottom() - r.height() * v.clamp(0.0, 100.0) / 100.0))
        .collect();
    painter.line(points, Stroke::new(1.5, t.on(t.surface, t.blue)));
}

/// One small vertical bar per core, filled to its usage.
fn core_bars(ui: &mut egui::Ui, cores: &[f32]) {
    let t = rustop_common::cur();
    let (w, gap, h) = (8.0, 3.0, 18.0);
    let width = cores.len() as f32 * (w + gap);
    let (resp, painter) = ui.allocate_painter(Vec2::new(width, h), Sense::hover());
    let r = resp.rect;
    for (i, pct) in cores.iter().enumerate() {
        let x = r.left() + i as f32 * (w + gap);
        let bar = Rect::from_min_size(pos2(x, r.top()), Vec2::new(w, h));
        painter.rect_filled(bar, 1.0, t.surface);
        let fill_h = h * pct.clamp(0.0, 100.0) / 100.0;
        let fill = Rect::from_min_size(pos2(x, r.bottom() - fill_h), Vec2::new(w, fill_h));
        painter.rect_filled(fill, 1.0, t.on(t.surface, t.blue));
    }
}

impl App {
    /// One shown frame: input, rows, then drawing. Kept out of `logic()`,
    /// which eframe also runs while the window is hidden, replaying the last
    /// frame's input.
    fn frame(&mut self, ui: &mut egui::Ui) {
        let t = rustop_common::cur();
        let focused = ui.ctx().input(|i| i.focused);
        self.blurred = crate::sway_focus::blur_since(self.blurred, self.was_focused, focused, Instant::now());
        if let Some(gone) = self.blurred.map(|t| t.elapsed()) {
            let click_to_focus = self.click_to_focus.load(std::sync::atomic::Ordering::Relaxed);
            if crate::sway_focus::closes_on_blur(click_to_focus, self.detached, Some(gone)) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            } else if click_to_focus && !self.detached {
                ui.ctx().request_repaint_after(crate::sway_focus::BLUR_GRACE.saturating_sub(gone));
            }
        }
        self.was_focused = focused;
        // Keys act on current rows; refresh again so key changes draw this frame.
        self.refresh_rows();
        self.handle_keys(ui.ctx());
        self.refresh_rows();
        egui::Panel::top("header")
            .frame(egui::Frame::new().fill(t.bg).inner_margin(8.0))
            .show(ui, |ui| {
                // The buttons first, at the right; the stats get the width left of them.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if window_buttons(ui, self.detached) {
                        self.detached = detach();
                    }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| self.header(ui));
                });
            });
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(t.bg).inner_margin(egui::Margin::symmetric(8, 4)))
            .show(ui, |ui| label(ui, self.status.clone(), t.dim));
        egui::CentralPanel::default().show(ui, |ui| {
            self.toolbar(ui);
            ui.add_space(4.0);
            self.table(ui);
        });
        self.first_frame = false;
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(Instant::now());
        ctx.request_repaint_after(SAMPLE_EVERY);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }

    // egui otherwise grows the font atlas up to the GPU max (16384 under glow).
    fn raw_input_hook(&mut self, _: &egui::Context, i: &mut egui::RawInput) {
        i.max_texture_side = Some(2048);
    }
}

/// Close (rightmost) and, while floating, Detach; returns true if Detach was clicked.
fn window_buttons(ui: &mut egui::Ui, detached: bool) -> bool {
    if icon_button(ui, "Close", close_icon).clicked() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
    !detached && icon_button(ui, "Detach: move into the workspace as a column", detach_icon).clicked()
}

/// A square button that paints its own icon, given its ink and the fill under it.
fn icon_button(ui: &mut egui::Ui, tip: &str, icon: fn(&egui::Painter, egui::Rect, egui::Color32, egui::Color32)) -> egui::Response {
    let t = rustop_common::cur();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::click());
    let v = ui.style().interact(&resp);
    ui.painter().rect_filled(rect, 5.0, v.weak_bg_fill);
    icon(ui.painter(), rect.shrink(4.0), t.text, v.weak_bg_fill);
    resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Maps a point on a 16-unit icon grid into `r`.
fn grid(r: egui::Rect, x: f32, y: f32) -> egui::Pos2 {
    r.min + egui::vec2(x, y) * (r.width() / 16.0)
}

/// The bar across the top, a window under it, a blue arrow, a docked column;
/// corners rounded 1 px (same as the weather widget's).
fn detach_icon(p: &egui::Painter, r: egui::Rect, ink: egui::Color32, fill: egui::Color32) {
    let t = rustop_common::cur();
    let s = r.width() / 16.0;
    let line = egui::Stroke::new(1.1 * s, ink);
    let arrow = egui::Stroke::new(1.1 * s, t.on(fill, t.blue));
    let g = |x, y| grid(r, x, y);
    let rect = |x, y, w, h| egui::Rect::from_min_size(g(x, y), egui::vec2(w, h) * s);
    p.rect_stroke(rect(11.5, 3.5, 3.0, 11.0), 1.0, line, egui::StrokeKind::Middle);
    // Out by half the stroke, so the bar reaches the rectangles' outer edges (lines have no caps).
    p.line_segment([g(0.95, 1.5), g(15.05, 1.5)], line);
    p.rect_stroke(rect(1.5, 3.5, 5.0, 5.5), 1.0, line, egui::StrokeKind::Middle);
    p.line_segment([g(7.25, 6.25), g(10.25, 6.25)], arrow);
    p.add(egui::Shape::line(vec![g(8.75, 4.75), g(10.25, 6.25), g(8.75, 7.75)], arrow));
}

fn close_icon(p: &egui::Painter, r: egui::Rect, ink: egui::Color32, _: egui::Color32) {
    let line = egui::Stroke::new(1.5 * r.width() / 16.0, ink);
    let g = |x, y| grid(r, x, y);
    p.line_segment([g(3.5, 3.5), g(12.5, 12.5)], line);
    p.line_segment([g(12.5, 3.5), g(3.5, 12.5)], line);
}

/// Runs `activity-monitor-detach`, which turns this popup into a tiled column (sway).
fn detach() -> bool {
    let bin = std::env::var_os("ACTIVITY_MONITOR_DETACH").unwrap_or_else(|| {
        let mut p = std::env::var_os("HOME").unwrap_or_default();
        p.push("/.local/bin/activity-monitor-detach");
        p
    });
    match std::process::Command::new(&bin).stdin(std::process::Stdio::null()).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            true
        }
        Err(e) => {
            eprintln!("activity-monitor: {}: {e}", std::path::Path::new(&bin).display());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, Pos2, RawInput, vec2};

    /// The app on the fixture session, never resampled (no logic() calls).
    fn app() -> App {
        let mut a = App::build();
        a.latest = crate::tree::fixtures::session();
        a.rebuild_tree();
        a
    }

    fn frame(ctx: &egui::Context, a: &mut App, events: Vec<Event>) {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 650.0))),
            focused: true,
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| a.frame(ui));
        out.textures_delta.clear(); // no renderer: drop texture uploads
    }

    fn key(k: Key) -> Vec<Event> {
        vec![Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]
    }

    fn type_str(ctx: &egui::Context, a: &mut App, s: &str) {
        for c in s.chars() {
            frame(ctx, a, vec![Event::Text(c.to_string())]);
        }
    }

    /// Opens the app, filters on `yam` and presses Enter.
    fn select_yambar(ctx: &egui::Context) -> App {
        let mut a = app();
        frame(ctx, &mut a, vec![]);
        type_str(ctx, &mut a, "yam");
        frame(ctx, &mut a, key(Key::Enter));
        assert_eq!(a.selected, Some((5971, 5971)));
        a
    }

    fn click(ctx: &egui::Context, a: &mut App, pos: Pos2) {
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(ctx, a, vec![Event::PointerMoved(pos)]);
        frame(ctx, a, vec![button(true)]);
        frame(ctx, a, vec![button(false)]);
    }

    #[test]
    fn click_selects_the_process_painted_under_the_pointer() {
        let ctx = egui::Context::default();
        let mut a = app();
        frame(&ctx, &mut a, vec![]);
        let (key, b_rect) = a.painted[2];
        assert_eq!(key, (1664, 1664)); // third row: herdr-core
        let pos = b_rect.center();
        let button = |pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(&ctx, &mut a, vec![Event::PointerMoved(pos)]); // user aims at herdr-core
        // firefox (row 0) exits on the tick right before the press, so the
        // press frame is the first to paint the shifted rows.
        a.latest.retain(|p| p.pid != 7012 && p.ppid != 7012 && p.ppid != 7127);
        a.rebuild_tree();
        frame(&ctx, &mut a, vec![button(true)]);
        frame(&ctx, &mut a, vec![button(false)]);
        assert_eq!(a.selected, Some((1664, 1664)));
    }

    #[test]
    fn arrow_from_filter_moves_focus_to_the_list() {
        let ctx = egui::Context::default();
        let mut a = app();
        frame(&ctx, &mut a, vec![]);
        type_str(&ctx, &mut a, "yam");
        frame(&ctx, &mut a, key(Key::ArrowDown));
        frame(&ctx, &mut a, vec![]);
        assert_eq!(a.selected, Some((1664, 1664))); // first row under the filter: herdr-core
        assert!(!ctx.memory(|m| m.has_focus(Id::unique(FILTER_ID))));
    }

    #[test]
    fn arrows_with_no_rows_keep_filter_focus() {
        let ctx = egui::Context::default();
        let mut a = app();
        frame(&ctx, &mut a, vec![]);
        type_str(&ctx, &mut a, "zzz");
        frame(&ctx, &mut a, key(Key::ArrowDown));
        frame(&ctx, &mut a, vec![]);
        assert_eq!(a.selected, None);
        assert!(ctx.memory(|m| m.has_focus(Id::unique(FILTER_ID))));
    }

    #[test]
    fn expand_keys_and_toggles_are_ignored_under_a_filter() {
        let ctx = egui::Context::default();
        let mut a = select_yambar(&ctx);
        frame(&ctx, &mut a, key(Key::ArrowUp));
        frame(&ctx, &mut a, key(Key::ArrowUp)); // herdr-core (1664)
        assert_eq!(a.selected, Some((1664, 1664)));
        frame(&ctx, &mut a, key(Key::ArrowRight));
        assert!(a.view.expanded.is_empty(), "Right expanded under a filter");
        a.view.expanded.insert((1664, 1664)); // as if expanded before filtering
        frame(&ctx, &mut a, key(Key::ArrowLeft));
        assert!(a.view.expanded.contains(&(1664, 1664)), "Left collapsed under a filter");
        let row = a.painted.iter().find(|(k, _)| *k == (1664, 1664)).unwrap().1;
        click(&ctx, &mut a, row.left_center() + vec2(COL_PID + PAD + 8.0, 0.0)); // on its ▾
        assert!(a.view.expanded.contains(&(1664, 1664)), "toggle click collapsed under a filter");
        assert_eq!(a.selected, Some((1664, 1664)));
    }

    #[test]
    fn kill_reads_proc_afresh() {
        // The tree is stale: it holds the shell but not the sleep it started.
        let t = crate::kill::testutil::SpawnedTree::spawn("sleep 999 & wait");
        let (stat, ..) = crate::procs::read_process(t.pid()).unwrap();
        let procs = || {
            std::fs::read_dir("/proc")
                .unwrap()
                .flatten()
                .filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok())
                .filter_map(|s| crate::procs::parse_pid_stat(&s))
                .collect::<Vec<_>>()
        };
        // Once its parent dies the sleep is re-parented, so track it by key.
        assert!(wait_until(|| procs().iter().any(|p| p.ppid == stat.pid)), "sleep child never started");
        let sleep = procs().into_iter().find(|p| p.ppid == stat.pid).unwrap();
        let mut a = App::build();
        a.latest = vec![Process {
            key: (stat.pid, stat.starttime),
            pid: stat.pid,
            ppid: stat.ppid,
            name: stat.comm.clone(),
            state: 'S',
            uid: 0,
            rss: 0,
            cpu_pct: 0.0,
        }];
        a.rebuild_tree();
        a.selected = Some((stat.pid, stat.starttime));
        a.kill_selected(true);
        let alive = || procs().iter().any(|p| (p.pid, p.starttime) == (sleep.pid, sleep.starttime) && p.state != 'Z');
        assert!(wait_until(|| !alive()), "sleep child {} survived", sleep.pid);
    }

    /// Polls `cond` for up to 2 s, so tests don't depend on a fixed sleep.
    fn wait_until(cond: impl Fn() -> bool) -> bool {
        (0..200).any(|_| cond() || {
            std::thread::sleep(Duration::from_millis(10));
            false
        })
    }

    /// A process that can't exist: pid above any kernel's pid_max.
    fn ghost() -> Process {
        Process { key: (i32::MAX, 1), pid: i32::MAX, ppid: 1, name: "ghost".into(), state: 'S', uid: 0, rss: 0, cpu_pct: 0.0 }
    }

    #[test]
    fn kill_on_a_just_exited_row_reports_it() {
        let mut a = App::build();
        a.latest = vec![ghost()];
        a.rebuild_tree();
        a.selected = Some(ghost().key);
        a.kill_selected(false);
        assert_eq!(a.status, "ghost had already exited");
    }

    #[test]
    fn kill_sends_sigterm_to_the_selected_process_only() {
        let t = crate::kill::testutil::SpawnedTree::spawn("sleep 999 & wait");
        let procs = || -> Vec<crate::procs::ProcStat> {
            std::fs::read_dir("/proc")
                .unwrap()
                .flatten()
                .filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok())
                .filter_map(|s| crate::procs::parse_pid_stat(&s))
                .filter(|p| p.state != 'Z')
                .collect()
        };
        let mut sleep = None;
        for _ in 0..50 {
            sleep = procs().into_iter().find(|p| p.ppid == t.pid());
            if sleep.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let sleep = sleep.expect("sleep child");
        let mut a = App::build();
        a.latest = crate::procs::ProcSampler::new().sample(0, 1);
        a.rebuild_tree();
        let (sh, ..) = crate::procs::read_process(t.pid()).unwrap();
        a.selected = Some((sh.pid, sh.starttime));
        a.kill_selected(false);
        assert_eq!(a.status, format!("Sent SIGTERM to {}", sh.comm));
        assert_eq!(a.dying, HashSet::from([(sh.pid, sh.starttime)]));
        std::thread::sleep(Duration::from_millis(200));
        let alive: Vec<(i32, u64)> = procs().iter().map(|p| (p.pid, p.starttime)).collect();
        assert!(!alive.contains(&(sh.pid, sh.starttime)), "shell ignored SIGTERM");
        assert!(alive.contains(&(sleep.pid, sleep.starttime)), "the child got a signal too");
    }

    #[test]
    fn typing_after_enter_is_not_doubled() {
        let ctx = egui::Context::default();
        let mut a = select_yambar(&ctx);
        type_str(&ctx, &mut a, "z");
        frame(&ctx, &mut a, vec![]);
        assert_eq!(a.view.filter, "yamz");
    }

    #[test]
    fn escape_clearing_filter_drops_hidden_selection() {
        // yambar is only visible through the filter's auto-expansion.
        let ctx = egui::Context::default();
        let mut a = select_yambar(&ctx);
        frame(&ctx, &mut a, key(Key::Escape));
        frame(&ctx, &mut a, vec![]);
        assert_eq!(a.view.filter, "");
        assert_eq!(a.selected, None);
    }
}
