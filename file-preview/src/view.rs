//! Zoom and pan: where a picture sits in its area. No egui here. Lengths are in points, and
//! a scale of 1 shows the picture's pixels as they are (100 %).

/// A width and a height, or an x and a y.
pub type V = [f32; 2];

/// Eight screen pixels to one of the picture's.
pub const MAX_ZOOM: f32 = 8.0;
/// One press of + or −.
const STEP: f32 = 1.25;
/// The most pixels of one picture kept, to zoom into: 128 MiB of them. A larger picture is
/// loaded scaled down to this many.
pub const FULL_PIXELS: f32 = 32.0 * 1024.0 * 1024.0;

/// The longest side to load a picture of `size` pixels at, so that it has at most `FULL_PIXELS`.
pub fn detail_side(size: V) -> u32 {
    let shrink = (FULL_PIXELS / (size[0] * size[1]).max(1.0)).sqrt().min(1.0);
    (size[0].max(size[1]) * shrink).floor().max(1.0) as u32
}

/// The scale at which all of `size` shows in `area`. Never above 1: a small picture is not blown up.
pub fn fit(size: V, area: V) -> f32 {
    let along = |i: usize| area[i] / size[i].max(1.0);
    along(0).min(along(1)).clamp(0.001, 1.0)
}

/// The next scale a press of + (`closer`) or − gives. It stops at 100 % on the way past it.
pub fn step(scale: f32, closer: bool) -> f32 {
    let next = if closer { scale * STEP } else { scale / STEP };
    if (scale < 1.0 && next > 1.0) || (scale > 1.0 && next < 1.0) { 1.0 } else { next }
}

/// How the picture is shown. The default is fitted and centred.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct View {
    /// None while fitted, which follows the area as the window changes.
    pub zoom: Option<f32>,
    /// How far the picture's centre is from the area's.
    pub pan: V,
}

impl View {
    pub fn scale(&self, size: V, area: V) -> f32 {
        self.zoom.unwrap_or_else(|| fit(size, area))
    }

    /// Changes the scale to `to`, at most `MAX_ZOOM`, keeping the point of the picture under `at`
    /// (measured from the area's centre) where it is. At the fitting scale or below, it is fitted again.
    pub fn zoom_to(&mut self, to: f32, at: V, size: V, area: V) {
        let from = self.scale(size, area);
        if to <= fit(size, area) * 1.001 {
            *self = View::default();
            return;
        }
        let to = to.min(MAX_ZOOM);
        self.pan = [0, 1].map(|i| at[i] - (at[i] - self.pan[i]) * to / from);
        self.zoom = Some(to);
        self.clamp(size, area);
    }

    pub fn pan_by(&mut self, by: V, size: V, area: V) {
        self.pan = [self.pan[0] + by[0], self.pan[1] + by[1]];
        self.clamp(size, area);
    }

