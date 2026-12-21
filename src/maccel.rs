//! The maccel driver's parameters: what they are, how they are read, the `maccel` calls that
//! write them. No egui here.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Linear,
    Natural,
    Synchronous,
    NoAccel,
}

impl Mode {
    /// In the driver's order: its MODE parameter is the index.
    pub const ALL: [Mode; 4] = [Mode::Linear, Mode::Natural, Mode::Synchronous, Mode::NoAccel];

    /// The name `maccel set mode` takes.
    pub fn cli(self) -> &'static str {
        match self {
            Mode::Linear => "linear",
            Mode::Natural => "natural",
            Mode::Synchronous => "synchronous",
            Mode::NoAccel => "no-accel",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::Linear => "Linear",
            Mode::Natural => "Natural",
            Mode::Synchronous => "Synchronous",
            Mode::NoAccel => "Off",
        }
    }

    /// The parameters that shape this mode's curve.
    pub fn params(self) -> &'static [Param] {
        match self {
            Mode::Linear => &[Param::Accel, Param::Offset, Param::OutputCap],
            Mode::Natural => &[Param::DecayRate, Param::Offset, Param::Limit],
            Mode::Synchronous => &[Param::Gamma, Param::Smooth, Param::Motivity, Param::SyncSpeed],
            Mode::NoAccel => &[],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Param {
    SensMult,
    YxRatio,
    InputDpi,
    AngleRotation,
    Accel,
    /// One driver parameter, used by both Linear and Natural.
    Offset,
    OutputCap,
    DecayRate,
    Limit,
    Gamma,
    Smooth,
    Motivity,
    SyncSpeed,
}

/// The parameters every mode uses.
pub const COMMON: [Param; 4] = [Param::SensMult, Param::YxRatio, Param::InputDpi, Param::AngleRotation];

pub struct Spec {
    /// File name under the module's `parameters` directory.
    pub sysfs: &'static str,
    /// The name `maccel set param` takes.
    pub cli: &'static str,
    pub label: &'static str,
    /// The slider's range. The low ends are the driver's own limits, except Sensitivity and
    /// Y/X ratio: the driver takes 0 there, which would leave a pointer that cannot move.
    pub min: f64,
    pub max: f64,
    pub step: f64,
    /// Logarithmic slider: the useful values span decades.
    pub log: bool,
}

impl Spec {
    /// Decimals that show a step exactly.
    pub fn decimals(&self) -> usize {
        (-self.step.log10()).ceil().max(0.0) as usize
    }
}

impl Param {
    pub const ALL: [Param; 13] = [
        Param::SensMult,
        Param::YxRatio,
        Param::InputDpi,
        Param::AngleRotation,
        Param::Accel,
        Param::Offset,
        Param::OutputCap,
        Param::DecayRate,
        Param::Limit,
        Param::Gamma,
        Param::Smooth,
        Param::Motivity,
        Param::SyncSpeed,
    ];

    pub fn spec(self) -> Spec {
        let s = |sysfs, cli, label, min, max, step, log| Spec { sysfs, cli, label, min, max, step, log };
        match self {
            Param::SensMult => s("SENS_MULT", "sens-mult", "Sensitivity", 0.05, 5.0, 0.01, false),
            Param::YxRatio => s("YX_RATIO", "yx-ratio", "Y/X ratio", 0.1, 3.0, 0.01, false),
            Param::InputDpi => s("INPUT_DPI", "input-dpi", "Mouse DPI", 100.0, 32000.0, 50.0, true),
            Param::AngleRotation => s("ANGLE_ROTATION", "angle-rotation", "Rotation °", -180.0, 180.0, 0.5, false),
            Param::Accel => s("ACCEL", "accel", "Accel", 0.0, 2.0, 0.001, true),
            Param::Offset => s("OFFSET", "offset-linear", "Offset", 0.0, 50.0, 0.1, false),
            Param::OutputCap => s("OUTPUT_CAP", "output-cap", "Output cap", 0.0, 10.0, 0.05, false),
            Param::DecayRate => s("DECAY_RATE", "decay-rate", "Decay rate", 0.001, 2.0, 0.001, true),
            Param::Limit => s("LIMIT", "limit", "Limit", 1.0, 10.0, 0.05, false),
            Param::Gamma => s("GAMMA", "gamma", "Gamma", 0.05, 5.0, 0.01, false),
            Param::Smooth => s("SMOOTH", "smooth", "Smooth", 0.0, 1.0, 0.01, false),
            Param::Motivity => s("MOTIVITY", "motivity", "Motivity", 1.01, 8.0, 0.01, false),
            Param::SyncSpeed => s("SYNC_SPEED", "sync-speed", "Sync speed", 0.1, 50.0, 0.1, false),
        }
    }
}

/// Everything the driver is set to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    pub mode: Mode,
    /// Indexed by `Param as usize`.
    pub vals: [f64; 13],
}

