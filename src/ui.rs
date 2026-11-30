//! The eframe application: header with system activity, process tree below.

use crate::sysinfo::{History, SystemSampler, SystemSnapshot};
use crate::{fmt, theme};
use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2, pos2};
use std::time::{Duration, Instant};

const SAMPLE_EVERY: Duration = Duration::from_secs(1);

pub struct App {
    sys: SystemSampler,
    snap: SystemSnapshot,
    last_sample: Instant,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        theme::apply(&cc.egui_ctx);
        let mut sys = SystemSampler::new();
        let now = Instant::now();
        let snap = sys.sample(now);
        App { sys, snap, last_sample: now }
    }

    /// Resamples once at least a second has passed since the last sample.
    fn tick(&mut self, now: Instant) {
        if now.duration_since(self.last_sample) >= SAMPLE_EVERY {
            self.snap = self.sys.sample(now);
            self.last_sample = now;
        }
    }

    fn header(&self, ui: &mut egui::Ui) {
        let s = &self.snap;
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);

        ui.horizontal(|ui| {
            label(ui, format!("CPU {:>3.0}%", s.cpu_pct), theme::TEXT);
            sparkline(ui, &self.sys.cpu_history);
            ui.add_space(12.0);
            label(ui, format!("Load {:.2} {:.2} {:.2}", s.load[0], s.load[1], s.load[2]), theme::TEXT);
            ui.add_space(12.0);
            label(ui, format!("Up {}", fmt::uptime(s.uptime_secs)), theme::OVERLAY0);
        });

        ui.horizontal(|ui| {
            core_bars(ui, &s.core_pct);
            ui.add_space(12.0);
            label(ui, format!("iowait {:.0}%", s.iowait_pct), theme::OVERLAY0);
        });

        ui.horizontal(|ui| {
            label(ui, format!("Mem {}/{}", fmt::bytes(s.mem_used), fmt::bytes(s.mem_total)), theme::TEXT);
            sparkline(ui, &self.sys.mem_history);
            ui.add_space(12.0);
            let swap_color = if s.swap_used > 0 { theme::YELLOW } else { theme::OVERLAY0 };
            label(ui, format!("Swap {}/{}", fmt::bytes(s.swap_used), fmt::bytes(s.swap_total)), swap_color);
        });

        ui.horizontal(|ui| {
            let psi = [("cpu", s.psi_cpu), ("mem", s.psi_mem), ("io", s.psi_io)];
            if psi.iter().any(|(_, v)| v.is_some()) {
                label(ui, "Pressure".into(), theme::OVERLAY0);
                for (name, v) in psi {
                    if let Some(v) = v {
                        label(ui, format!("{name} {v:.0}%"), theme::psi_color(v));
                    }
                }
                ui.add_space(12.0);
            }
            if let (Some(r), Some(w)) = (s.disk_read_bps, s.disk_write_bps) {
                label(ui, format!("Disk r {}  w {}", fmt::rate(r), fmt::rate(w)), theme::TEXT);
            }
        });
    }
}

fn label(ui: &mut egui::Ui, text: String, color: Color32) {
    ui.label(RichText::new(text).monospace().color(color));
}

/// A 60-sample line on a 0–100 scale.
fn sparkline(ui: &mut egui::Ui, h: &History) {
    let (resp, painter) = ui.allocate_painter(Vec2::new(120.0, 18.0), Sense::hover());
    let r = resp.rect;
    painter.rect_filled(r, 2.0, theme::SURFACE0);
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
    painter.line(points, Stroke::new(1.5, theme::BLUE));
}

/// One small vertical bar per core, filled to its usage.
fn core_bars(ui: &mut egui::Ui, cores: &[f32]) {
    let (w, gap, h) = (8.0, 3.0, 18.0);
    let width = cores.len() as f32 * (w + gap);
    let (resp, painter) = ui.allocate_painter(Vec2::new(width, h), Sense::hover());
    let r = resp.rect;
    for (i, pct) in cores.iter().enumerate() {
        let x = r.left() + i as f32 * (w + gap);
        let bar = egui::Rect::from_min_size(pos2(x, r.top()), Vec2::new(w, h));
        painter.rect_filled(bar, 1.0, theme::SURFACE0);
        let fill_h = h * pct.clamp(0.0, 100.0) / 100.0;
        let fill = egui::Rect::from_min_size(pos2(x, r.bottom() - fill_h), Vec2::new(w, fill_h));
        painter.rect_filled(fill, 1.0, theme::BLUE);
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(Instant::now());
        ctx.request_repaint_after(SAMPLE_EVERY);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("header")
            .frame(egui::Frame::new().fill(theme::MANTLE).inner_margin(8.0))
            .show(ui, |ui| self.header(ui));
        egui::CentralPanel::default().show(ui, |_ui| {});
    }
}