    /// Keeps the picture in view: along a side where it is larger than the area it covers the
    /// area, and along the other it stays centred.
    pub fn clamp(&mut self, size: V, area: V) {
        let scale = self.scale(size, area);
        self.pan = [0, 1].map(|i| {
            let most = ((size[i] * scale - area[i]) / 2.0).max(0.0);
            self.pan[i].clamp(-most, most)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: V = [800.0, 600.0];
    const BIG: V = [4000.0, 2000.0];

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn a_picture_fits_whole_and_is_never_blown_up() {
        assert_eq!(fit(BIG, AREA), 0.2);
        assert_eq!(fit([1000.0, 3000.0], AREA), 0.2);
        assert_eq!(fit([100.0, 50.0], AREA), 1.0);
        assert_eq!(fit(AREA, AREA), 1.0);
        // An area or a picture of no size gives a scale that can still be divided by.
        assert!(fit(BIG, [0.0, -5.0]) > 0.0);
        assert_eq!(fit([0.0, 0.0], AREA), 1.0);
    }

    #[test]
    fn steps_stop_at_100_percent() {
        assert_eq!(step(0.5, true), 0.625);
        assert_eq!(step(0.9, true), 1.0);
        assert_eq!(step(1.0, true), 1.25);
        assert_eq!(step(1.1, false), 1.0);
        assert_eq!(step(1.0, false), 0.8);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let mut v = View::default();
        let at = [200.0, -100.0];
        // The point of the picture under `at`, from the picture's centre, in its own pixels.
        let under = |v: &View| [0, 1].map(|i| (at[i] - v.pan[i]) / v.scale(BIG, AREA));
        let before = under(&v);
        v.zoom_to(1.0, at, BIG, AREA);
        assert_eq!(v.zoom, Some(1.0));
        assert!(near(under(&v)[0], before[0]) && near(under(&v)[1], before[1]), "{v:?}");
        v.zoom_to(2.5, at, BIG, AREA);
        assert!(near(under(&v)[0], before[0]) && near(under(&v)[1], before[1]), "{v:?}");
        // About the centre, a centred picture stays centred.
        let mut v = View::default();
        v.zoom_to(1.0, [0.0, 0.0], BIG, AREA);
        assert_eq!(v.pan, [0.0, 0.0]);
    }

    #[test]
    fn zoom_has_two_ends() {
        let mut v = View::default();
        v.zoom_to(100.0, [0.0, 0.0], BIG, AREA);
        assert_eq!(v.zoom, Some(MAX_ZOOM));
        // Down to the fitting scale or past it: fitted and centred again.
        v.pan_by([300.0, 300.0], BIG, AREA);
        v.zoom_to(0.2, [50.0, 50.0], BIG, AREA);
        assert_eq!(v, View::default());
        v.zoom_to(0.05, [0.0, 0.0], BIG, AREA);
        assert_eq!(v, View::default());
        // Stepping in from the fit and back out ends fitted, whatever the rounding.
        v.zoom_to(step(v.scale(BIG, AREA), true), [0.0, 0.0], BIG, AREA);
        assert_eq!(v.zoom, Some(0.25));
        v.zoom_to(step(0.25, false), [0.0, 0.0], BIG, AREA);
        assert_eq!(v, View::default());
        // A small picture fits at 100 % and can still be zoomed into.
        let small = [100.0, 50.0];
        v.zoom_to(step(v.scale(small, AREA), true), [0.0, 0.0], small, AREA);
        assert_eq!(v.zoom, Some(1.25));
    }

    #[test]
    fn panning_cannot_take_the_picture_out_of_view() {
        // At 50 % the picture is 2000 × 1000 in 800 × 600: 600 and 200 to spare each way.
        let mut v = View { zoom: Some(0.5), pan: [0.0, 0.0] };
        v.pan_by([10_000.0, -10_000.0], BIG, AREA);
        assert_eq!(v.pan, [600.0, -200.0]);
        v.pan_by([-650.0, 250.0], BIG, AREA);
        assert_eq!(v.pan, [-50.0, 50.0]);
        // Wider than the area but not as tall: it moves sideways only.
        let mut v = View { zoom: Some(0.25), pan: [0.0, 0.0] };
        v.pan_by([500.0, 500.0], BIG, AREA);
        assert_eq!(v.pan, [100.0, 0.0]);
        // Fitted, it does not move at all.
        let mut v = View::default();
        v.pan_by([40.0, 40.0], BIG, AREA);
        assert_eq!(v.pan, [0.0, 0.0]);
        // The window shrinks under a panned picture: the pan is brought back within the new limits.
        let mut v = View { zoom: Some(0.5), pan: [600.0, 200.0] };
        v.clamp(BIG, [1800.0, 1000.0]);
        assert_eq!(v.pan, [100.0, 0.0]);
    }

    #[test]
    fn a_large_picture_is_loaded_within_the_bound() {
        assert_eq!(detail_side([6000.0, 4000.0]), 6000); // 24 MP: as it is
        assert_eq!(detail_side([300.0, 200.0]), 300);
        assert_eq!(detail_side([0.0, 0.0]), 1);
        let side = detail_side([16384.0, 8192.0]); // 128 MP: a quarter of the pixels, half each side
        assert_eq!(side, 8192);
        let side = detail_side([10000.0, 10000.0]) as f32;
        assert!(side * side <= FULL_PIXELS && side > 5700.0, "{side}");
    }
}
