pub mod palette;
pub mod scheme;
pub mod state;
pub mod visuals;

pub use palette::*;
pub use scheme::*;
pub use state::*;
pub use visuals::*;

use std::io;
use std::path::Path;
use std::sync::{OnceLock, RwLock};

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
    let mut now = current().write().unwrap();
    *now = load();
}

/// The palette in use; loaded from [`state_file`] on first call.
pub fn cur() -> Palette {
    current().read().unwrap().1
}

/// The id of the scheme in use.
pub fn current_id() -> String {
    current().read().unwrap().0.clone()
}

fn set_in(path: &Path, user: &Path, id: &str) -> io::Result<()> {
    if !schemes_in(user).iter().any(|s| s.id == id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("no scheme {id:?}"),
        ));
    }
    write_id(path, id)
}

/// Saves `id` as the choice; running apps pick it up through [`watch`].
pub fn set(id: &str) -> io::Result<()> {
    set_in(&state_file(), &user_dir(), id)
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
        let user = Path::new("/nonexistent/rustop-theme");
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

    #[test]
    fn unknown_id_is_not_written() {
        let dir = std::env::temp_dir().join(format!("rustop-theme-set-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("theme");
        let err = set_in(&path, &dir, "no-such").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        assert!(!dir.exists());
        set_in(&path, &dir, "twilight").unwrap();
        assert_eq!(read_id(&path).as_deref(), Some("twilight"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
