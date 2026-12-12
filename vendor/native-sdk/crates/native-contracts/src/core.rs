//! Core v1. Hub is the single writer. Components read their own effective preferences
//! without starting another process or depending on the presence of Hub.
use crate::runtime::{Catalog, component};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const LIMIT: u64 = 32 * 1024;
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}
impl Theme {
    pub fn dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub theme: Theme,
    /// Optional in-app notices only. Errors and confirmations are always shown.
    pub notifications: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            notifications: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    schema: u32,
    pub shared: Preferences,
    /// Component ID -> physical Ctrl+Alt+letter/digit. No commands or executable paths.
    pub shortcuts: BTreeMap<String, char>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            schema: 1,
            shared: Preferences::default(),
            shortcuts: BTreeMap::new(),
        }
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid Core settings")
}
impl Settings {
    fn validate(&self) -> io::Result<()> {
        let mut keys = BTreeSet::new();
        if self.schema != 1
            || self.shortcuts.iter().any(|(id, key)| {
                crate::AppId::parse(id).is_err()
                    || id == "native.hub"
                    || !(key.is_ascii_uppercase() || key.is_ascii_digit())
                    || !keys.insert(*key)
            })
        {
            return Err(invalid());
        }
        Ok(())
    }
    /// Validate the complete candidate before replacing the current mapping.
    pub fn bind(&mut self, id: &str, key: Option<char>) -> io::Result<()> {
        if id == "native.hub" || component(id).is_none() {
            return Err(invalid());
        }
        self.assign(id, key)
    }
    pub fn bind_installed(&mut self, c: &Catalog, id: &str, key: Option<char>) -> io::Result<()> {
        if component(id).is_some() {
            return self.bind(id, key);
        }
        if crate::AppId::parse(id).is_err()
            || (key.is_some() && !c.find(id).is_some_and(|a| a.enabled))
        {
            return Err(invalid());
        }
        self.assign(id, key)
    }
    fn assign(&mut self, id: &str, key: Option<char>) -> io::Result<()> {
        let mut next = self.clone();
        if let Some(key) = key {
            next.shortcuts.insert(id.to_owned(), key);
        } else {
            next.shortcuts.remove(id);
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
}

impl Catalog {
    fn core_path(&self) -> PathBuf {
        self.root
            .join("native")
            .join("core")
            .join("settings.v1.json")
    }
    /// Only absence means first run. A broken or newer profile must not be overwritten.
    pub fn read_core(&self) -> io::Result<Settings> {
        let mut core = Self::read_settings(self.core_path())?;
        let keys = Self::read_settings(self.core_path().with_file_name("app-keys.v1.json"))?;
        if keys.shortcuts.keys().any(|id| component(id).is_some()) {
            return Err(invalid());
        }
        core.shortcuts.extend(keys.shortcuts);
        core.validate()?;
        Ok(core)
    }
    fn read_settings(path: PathBuf) -> io::Result<Settings> {
        let file = match File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(e) => return Err(e),
        };
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(invalid());
        }
        let value: Settings = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        value.validate()?;
        Ok(value)
    }
    /// Single-writer transaction. Reject stale snapshots and publish by same-directory rename.
    pub fn write_core(&self, before: &Settings, next: &Settings) -> io::Result<()> {
        next.validate()?;
        if self.read_core()? != *before {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        // Preserve the v1 file for older clients. A single edit may touch one file only.
        fn split(s: &Settings) -> (Settings, Settings) {
            let mut primary = s.clone();
            let mut extra = Settings::default();
            primary.shortcuts.retain(|id, key| {
                if component(id).is_some() {
                    true
                } else {
                    extra.shortcuts.insert(id.clone(), *key);
                    false
                }
            });
            (primary, extra)
        }
        let (old, old_extra) = split(before);
        let (primary, extra) = split(next);
        let (path, next) = if old_extra != extra {
            if old != primary {
                return Err(invalid());
            }
            (self.core_path().with_file_name("app-keys.v1.json"), &extra)
        } else {
            (self.core_path(), &primary)
        };
        let parent = path.parent().ok_or_else(invalid)?;
        fs::create_dir_all(parent)?;
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let tmp = parent.join(format!(
            ".core-{}-{}-{}.tmp",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let file = File::create_new(&tmp)?;
        let result = (|| {
            let mut out = file;
            out.write_all(&serde_json::to_vec(next)?)?;
            out.sync_all()?;
            drop(out);
            fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
    pub fn preferences(&self, id: &str) -> Preferences {
        if !self.enabled(id) {
            return Preferences::default();
        }
        Self::read_settings(self.core_path())
            .map(|s| s.shared)
            .unwrap_or_default()
    }
}
pub fn preferences(id: &str) -> Preferences {
    Catalog::current()
        .map(|c| c.preferences(id))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile(key: &str) -> Catalog {
        Catalog::new(std::env::temp_dir().join(
            format!("native-core-{key}-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()),
        ))
        .unwrap()
    }
    #[test]
    fn headless_clients_and_local_opt_out() {
        let c = profile("shared");
        let s = c.read_core().unwrap();
        assert!(!c.root.exists());
        let mut next = s.clone();
        next.shared = Preferences {
            theme: Theme::Dark,
            notifications: false,
        };
        c.write_core(&s, &next).unwrap();
        let client = Catalog::new(c.root.clone()).unwrap();
        for app in ["native.path", "native.flow", "native.hub"] {
            assert_eq!(client.preferences(app), next.shared);
        }
        client.set_enabled("native.flow", false).unwrap();
        assert_eq!(client.preferences("native.flow"), Preferences::default());
        assert_eq!(client.preferences("native.path"), next.shared);
        assert!(c.write_core(&s, &s).is_err());
        c.write_core(&next, &s).unwrap();
        assert_eq!(
            fs::read_dir(c.core_path().parent().unwrap())
                .unwrap()
                .count(),
            1
        );
        fs::remove_dir_all(c.root).unwrap();
    }
    #[test]
    fn corrupt_or_unknown_settings_are_preserved() {
        let c = profile("broken");
        let s = Settings::default();
        c.write_core(&s, &s).unwrap();
        let mut future = s.clone();
        future.schema = 2;
        for data in [
            serde_json::to_vec(&future).unwrap(),
            b"{".to_vec(),
            vec![32; LIMIT as usize + 1],
        ] {
            fs::write(c.core_path(), &data).unwrap();
            assert!(c.read_core().is_err());
            assert_eq!(c.preferences("native.path"), Preferences::default());
            assert!(c.write_core(&s, &s).is_err());
            assert_eq!(fs::read(c.core_path()).unwrap(), data);
        }
        fs::remove_dir_all(c.root).unwrap();
    }
    #[test]
    fn duplicate_or_unsafe_bindings_are_rejected() {
        let mut s = Settings::default();
        s.bind("native.path", Some('P')).unwrap();
        for (id, key) in [
            ("native.flow", 'P'),
            ("native.hub", 'Q'),
            ("native.other", 'A'),
            ("native.path", '/'),
            ("native.path", 'ы'),
        ] {
            assert!(s.bind(id, Some(key)).is_err());
        }
        assert_eq!(s.shortcuts["native.path"], 'P');
        s.bind("native.path", None).unwrap();
        s.bind("native.flow", Some('P')).unwrap();
        assert!(Theme::Dark.dark(false) && !Theme::Light.dark(true));
        assert!(Theme::System.dark(true) && !Theme::System.dark(false));
    }
}
