//! Discovery contract. No shell commands, executable paths, SVG, remote URLs or
//! startup directives are read from a manifest. The directory owns its identity.
use crate::{
    AppId,
    runtime::{Catalog, Installation, component},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 8192;
const MAX_APPS: usize = 96;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Files,
    Tools,
    System,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Intent {
    #[serde(rename = "file.preview")]
    Preview,
    #[serde(rename = "folder.search")]
    Search,
    #[serde(rename = "folder.analyze")]
    Analyze,
    #[serde(rename = "file.open")]
    Open,
}
impl Intent {
    pub fn name(self) -> &'static str {
        match self {
            Self::Preview => "file.preview",
            Self::Search => "folder.search",
            Self::Analyze => "folder.analyze",
            Self::Open => "file.open",
        }
    }
    pub fn accepts(self, path: &Path) -> bool {
        match self {
            Self::Preview | Self::Open => path.is_file(),
            Self::Search | Self::Analyze => path.is_dir(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u16,
    pub id: AppId,
    pub name: String,
    pub version: String,
    pub group: Group,
    pub help: String,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub tags: String,
    #[serde(default)]
    pub intents: Vec<Intent>,
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn printable(s: &str, max: usize) -> bool {
    s.trim() == s
        && s.chars().count() <= max
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn slug(id: &str) -> Option<&str> {
    AppId::parse(id).ok()?;
    let key = &id[7..];
    if component(id).is_some()
        || matches!(
            key,
            "host" | "bridge" | "sdk" | "core" | "design" | "con" | "prn" | "aux" | "nul"
        )
        || (key.len() == 4
            && (key.starts_with("com") || key.starts_with("lpt"))
            && key.as_bytes()[3].is_ascii_digit())
    {
        return None;
    }
    Some(key)
}
impl Manifest {
    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(invalid());
        }
        let m: Self = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        if m.schema != 1
            || slug(m.id.as_str()).is_none()
            || m.name.is_empty()
            || !printable(&m.name, 32)
            || m.help.is_empty()
            || !printable(&m.help, 72)
            || !printable(&m.tags, 160)
            || !printable(&m.about, 600)
            || m.version.split('.').count() != 3
            || !m
                .version
                .split('.')
                .all(|v| v.parse::<u32>().is_ok_and(|n| n.to_string() == v))
            || m.intents.len() > 4
            || m.intents
                .iter()
                .enumerate()
                .any(|(i, k)| m.intents[..i].contains(k))
        {
            return Err(invalid());
        }
        Ok(m)
    }
}
fn plain(p: &Path, directory: bool) -> bool {
    let Ok(meta) = p.symlink_metadata() else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    if directory {
        meta.is_dir()
    } else {
        meta.is_file()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub apps: Vec<Installation>,
    pub manifests: Vec<Manifest>,
    pub rejected: usize,
}

impl Catalog {
    fn apps_dir(&self) -> PathBuf {
        self.root.join("Programs/native/apps")
    }
    fn safe_root(&self) -> bool {
        ["Programs", "Programs/native", "Programs/native/apps"]
            .iter()
            .all(|d| plain(&self.root.join(d), true))
    }
    fn load_entry(&self, id: &str) -> Option<(Installation, Manifest)> {
        let key = slug(id)?;
        let dir = self.apps_dir().join(key);
        let file = dir.join("native.json");
        let executable = dir.join(format!("{key}.exe"));
        if !plain(&dir, true) || !plain(&file, false) || !plain(&executable, false) {
            return None;
        }
        let mut bytes = Vec::new();
        fs::File::open(&file)
            .ok()?
            .take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        let m = Manifest::parse(&bytes).ok()?;
        if m.id.as_str() != id {
            return None;
        }
        let enabled = self.link_enabled(id);
        let actions = if enabled {
            m.intents.iter().map(|k| k.name().to_owned()).collect()
        } else {
            vec![]
        };
        Some((
            Installation {
                id: id.into(),
                name: m.name.clone(),
                executable,
                enabled,
                actions,
            },
            m,
        ))
    }
    pub(crate) fn extension(&self, id: &str) -> Option<Installation> {
        slug(id)?;
        if !self.safe_root() {
            return None;
        }
        self.load_entry(id).map(|p| p.0)
    }
    /// Read each declaration once, in stable order. No executable is loaded during discovery.
    pub fn snapshot(&self) -> Snapshot {
        let mut out = Snapshot {
            apps: crate::runtime::COMPONENTS
                .iter()
                .filter_map(|c| self.find(c.id))
                .collect(),
            manifests: Vec::new(),
            rejected: 0,
        };
        if !self.safe_root() {
            return out;
        }
        let Ok(dirs) = fs::read_dir(self.apps_dir()) else {
            return out;
        };
        let mut ids = Vec::new();
        for entry in dirs.take(513) {
            let Some(name) = entry.ok().and_then(|e| e.file_name().into_string().ok()) else {
                out.rejected += 1;
                continue;
            };
            let id = format!("native.{name}");
            if slug(&id).is_some() {
                ids.push(id)
            } else {
                out.rejected += 1
            }
        }
        ids.sort_unstable();
        for id in ids {
            if let Some((app, m)) = self
                .load_entry(&id)
                .filter(|_| out.manifests.len() < MAX_APPS)
            {
                out.apps.push(app);
                out.manifests.push(m);
            } else {
                out.rejected += 1;
            }
        }
        out
    }
    pub fn providers(&self, intent: Intent) -> Vec<Installation> {
        self.list()
            .into_iter()
            .filter(|a| a.enabled && a.actions.iter().any(|x| x == intent.name()))
            .collect()
    }
}
