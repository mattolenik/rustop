/// Not re-exported from the root, like `bt`.
#[cfg(feature = "bar")]
pub mod bar;
/// Not re-exported from the root, unlike the rest: its names (`Snapshot`, `snapshot`) need the
/// module's name in front.
pub mod bt;
pub mod chrome;
/// Not re-exported from the root, like `bt`.
#[cfg(feature = "colour-emoji")]
pub mod colour_emoji;
/// Not re-exported from the root, like `bt`.
#[cfg(feature = "dialogs")]
pub mod dialog;
pub mod dirs;
/// Not re-exported from the root, like `bt`.
#[cfg(feature = "emoji")]
pub mod emoji;
pub mod focus;
pub mod fonts;
/// Not re-exported from the root, like `bt`.
#[cfg(feature = "icons")]
pub mod icons;
pub mod launch;
/// Not re-exported from the root, like `bt`.
#[cfg(feature = "layer")]
pub mod layer;
/// Not re-exported from the root, like `bt`.
#[cfg(feature = "portal")]
pub mod links;
pub mod lock;
/// Not re-exported from the root, like `bt`.
pub mod matcher;
pub mod natural;
pub mod palette;
pub mod pipe;
/// Not re-exported from the root, like `bt`.
#[cfg(feature = "portal")]
pub mod portal;
/// Not re-exported from the root, like `bt`.
pub mod power;
pub mod run;
pub mod scheme;
/// Not re-exported from the root, like `bt`.
pub mod sway;
pub mod sway_settings;
pub mod state;
pub mod theme;
pub mod users;
pub mod visuals;
/// Not re-exported from the root, like `bt`.
pub mod windows;

pub use chrome::*;
pub use dirs::*;
pub use focus::*;
pub use fonts::system_fonts;
pub use launch::launch_env;
pub use lock::*;
pub use natural::natural;
pub use palette::*;
pub use run::{run, run_tied};
pub use scheme::*;
pub use state::*;
pub use theme::*;
pub use visuals::*;

use std::path::Path;
use std::sync::{OnceLock, PoisonError, RwLock};

/// The scheme whose file `link` points at, and its palette; the default, as compiled in, if
/// `link` is no symlink or its file cannot be read.
fn palette_at(link: &Path) -> (String, Palette) {
    let file = std::fs::read_link(link)
        .ok()
        .and_then(|target| Some(link.parent()?.join(target)));
    let scheme = file
        .and_then(|file| scheme::from_file(&file).ok())
        .unwrap_or_else(default_scheme);
    let palette = Palette::from_scheme(&scheme);
    (scheme.id, palette)
}

fn load() -> (String, Palette) {
    palette_at(&state_file())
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

/// Reloads the palette each time [`state_file`] is pointed at a scheme, then calls `on_change`.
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
    fn follows_the_link_and_falls_back_to_the_default() {
        let dir = std::env::temp_dir().join(format!("rustop-common-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let link = dir.join("state/theme");
        let default = Palette::from_scheme(&default_scheme());
        let default = (DEFAULT_ID.to_owned(), default);
        assert_eq!(palette_at(&link), default, "nothing there");
        let twilight = Path::new(scheme::SOURCE).join("twilight.yaml");
        point_at(&link, &twilight).unwrap();
        let (id, palette) = palette_at(&link);
        assert_eq!(id, "twilight");
        let scheme = scheme::from_file(&twilight).unwrap();
        assert_eq!(palette, Palette::from_scheme(&scheme));
        // The id is the name of the file the link names, whatever that file is.
        std::fs::copy(&twilight, dir.join("mine.yaml")).unwrap();
        point_at(&link, Path::new("../mine.yaml")).unwrap();
        assert_eq!(palette_at(&link), ("mine".to_owned(), palette));
        point_at(&link, &dir.join("gone.yaml")).unwrap();
        assert_eq!(palette_at(&link), default, "a link to no file");
        // What versions before the link wrote there.
        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, "twilight\n").unwrap();
        assert_eq!(palette_at(&link), default, "a plain file");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
