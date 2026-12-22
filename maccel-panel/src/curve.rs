//! The sensitivity curve, computed the way the driver computes it: a port of `sensitivity()` and
//! of the fixed-point routines under it (`accel.h`, `accel/*.h`, `fixedptc.h` of maccel 0.5.9).
//!
//! Plain floating-point formulas would draw the curve the author meant. The driver's 32.32
//! arithmetic departs from it for many settings (Synchronous with Smooth away from 0.5 loses
//! precision near the sync speed, and overflows to a sensitivity of 1 further out), and the graph
//! is there to show what the mouse will do. `matches_the_driver` holds the port to the C code,
//! bit for bit.
// The polynomial constants are written as the driver writes them.
#![allow(clippy::excessive_precision)]

use crate::maccel::{Mode, Param, State};
use std::ops::{Add, Div, Mul, Neg, Sub};

/// The driver's `fpt`: 32 fraction bits. Arithmetic wraps, as the compiled C does.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
struct F(i64);

const ONE: F = F(1 << 32);
const TWO: F = F(2 << 32);

/// `fpt_rconst`.
fn fx(r: f64) -> F {
    F((r * ONE.0 as f64 + if r >= 0.0 { 0.5 } else { -0.5 }) as i64)
}

impl Add for F {
    type Output = F;
    fn add(self, o: F) -> F {
        F(self.0.wrapping_add(o.0))
    }
}
impl Sub for F {
    type Output = F;
    fn sub(self, o: F) -> F {
        F(self.0.wrapping_sub(o.0))
    }
}
impl Neg for F {
    type Output = F;
    fn neg(self) -> F {
        F(self.0.wrapping_neg())
    }
}
impl Mul for F {
    type Output = F;
    fn mul(self, o: F) -> F {
        F(((self.0 as i128 * o.0 as i128) >> 32) as i64)
    }
}
impl Div for F {
    type Output = F;
    /// `fpt_div`. Where the quotient does not fit, the driver's `idivq` faults; this wraps.
    fn div(self, o: F) -> F {
        if o.0 == 0 { F(0) } else { F((((self.0 as i128) << 32) / o.0 as i128) as i64) }
    }
}

impl F {
    fn abs(self) -> F {
        if self.0 < 0 { -self } else { self }
    }

    /// `fpt_exp`.
    fn exp(self) -> F {
        if self.0 == 0 {
            return ONE;
        }
        let ln2 = fx(std::f64::consts::LN_2);
        let p = [1.66666666666666019037e-01, -2.77777777770155933842e-03, 6.61375632143793436117e-05, -1.65339022054652515390e-06, 4.13813679705723846039e-08].map(fx);
        let mut k = F((self.abs() * fx(std::f64::consts::LOG2_E) + F(ONE.0 >> 1)).0 & !(ONE.0 - 1));
        if self.0 < 0 {
            k = -k;
        }
        let fp = self - k * ln2;
        let z = fp * fp;
        let r = TWO + z * (p[0] + z * (p[1] + z * (p[2] + z * (p[3] + z * p[4]))));
        let xp = ONE + (fp * TWO) / (r - fp);
        // x86 takes a shift count modulo 64, and so do wrapping_shl and wrapping_shr.
        let scale = if k.0 < 0 { ONE.0.wrapping_shr(((-k).0 >> 32) as u32) } else { ONE.0.wrapping_shl((k.0 >> 32) as u32) };
        F(scale) * xp
    }