/// One change to the driver.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Set {
    Mode(Mode),
    Param(Param, f64),
}

impl State {
    pub fn get(&self, p: Param) -> f64 {
        self.vals[p as usize]
    }

    pub fn apply(&mut self, set: Set) {
        match set {
            Set::Mode(m) => self.mode = m,
            Set::Param(p, v) => self.vals[p as usize] = v,
        }
    }

    /// The changes that turn `self` into `to`.
    pub fn changes(&self, to: &State) -> Vec<Set> {
        let mode = (self.mode != to.mode).then_some(Set::Mode(to.mode));
        let params = Param::ALL.into_iter().filter(|&p| self.get(p) != to.get(p)).map(|p| Set::Param(p, to.get(p)));
        mode.into_iter().chain(params).collect()
    }
}

/// The arguments of the `maccel` call that makes a change. Writes go through the CLI because it
/// checks the value and saves it for the next boot.
pub fn argv(set: Set) -> Vec<String> {
    let args: &[&str] = match &set {
        Set::Mode(m) => &["set", "mode", m.cli()],
        // "--": a negative rotation must not be read as an option.
        Set::Param(p, v) => &["set", "param", p.spec().cli, "--", &v.to_string()],
    };
    args.iter().map(|s| s.to_string()).collect()
}

/// `$MACCEL_PARAMS` (tests and off-screen runs), else the loaded module's directory.
pub fn params_dir() -> PathBuf {
    std::env::var_os("MACCEL_PARAMS").map_or_else(|| "/sys/module/maccel/parameters".into(), PathBuf::from)
}

// shortcut: decodes the 64-bit driver's fixed point (32 fraction bits) itself, so a 32-bit
// kernel's 16.16 values would read wrong; go through `maccel get param` if that ever matters.
const FIXED_ONE: f64 = 4294967296.0;

/// What the driver holds now.
pub fn read(dir: &Path) -> Result<State, String> {
    let raw = |name: &str| -> Result<i64, String> {
        let text = std::fs::read_to_string(dir.join(name)).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "The maccel driver is not loaded".to_string(),
            _ => format!("{name}: {e}"),
        })?;
        text.trim().parse().map_err(|_| format!("{name}: not a number"))
    };
    let mode = usize::try_from(raw("MODE")?).ok().and_then(|i| Mode::ALL.get(i).copied()).ok_or("MODE: unknown mode")?;
    let mut vals = [0.0; 13];
    for p in Param::ALL {
        vals[p as usize] = raw(p.spec().sysfs)? as f64 / FIXED_ONE;
    }
    Ok(State { mode, vals })
}

