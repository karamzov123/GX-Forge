//! The user's settings file: `GX_SETTINGS`, else
//! `~/.config/gx-forge/settings.json`. One JSON object; each part of the
//! editor owns a key in it (`"keys"`, `"layouts"`, `"editor"`) and rewrites
//! only that. `"editor"` holds the small preferences ([`Pref`]): which
//! guides show, Build & Test's choices, folded panels, places…

use std::path::{Path, PathBuf};

/// Where the settings file is.
pub fn path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GX_SETTINGS").filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(path));
    }
    if cfg!(windows) {
        return std::env::var_os("APPDATA").filter(|a| !a.is_empty()).map(|a| Path::new(&a).join("gx-forge").join("settings.json"));
    }
    Some(crate::paths::home()?.join(".config/gx-forge/settings.json"))
}

/// The settings (an empty object when the file is missing or unreadable).
pub fn load(path: &Path) -> serde_json::Value {
    std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).filter(serde_json::Value::is_object).unwrap_or_else(|| serde_json::json!({}))
}

/// Set `key` to `value`, keeping every other key (through a sibling
/// temporary file).
///
/// A file that is there but is not settings (a slip while editing it by
/// hand) is first put aside as `settings.json.unreadable`, never lost.
pub fn save_key(path: &Path, key: &str, value: serde_json::Value) -> std::io::Result<()> {
    save_entry(path, key, Some(value))
}