    /// `fpt_ln`.
    fn ln(self) -> F {
        if self.0 < 0 {
            return F(0);
        }
        if self.0 == 0 {
            return F(0xffff_ffff);
        }
        let lg = [6.666666666666735130e-01, 3.999999999940941908e-01, 2.857142874366239149e-01, 2.222219843214978396e-01, 1.818357216161805012e-01, 1.531383769920937332e-01, 1.479819860511658591e-01].map(fx);
        let (mut xi, mut log2) = (self.0, 0i64);
        while xi > TWO.0 {
            xi >>= 1;
            log2 += 1;
        }
        let f = F(xi) - ONE;
        let s = f / (TWO + f);
        let z = s * s;
        let w = z * z;
        let r = w * (lg[1] + w * (lg[3] + w * lg[5])) + z * (lg[0] + w * (lg[2] + w * (lg[4] + w * lg[6])));
        fx(std::f64::consts::LN_2) * F(log2 << 32) + f - s * (f - r)
    }

    /// `fpt_pow`.
    fn pow(self, exp: F) -> F {
        if exp.0 == 0 {
            return ONE;
        }
        if self.0 < 0 {
            return F(0);
        }
        (self.ln() * exp).exp()
    }

    /// `fpt_tanh`.
    fn tanh(self) -> F {
        let e = (TWO * self).exp();
        (e - ONE) / (e + ONE)
    }
}

fn linear(x: F, accel: F, offset: F, cap: F) -> F {
    if x <= offset {
        return ONE;
    }
    let dx = x - offset;
    let mut sens = accel * (dx * dx / x);
    let mut sign = ONE;
    if cap.0 > 0 {
        // A cap below 1 turns the curve downwards.
        let mut room = cap - ONE;
        if room.0 < 0 {
            room = -room;
            sign = -sign;
        }
        sens = if sens < room { sens } else { room };
    }
    ONE + sign * sens
}

fn natural(x: F, decay_rate: F, offset: F, limit: F) -> F {
    if x <= offset || limit <= ONE || decay_rate.0 <= 0 {
        return ONE;
    }
    let limit = limit - ONE;
    let accel = decay_rate / limit.abs();
    let constant = -limit / accel;
    let offset_x = offset - x;
    let decay = (accel * offset_x).exp();
    (limit * (decay / accel - offset_x) + constant) / x + ONE
}

fn synchronous(x: F, gamma: F, smooth: F, motivity: F, sync_speed: F) -> F {
    let log_motivity = motivity.ln();
    let gamma_const = gamma / log_motivity;
    let log_syncspeed = sync_speed.ln();
    let sharpness = if smooth.0 == 0 { fx(16.0) } else { fx(0.5) / smooth };
    if sharpness >= fx(16.0) {
        let log_space = gamma_const * (x.ln() - log_syncspeed);
        if log_space < -ONE {
            return ONE / motivity;
        }
        if log_space > ONE {
            return motivity;
        }
        return (log_space * log_motivity).exp();
    }
    if x == sync_speed {
        return ONE;
    }
    let sharpness_recip = ONE / sharpness;
    let log_diff = x.ln() - log_syncspeed;
    if log_diff.0 > 0 {
        let exponent = (gamma_const * log_diff).pow(sharpness).tanh().pow(sharpness_recip);
        (exponent * log_motivity).exp()
    } else {
        let exponent = -(-gamma_const * log_diff).pow(sharpness).tanh().pow(sharpness_recip);
        (exponent * log_motivity).exp()
    }
}

/// The driver's `sensitivity()`: the factors for X and Y at an input speed.
fn raw(s: &State, speed: F) -> (F, F) {
    let v = |p| fx(s.get(p));
    let sens = match s.mode {
        Mode::Linear => linear(speed, v(Param::Accel), v(Param::Offset), v(Param::OutputCap)),
        Mode::Natural => natural(speed, v(Param::DecayRate), v(Param::Offset), v(Param::Limit)),
        Mode::Synchronous => synchronous(speed, v(Param::Gamma), v(Param::Smooth), v(Param::Motivity), v(Param::SyncSpeed)),
        Mode::NoAccel => ONE,
    } * v(Param::SensMult);
    (sens, sens * v(Param::YxRatio))
}

