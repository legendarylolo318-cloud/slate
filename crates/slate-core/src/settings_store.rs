//! The encrypted settings file and the only way to change it.
//!
//! A change is a [`SettingsEdit`]: it holds the store's lock from the read to the write, so
//! two changes at once (a token refresh while a setting is toggled) cannot undo each other.
//! A file that exists but cannot be read is never replaced by defaults: the edit is refused
//! and the file, with the sign-in in it, stays as it is. Only a new sign-in may start over,
//! and it keeps the unreadable file beside the new one.

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::crypto::{self, Crypto};
use crate::{Settings, SlateError};

pub struct SettingsStore {
    path: PathBuf,
    crypto: Arc<Crypto>,
    lock: Mutex<()>,
}

/// A pending change: edit it through `DerefMut`, then [`save`](Self::save). Dropping it
/// without saving changes nothing.
pub struct SettingsEdit<'a> {
    store: &'a SettingsStore,
    settings: Settings,
    _lock: MutexGuard<'a, ()>,
}

impl SettingsStore {
    pub fn new(path: PathBuf, crypto: Arc<Crypto>) -> Self {
        Self {
            path,
            crypto,
            lock: Mutex::new(()),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `Ok(None)` when there is no file yet; `Err` when there is one that cannot be read.
    pub fn read(&self) -> Result<Option<Settings>, SlateError> {
        let data = match std::fs::read(&self.path) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let plain = self.crypto.decrypt(&data)?;
        Ok(Some(serde_json::from_slice(&plain)?))
    }

    /// Starts a change. Refused when the existing file cannot be read.
    pub fn edit(&self) -> Result<SettingsEdit<'_>, SlateError> {
        let lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let settings = self
            .read()
            .inspect_err(|e| log::error!("settings are unreadable, not changed: {e}"))?
            .unwrap_or_default();
        Ok(SettingsEdit {
            store: self,
            settings,
            _lock: lock,
        })
    }

    /// [`edit`](Self::edit) for a sign-in, which must work even when the old file is
    /// damaged: that file is moved aside and the change starts from defaults.
    pub fn edit_or_reset(&self) -> Result<SettingsEdit<'_>, SlateError> {
        if let Ok(edit) = self.edit() {
            return Ok(edit);
        }
        {
            let _lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
            if self.read().is_err() {
                let mut aside = self.path.clone().into_os_string();
                aside.push(".unreadable");
                std::fs::rename(&self.path, &aside)?;
                log::warn!("unreadable settings kept as {aside:?}");
            }
        }
        self.edit()
    }

    /// Re-saves a file from before settings were encrypted.
    pub fn encrypt_plaintext(&self) {
        let plain = std::fs::read(&self.path).is_ok_and(|raw| !crypto::is_encrypted(&raw));
        if plain {
            match self.edit().and_then(SettingsEdit::save) {
                Ok(_) => log::info!("Migrated settings.json to encrypted format"),
                Err(e) => log::warn!("Failed to migrate settings to encrypted: {e}"),
            }
        }
    }
}

impl SettingsEdit<'_> {
    /// Writes the change (atomically) and returns the settings as saved.
    pub fn save(self) -> Result<Settings, SlateError> {
        let json = serde_json::to_string_pretty(&self.settings)?;
        let encrypted = self.store.crypto.encrypt(json.as_bytes())?;
        crate::write_atomic(&self.store.path, &encrypted)?;
        Ok(self.settings)
    }
}

impl Deref for SettingsEdit<'_> {
    type Target = Settings;
    fn deref(&self) -> &Settings {
        &self.settings
    }
}

impl DerefMut for SettingsEdit<'_> {
    fn deref_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(dir: &Path) -> SettingsStore {
        SettingsStore::new(dir.join("settings.json"), Arc::new(Crypto::with_test_key()))
    }

    #[test]
    fn a_missing_file_starts_from_defaults() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        assert!(s.read().unwrap().is_none());
        let mut e = s.edit().unwrap();
        e.volume = 0.25;
        e.save().unwrap();
        assert_eq!(s.read().unwrap().unwrap().volume, 0.25);
    }

    #[test]
    fn an_unreadable_file_is_never_replaced_by_defaults() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        std::fs::write(s.path(), b"SLATdamaged").unwrap();
        assert!(s.edit().is_err());
        assert_eq!(std::fs::read(s.path()).unwrap(), b"SLATdamaged");
    }

    #[test]
    fn a_sign_in_starts_over_and_keeps_the_damaged_file() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        std::fs::write(s.path(), b"SLATdamaged").unwrap();
        s.edit_or_reset().unwrap().save().unwrap();
        assert!(s.read().unwrap().is_some());
        let aside = d.path().join("settings.json.unreadable");
        assert_eq!(std::fs::read(aside).unwrap(), b"SLATdamaged");
    }

    #[test]
    fn a_sign_in_keeps_readable_settings() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        let mut e = s.edit().unwrap();
        e.volume = 0.5;
        e.save().unwrap();
        assert_eq!(s.edit_or_reset().unwrap().volume, 0.5);
    }

    #[test]
    fn changes_at_once_do_not_undo_each_other() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        std::thread::scope(|t| {
            for i in 0..8 {
                let s = &s;
                t.spawn(move || {
                    let mut e = s.edit().unwrap();
                    e.discord_hidden_playlists.push(i.to_string());
                    e.save().unwrap();
                });
            }
        });
        assert_eq!(s.read().unwrap().unwrap().discord_hidden_playlists.len(), 8);
    }
}
