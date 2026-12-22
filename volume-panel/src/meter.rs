use crate::pa::{METER_APP_ID, Snapshot};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// Live mic level from a `parec` child; the child is killed and reaped on drop.
pub struct Meter { child: Child, source: String, level: Arc<AtomicU32> }

impl Meter {
    pub fn start(source: &str, ctx: eframe::egui::Context) -> Option<Meter> {
        let mut cmd = Command::new("parec");
        cmd.arg(format!("--device={source}"))
            .args(["--raw", "--format=float32le", "--channels=1", "--rate=8000", "--latency-msec=40", "--client-name=volume-panel"])
            .arg(format!("--property=application.id={METER_APP_ID}"))
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        // SAFETY: prctl is async-signal-safe; the child dies with the panel.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let mut child = cmd.spawn().ok()?;
        let Some(out) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        };
        let level = Arc::new(AtomicU32::new(0));
        let l = level.clone();
        std::thread::spawn(move || {
            read_levels(out, |f| {
                l.store(f.to_bits(), Ordering::Relaxed);
                ctx.request_repaint();
            });
            // parec is gone: drop the bar to empty instead of freezing at the last level.
            l.store(0f32.to_bits(), Ordering::Relaxed);
            ctx.request_repaint();
        });
        Some(Meter { child, source: source.to_string(), level })
    }
    pub fn source(&self) -> &str { &self.source }
    pub fn level(&self) -> f32 { f32::from_bits(self.level.load(Ordering::Relaxed)) }
}

impl Drop for Meter {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Reads whole 1280-byte chunks (40 ms of f32le mono at 8 kHz; read_exact keeps samples aligned
/// across short pipe reads) and reports each chunk's level until EOF or error.
fn read_levels(mut r: impl Read, mut on_level: impl FnMut(f32)) {
    let mut buf = [0u8; 1280];
    while r.read_exact(&mut buf).is_ok() {
        on_level(level_fraction(peak(&buf)));
    }
}

/// Max |sample| of f32le samples; trailing partial samples are ignored.
pub fn peak(bytes: &[u8]) -> f32 {
    bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c).abs()).fold(0.0, f32::max)
}

/// -60 dBFS maps to 0.0, 0 dBFS to 1.0, linear in dB.
pub fn level_fraction(peak: f32) -> f32 {
    if peak <= 0.0 { return 0.0; }
    ((20.0 * peak.log10() + 60.0) / 60.0).clamp(0.0, 1.0)
}

pub fn meter_source(s: &Snapshot) -> Option<&str> {
    s.sources.iter().find(|d| d.name == s.default_source).map(|d| d.name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pa::{Device, Snapshot};

    #[test]
    fn peak_is_max_abs() {
        let b: Vec<u8> = [0.5f32, -0.75, 0.1].iter().flat_map(|f| f.to_le_bytes()).collect();
        assert_eq!(peak(&b), 0.75);
        assert_eq!(peak(&[]), 0.0);
    }
    #[test]
    fn read_levels_survives_odd_sized_reads() {
        struct Odd(Vec<u8>);
        impl Read for Odd {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                let n = 3.min(b.len()).min(self.0.len());
                b[..n].copy_from_slice(&self.0[..n]);
                self.0.drain(..n);
                Ok(n)
            }
        }
        let mut data: Vec<u8> = std::iter::repeat_n(0.5f32, 320).flat_map(|f| f.to_le_bytes()).collect();
        data.extend(std::iter::repeat_n(0.25f32, 320).flat_map(|f| f.to_le_bytes()));
        let mut got = vec![];
        read_levels(Odd(data), |l| got.push(l));
        assert_eq!(got, vec![level_fraction(0.5), level_fraction(0.25)]);
    }
    #[test]
    fn level_mapping() {
        assert_eq!(level_fraction(1.0), 1.0);
        assert_eq!(level_fraction(0.0), 0.0);
        assert!(level_fraction(0.001).abs() < 1e-3);
        assert!((level_fraction(0.0316) - 0.5).abs() < 0.01);
    }
    #[test]
    fn meter_source_skips_monitor() {
        let dev = |n: &str| Device { name: n.into(), ..Default::default() };
        let mut s = Snapshot { default_source: "out.monitor".into(), sources: vec![dev("mic")], ..Default::default() };
        assert_eq!(meter_source(&s), None);
        s.default_source = "mic".into();
        assert_eq!(meter_source(&s), Some("mic"));
    }
    #[test]
    #[ignore = "live: opens the default real mic via parec"]
    fn live_meter_stream_appears_and_goes_away() {
        let list = || String::from_utf8(Command::new("pactl").args(["list", "short", "source-outputs"]).output().unwrap().stdout).unwrap();
        let src = String::from_utf8(Command::new("pactl").arg("get-default-source").output().unwrap().stdout).unwrap();
        let src = src.trim();
        assert!(!src.ends_with(".monitor"), "default source is a monitor: {src}");
        let before = list().lines().count();
        let m = Meter::start(src, eframe::egui::Context::default()).expect("parec spawn");
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(list().lines().count(), before + 1, "stream missing while running");
        println!("level {}", m.level());
        drop(m);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(list().lines().count(), before, "stream still present after drop");
    }
}