/// Output speed over input speed, for X and for Y, at `speed` counts/ms (after the driver has
/// scaled the mouse to 1000 DPI).
pub fn sensitivity(s: &State, speed: f64) -> (f64, f64) {
    let (x, y) = raw(s, fx(speed));
    (x.0 as f64 / ONE.0 as f64, y.0 as f64 / ONE.0 as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maccel::Set;

    /// The driver's defaults, with the given mode and changes.
    fn with(mode: Mode, sets: &[(Param, f64)]) -> State {
        let mut s = State { mode, vals: [0.0; 13] };
        let defaults = [
            (Param::SensMult, 1.0),
            (Param::YxRatio, 1.0),
            (Param::InputDpi, 1000.0),
            (Param::DecayRate, 0.1),
            (Param::Limit, 1.5),
            (Param::Gamma, 1.0),
            (Param::Smooth, 0.5),
            (Param::Motivity, 1.5),
            (Param::SyncSpeed, 5.0),
        ];
        for &(p, v) in defaults.iter().chain(sets) {
            s.apply(Set::Param(p, v));
        }
        s
    }

    fn x(s: &State, speed: f64) -> f64 {
        sensitivity(s, speed).0
    }

    /// Equal as far as the fixed point's `exp` and `ln` go.
    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn fixed_point_basics() {
        assert_eq!(fx(1.5).0, 3 << 31);
        assert_eq!(fx(-0.5).0, -(1 << 31));
        assert_eq!((fx(3.0) * fx(0.5)).0, fx(1.5).0);
        assert_eq!((fx(3.0) / fx(2.0)).0, fx(1.5).0);
        assert_eq!((fx(3.0) / F(0)).0, 0);
        assert!(close(fx(1.0).exp().0 as f64 / ONE.0 as f64, std::f64::consts::E));
        assert!(close(fx(10.0).ln().0 as f64 / ONE.0 as f64, 10f64.ln()));
        assert!(close(fx(2.0).pow(fx(0.5)).0 as f64 / ONE.0 as f64, 2f64.sqrt()));
        assert!(close(fx(0.5).tanh().0 as f64 / ONE.0 as f64, 0.5f64.tanh()));
    }

    #[test]
    fn curves() {
        let none = with(Mode::NoAccel, &[(Param::SensMult, 1.3), (Param::YxRatio, 0.5)]);
        assert!(close(x(&none, 0.5), 1.3) && close(x(&none, 60.0), 1.3));
        assert!(close(sensitivity(&none, 10.0).1, 0.65));

        let lin = with(Mode::Linear, &[(Param::Accel, 0.1)]);
        assert!(close(x(&lin, 10.0), 2.0)); // 1 + 0.1 * 10
        let off = with(Mode::Linear, &[(Param::Accel, 0.1), (Param::Offset, 5.0)]);
        assert!(close(x(&off, 5.0), 1.0));
        assert!(close(x(&off, 10.0), 1.25)); // 1 + 0.1 * 5² / 10
        let cap = with(Mode::Linear, &[(Param::Accel, 0.1), (Param::OutputCap, 1.5)]);
        assert!(close(x(&cap, 4.0), 1.4) && close(x(&cap, 60.0), 1.5));
        let down = with(Mode::Linear, &[(Param::Accel, 0.1), (Param::OutputCap, 0.5)]);
        assert!(close(x(&down, 60.0), 0.5));

        let nat = with(Mode::Natural, &[]);
        assert!(x(&nat, 5.0) > 1.0 && x(&nat, 5.0) < x(&nat, 50.0) && x(&nat, 50.0) < 1.5);
        assert!(close(x(&with(Mode::Natural, &[(Param::Limit, 1.0)]), 30.0), 1.0));
        assert!(close(x(&with(Mode::Natural, &[(Param::Offset, 8.0)]), 8.0), 1.0));

        let sync = with(Mode::Synchronous, &[(Param::Motivity, 2.0)]);
        assert!(close(x(&sync, 5.0), 1.0)); // at the sync speed
        assert!(close(x(&sync, 10.0), (2f64.ln() * 1f64.tanh()).exp())); // gamma 1, smooth 0.5
        assert!(close(x(&sync, 2.5), (-(2f64.ln()) * 1f64.tanh()).exp()));
        let hard = with(Mode::Synchronous, &[(Param::Motivity, 3.0), (Param::Smooth, 0.0)]);
        assert!(close(x(&hard, 0.5), 1.0 / 3.0) && close(x(&hard, 5.0), 1.0) && close(x(&hard, 60.0), 3.0));
    }

    /// The reason for the port: here the formula gives 1/1.5, the driver gives 1.
    #[test]
    fn keeps_the_drivers_overflow() {
        let s = with(Mode::Synchronous, &[(Param::Gamma, 0.5), (Param::Smooth, 0.1), (Param::SyncSpeed, 30.0)]);
        assert!(close(x(&s, 0.5), 1.0));
    }

    /// Run by hand (`cargo test -- --ignored`): the port against the driver's own C, built from
    /// the source of the module that is installed. Every value must be the same integer.
    #[test]
    #[ignore]
    fn matches_the_driver() {
        let bin = std::env::temp_dir().join(format!("maccel-panel-sens-{}", std::process::id()));
        let src = std::env::var("MACCEL_DRIVER_SRC").unwrap_or_else(|_| "/usr/src/maccel-0.5.9".into());
        let cc = std::process::Command::new("cc").args(["-DFIXEDPT_BITS=64", "-I", &src, "dev/sens.c", "-lm", "-o"]).arg(&bin).status().unwrap();
        assert!(cc.success());
        let mut cases = vec![
            with(Mode::Linear, &[(Param::Accel, 0.05)]),
            with(Mode::Linear, &[(Param::Accel, 0.3), (Param::Offset, 8.0), (Param::OutputCap, 2.0)]),
            with(Mode::Linear, &[(Param::Accel, 0.1), (Param::OutputCap, 0.5)]),
            with(Mode::Natural, &[]),
            with(Mode::Natural, &[(Param::DecayRate, 0.03), (Param::Offset, 8.0), (Param::Limit, 3.0)]),
            with(Mode::Natural, &[(Param::DecayRate, 1.7), (Param::Limit, 9.0)]),
            with(Mode::NoAccel, &[]),
        ];
        for gamma in [0.05, 0.5, 1.0, 2.5, 5.0] {
            for smooth in [0.0, 0.01, 0.1, 0.25, 0.5, 0.75, 1.0] {
                for motivity in [1.01, 1.5, 2.0, 4.0, 8.0] {
                    for sync_speed in [0.1, 2.0, 5.0, 12.0, 50.0] {
                        cases.push(with(Mode::Synchronous, &[(Param::Gamma, gamma), (Param::Smooth, smooth), (Param::Motivity, motivity), (Param::SyncSpeed, sync_speed)]));
                    }
                }
            }
        }
        for s in &cases {
            let mut args = vec![(s.mode as u8).to_string()];
            args.extend(s.mode.params().iter().map(|&p| s.get(p).to_string()));
            let out = std::process::Command::new(&bin).args(&args).output().unwrap();
            let theirs: Vec<i64> = String::from_utf8_lossy(&out.stdout).lines().map(|l| l.parse().unwrap()).collect();
            // Fewer lines: the C died on a quotient too big for `idivq`, as the driver would.
            for (i, &c) in theirs.iter().enumerate() {
                let speed = fx((i + 1) as f64 * 0.5);
                assert_eq!(raw(s, speed).0.0, c, "{args:?} at {}", (i + 1) as f64 * 0.5);
            }
            if theirs.len() < 128 {
                eprintln!("{args:?}: the driver's code stops at speed {}", (theirs.len() + 1) as f64 * 0.5);
            }
        }
        let _ = std::fs::remove_file(&bin);
    }
}
