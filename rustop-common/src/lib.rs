/// Not re-exported from the root, like `bt`.
#[cfg(feature = "bar")]
pub mod bar;
/// Not re-exported from the root, unlike the rest: its names (`Snapshot`, `snapshot`) need the
/// module's name in front.
pub mod bt;
pub mod chrome;
/// Not re-exported from the root, like `bt`.
#[cfg(feature = "dialogs")]
pub mod dialog;
pub mod dirs;
pub mod focus;
/// Not re-exported from the root, like `bt`.
#[cfg(feature = "icons")]
pub mod icons;
pub mod launch;
/// Not re-exported from the root, like `bt`.
#[cfg(feature = "layer")]
pub mod layer;
pub mod lock;
pub mod palette;
/// Not re-exported from the root, like `bt`.
pub mod power;
pub mod run;
pub mod scheme;
/// Not re-exported from the root, like `bt`.
pub mod sway;
pub mod sway_settings;
pub mod state;
pub mod theme;
pub mod visuals;
/// Not re-exported from the root, like `bt`.
pub mod windows;

pub use chrome::*;
pub use dirs::*;
pub use focus::*;
pub use launch::launch_env;
pub use lock::*;
pub use palette::*;
pub use run::run;
pub use scheme::*;
pub use state::*;
pub use theme::*;
pub use visuals::*;

use std::path::Path;
use std::sync::{OnceLock, PoisonError, RwLock};

/// The saved id (or [`DEFAULT_ID`] if there is none or no such scheme) and its palette.
fn palette_for(saved: Option<&str>, user: &Path) -> (String, Palette) {
    let mut all = schemes_in(user);
    let at = |id: &str| all.iter().position(|s| s.id == id);
    let i = saved
        .and_then(at)
        .or_else(|| at(DEFAULT_ID))
        .expect("the default scheme is built in");
    let scheme = all.swap_remove(i);
    let palette = Palette::from_scheme(&scheme);
    (scheme.id, palette)
}

fn load() -> (String, Palette) {
    palette_for(read_id(&state_file()).as_deref(), &user_dir())
}

static CURRENT: OnceLock<RwLock<(String, Palette)>> = OnceLock::new();

fn current() -> &'static RwLock<(String, Palette)> {
    CURRENT.get_or_init(|| RwLock::new(load()))
}

fn reload() {
    // Loading under the lock keeps an older read from overwriting a newer one.
    let mut now = current().write().unwrap_or_else(PoisonError::into_inner);
    *now = load();
}

/// The palette in use; loaded from [`state_file`] on first call.
pub fn cur() -> Palette {
    current().read().unwrap_or_else(PoisonError::into_inner).1
}

/// The id of the scheme in use.
pub fn current_id() -> String {
    current()
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .0
        .clone()
}

/// Reloads the palette on every change of the saved choice, then calls `on_change`.
pub fn watch(on_change: impl Fn() + Send + 'static) {
    watch_path(state_file(), move || {
        reload();
        on_change();
    });
    // The choice may have changed between the first load and the watch.
    reload();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_saved_id_falls_back() {
        let user = Path::new("/nonexistent/rustop-common");
        for (saved, id) in [
            (None, DEFAULT_ID),
            (Some("no-such"), DEFAULT_ID),
            (Some("twilight"), "twilight"),
        ] {
            let (got, palette) = palette_for(saved, user);
            assert_eq!(got, id);
            let scheme = schemes_in(user).into_iter().find(|s| s.id == id).unwrap();
            assert_eq!(palette, Palette::from_scheme(&scheme));
        }
    }
}