/// Grid step and top of a graph axis that starts at 0 and must reach `max`: at most four steps.
pub fn ticks(max: f64) -> (f64, f64) {
    let max = if max.is_finite() && max > 0.0 { max } else { 1.0 };
    let magnitude = 10f64.powi((max / 4.0).log10().floor() as i32);
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].map(|m| m * magnitude).into_iter().find(|s| max / s <= 4.0).unwrap_or(10.0 * magnitude);
    (step, (max / step).ceil() * step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_parameter_files() {
        let dir = std::env::temp_dir().join(format!("maccel-panel-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(read(&dir), Err("The maccel driver is not loaded".into()));
        std::fs::create_dir_all(&dir).unwrap();
        for p in Param::ALL {
            std::fs::write(dir.join(p.spec().sysfs), "0\n").unwrap();
        }
        // Values copied from the live module: 1.3, 2000, 0.1, and mode 2.
        std::fs::write(dir.join("SENS_MULT"), "5583457485\n").unwrap();
        std::fs::write(dir.join("INPUT_DPI"), "8589934592000\n").unwrap();
        std::fs::write(dir.join("DECAY_RATE"), "429496730\n").unwrap();
        std::fs::write(dir.join("MODE"), "2\n").unwrap();
        let s = read(&dir).unwrap();
        assert_eq!(s.mode, Mode::Synchronous);
        assert!((s.get(Param::SensMult) - 1.3).abs() < 1e-9);
        assert_eq!(s.get(Param::InputDpi), 2000.0);
        assert!((s.get(Param::DecayRate) - 0.1).abs() < 1e-9);
        assert_eq!(s.get(Param::Offset), 0.0);

        std::fs::write(dir.join("MODE"), "9\n").unwrap();
        assert_eq!(read(&dir), Err("MODE: unknown mode".into()));
        std::fs::write(dir.join("MODE"), "junk").unwrap();
        assert_eq!(read(&dir), Err("MODE: not a number".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builds_the_cli_calls() {
        assert_eq!(argv(Set::Mode(Mode::NoAccel)), ["set", "mode", "no-accel"]);
        assert_eq!(argv(Set::Param(Param::SensMult, 1.3)), ["set", "param", "sens-mult", "--", "1.3"]);
        assert_eq!(argv(Set::Param(Param::AngleRotation, -5.5)), ["set", "param", "angle-rotation", "--", "-5.5"]);
        assert_eq!(argv(Set::Param(Param::InputDpi, 32000.0)), ["set", "param", "input-dpi", "--", "32000"]);
    }

    #[test]
    fn changes_lead_back() {
        let from = State { mode: Mode::Synchronous, vals: [1.0; 13] };
        let mut to = from;
        assert!(from.changes(&to).is_empty());
        to.apply(Set::Mode(Mode::Linear));
        to.apply(Set::Param(Param::Accel, 0.2));
        let sets = from.changes(&to);
        assert_eq!(sets, [Set::Mode(Mode::Linear), Set::Param(Param::Accel, 0.2)]);
        let mut s = from;
        sets.into_iter().for_each(|c| s.apply(c));
        assert_eq!(s, to);
    }

    #[test]
    fn specs_are_usable() {
        for p in Param::ALL {
            let s = p.spec();
            assert!(s.min < s.max && s.step > 0.0, "{}", s.label);
            assert_eq!(Param::ALL[p as usize], p);
        }
        assert_eq!(Param::SensMult.spec().decimals(), 2);
        assert_eq!(Param::InputDpi.spec().decimals(), 0);
        assert_eq!(Param::AngleRotation.spec().decimals(), 1);
        assert_eq!(Param::Accel.spec().decimals(), 3);
    }

    #[test]
    fn axis_ticks() {
        assert_eq!(ticks(2.86), (1.0, 3.0));
        assert_eq!(ticks(1.1), (0.5, 1.5));
        assert_eq!(ticks(1.0), (0.25, 1.0));
        assert_eq!(ticks(37.0), (10.0, 40.0));
        assert_eq!(ticks(f64::NAN), (0.25, 1.0));
        assert_eq!(ticks(0.0), (0.25, 1.0));
    }

    /// Run by hand: the decoding of the live module's values against `maccel get param`.
    /// Reads only.
    #[test]
    #[ignore]
    fn reads_what_the_cli_reads() {
        let s = read(Path::new("/sys/module/maccel/parameters")).unwrap();
        for p in Param::ALL {
            let out = std::process::Command::new("maccel").args(["get", "param", p.spec().cli]).output().unwrap();
            let cli: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
            assert!((s.get(p) - cli).abs() < 1e-6, "{}: {} vs {cli}", p.spec().label, s.get(p));
        }
    }
}