/// [`save_key`]; `None` takes the key out. (Also for `names.json`.)
pub fn save_entry(path: &Path, key: &str, value: Option<serde_json::Value>) -> std::io::Result<()> {
    let mut settings = match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(settings) if settings.is_object() => settings,
            _ if bytes.trim_ascii().is_empty() => serde_json::json!({}),
            _ => {
                std::fs::write(path.with_extension("json.unreadable"), &bytes)?;
                serde_json::json!({})
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(error) => return Err(error),
    };
    match value {
        Some(value) => settings[key] = value,
        None => {
            settings.as_object_mut().map(|all| all.remove(key));
        }
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let staging = path.with_extension("json.tmp");
    std::fs::write(&staging, serde_json::to_string_pretty(&settings).map_err(std::io::Error::other)? + "\n")?;
    std::fs::rename(&staging, path)
}

/// One small preference in the settings file's `"editor"` object.
/// Editors before 2026-11 kept it in the window's own memory under
/// `legacy`: found there, it moves into the file.
#[derive(Clone, Copy, Debug)]
pub struct Pref {
    pub name: &'static str,
    pub legacy: &'static str,
}

const FILE_ID: &str = "gx_settings_file";

/// Where the preferences are written this run (`None`: only kept in memory,
/// as in tests). Set once, when the window opens.
pub fn use_file(ctx: &eframe::egui::Context, path: Option<PathBuf>) {
    ctx.data_mut(|d| d.insert_temp(eframe::egui::Id::new(FILE_ID), path));
}

fn file(ctx: &eframe::egui::Context) -> Option<PathBuf> {
    ctx.data(|d| d.get_temp::<Option<PathBuf>>(eframe::egui::Id::new(FILE_ID))).flatten()
}

/// `pref`'s value, read from the settings file once and then from memory.
pub fn get<T>(ctx: &eframe::egui::Context, pref: Pref) -> Option<T>
where
    T: serde::Serialize + serde::de::DeserializeOwned + Clone + Send + Sync + 'static,
{
    let id = eframe::egui::Id::new(("gx_pref", pref.name));
    if let Some(known) = ctx.data(|d| d.get_temp::<Option<T>>(id)) {
        return known;
    }
    let path = file(ctx);
    let stored = path.as_deref().and_then(|p| serde_json::from_value::<T>(load(p)["editor"][pref.name].clone()).ok());
    let value = stored.or_else(|| {
        let old = ctx.data_mut(|d| d.get_persisted::<T>(eframe::egui::Id::new(pref.legacy)))?;
        if let Some(p) = &path {
            let _ = write(p, pref.name, &old);
        }
        Some(old)
    });
    ctx.data_mut(|d| d.insert_temp(id, value.clone()));
    value
}

/// Set `pref` (in memory at once, and in the settings file).
pub fn set<T>(ctx: &eframe::egui::Context, pref: Pref, value: T) -> std::io::Result<()>
where
    T: serde::Serialize + serde::de::DeserializeOwned + Clone + Send + Sync + 'static,
{
    let id = eframe::egui::Id::new(("gx_pref", pref.name));
    if ctx.data(|d| d.get_temp::<Option<T>>(id)).is_some_and(|known| serde_json::to_value(&known).ok() == serde_json::to_value(Some(&value)).ok()) {
        return Ok(());
    }
    ctx.data_mut(|d| d.insert_temp(id, Some(value.clone())));
    match file(ctx) {
        Some(path) => write(&path, pref.name, &value),
        // No file (tests): the window's memory, as before.
        None => {
            ctx.data_mut(|d| d.insert_persisted(eframe::egui::Id::new(pref.legacy), value));
            Ok(())
        }
    }
}

fn write<T: serde::Serialize>(path: &Path, name: &str, value: &T) -> std::io::Result<()> {
    let mut editor = load(path)["editor"].clone();
    if !editor.is_object() {
        editor = serde_json::json!({});
    }
    editor[name] = serde_json::to_value(value).map_err(std::io::Error::other)?;
    save_key(path, "editor", editor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_rewritten_and_the_others_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("nested/settings.json");
        assert_eq!(load(&file), serde_json::json!({}));
        save_key(&file, "keys", serde_json::json!({ "track": { "road.cut": "x" } })).unwrap();
        save_key(&file, "layouts", serde_json::json!({ "SURFACE": { "right": ["Filter"] } })).unwrap();
        let back = load(&file);
        assert_eq!(back["keys"]["track"]["road.cut"], "x");
        assert_eq!(back["layouts"]["SURFACE"]["right"][0], "Filter");
        std::fs::write(&file, "not json").unwrap();
        assert_eq!(load(&file), serde_json::json!({}));
    }

    #[test]
    fn a_file_with_a_slip_in_it_is_put_aside_before_it_is_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let slip = "{ \"keys\": { \"track\": {} }, }";
        std::fs::write(&file, slip).unwrap();
        save_key(&file, "editor", serde_json::json!({ "grid": true })).unwrap();
        assert_eq!(load(&file)["editor"]["grid"], true);
        assert_eq!(std::fs::read_to_string(dir.path().join("settings.json.unreadable")).unwrap(), slip);
    }

    #[test]
    fn preferences_live_in_the_file_and_move_there_from_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let ctx = eframe::egui::Context::default();
        const GRID: Pref = Pref { name: "grid", legacy: "gx_old_grid" };
        const SIZE: Pref = Pref { name: "size", legacy: "gx_old_size" };
        // An older editor kept it in the window's memory.
        ctx.data_mut(|d| d.insert_persisted(eframe::egui::Id::new("gx_old_grid"), [true, false]));
        use_file(&ctx, Some(path.clone()));
        assert_eq!(get::<[bool; 2]>(&ctx, GRID), Some([true, false]));
        assert_eq!(load(&path)["editor"]["grid"], serde_json::json!([true, false]), "moved into the file");
        assert_eq!(get::<u8>(&ctx, SIZE), None);
        set(&ctx, SIZE, 7u8).unwrap();
        assert_eq!(get::<u8>(&ctx, SIZE), Some(7));
        // A new run reads the file.
        let fresh = eframe::egui::Context::default();
        use_file(&fresh, Some(path.clone()));
        assert_eq!((get::<u8>(&fresh, SIZE), get::<[bool; 2]>(&fresh, GRID)), (Some(7), Some([true, false])));
        save_key(&path, "keys", serde_json::json!({})).unwrap();
        assert_eq!(load(&path)["editor"]["size"], 7, "other keys do not disturb it");
    }
}
