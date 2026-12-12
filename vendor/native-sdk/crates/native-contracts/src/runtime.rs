//! Per-user discovery and local dispatch. An installation does not require the host.
use crate::{Action, AppId, Request, Response, Status};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Component {
    pub id: &'static str,
    pub name: &'static str,
    pub exe: &'static str,
    pub default_dir: &'static str,
    pub actions: &'static [&'static str],
}
pub const COMPONENTS: &[Component] = &[
    Component {
        id: "native.path",
        name: "Path",
        exe: "Path.exe",
        default_dir: "native Path",
        actions: &["path.folder.open"],
    },
    Component {
        id: "native.pack",
        name: "Pack",
        exe: "Pack.exe",
        default_dir: "native/Pack",
        actions: &["pack.archive.open"],
    },
    Component {
        id: "native.srez",
        name: "Срез",
        exe: "Srez.exe",
        default_dir: "Srez",
        actions: &["srez.capture.open", "srez.settings.open"],
    },
    Component {
        id: "native.clip",
        name: "Clip",
        exe: "Buffer.exe",
        default_dir: "Buffer",
        actions: &["clip.history.open", "clip.history.pause"],
    },
    Component {
        id: "native.hub",
        name: "Hub",
        exe: "Hub.exe",
        default_dir: "native/Hub",
        actions: &["hub.open"],
    },
    Component {
        id: "native.run",
        name: "Run",
        exe: "Run.exe",
        default_dir: "native/Run",
        actions: &["run.open"],
    },
    Component {
        id: "native.flow",
        name: "Flow",
        exe: "Flow.exe",
        default_dir: "native/Flow",
        actions: &[
            "flow.transfer.submit",
            "flow.transfer.get_status",
            "flow.transfer.cancel",
        ],
    },
    Component {
        id: "native.shift",
        name: "Shift",
        exe: "Shift.exe",
        default_dir: "native/Shift",
        actions: &[],
    },
    Component {
        id: "native.ctrl",
        name: "Ctrl",
        exe: "Ctrl.exe",
        default_dir: "native/Ctrl",
        actions: &[],
    },
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Installation {
    pub id: String,
    pub name: String,
    pub executable: PathBuf,
    pub enabled: bool,
    pub actions: Vec<String>,
}

pub fn component(id: &str) -> Option<&'static Component> {
    COMPONENTS.iter().find(|c| c.id == id)
}
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "unknown component or invalid argument",
    )
}

#[derive(Clone)]
pub struct Catalog {
    pub(crate) root: PathBuf,
}
impl Catalog {
    pub fn current() -> io::Result<Self> {
        Self::new(std::env::var_os("LOCALAPPDATA").ok_or_else(invalid)?.into())
    }
    pub fn new(root: PathBuf) -> io::Result<Self> {
        if !root.is_absolute() {
            return Err(invalid());
        }
        Ok(Self { root })
    }
    fn marker(&self, c: &Component, ext: &str) -> PathBuf {
        self.root
            .join("native")
            .join("components")
            .join(format!("{}.{ext}", c.id))
    }
    pub(crate) fn link_enabled(&self, id: &str) -> bool {
        matches!(
            self.root
                .join("native/components")
                .join(format!("{id}.off"))
                .try_exists(),
            Ok(false)
        )
    }
    pub fn enabled(&self, id: &str) -> bool {
        if component(id).is_some() {
            self.link_enabled(id)
        } else {
            self.extension(id).is_some_and(|a| a.enabled)
        }
    }
    pub fn set_enabled(&self, id: &str, enabled: bool) -> io::Result<()> {
        if component(id).is_none() && self.extension(id).is_none() {
            return Err(invalid());
        }
        let path = self
            .root
            .join("native/components")
            .join(format!("{id}.off"));
        if enabled {
            match fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                r => r,
            }
        } else {
            fs::create_dir_all(path.parent().unwrap())?;
            fs::File::create_new(path).map(|_| ()).or_else(|e| {
                if e.kind() == io::ErrorKind::AlreadyExists {
                    Ok(())
                } else {
                    Err(e)
                }
            })
        }
    }
    /// Installers write one UTF-8 absolute executable path per component.
    pub fn find(&self, id: &str) -> Option<Installation> {
        let Some(c) = component(id) else {
            return self.extension(id);
        };
        let registered = fs::File::open(self.marker(c, "path")).ok().and_then(|f| {
            let mut s=String::new();
            f.take(131073).read_to_string(&mut s).ok()?;
            if s.len()>131072 {return None;}
            let p = PathBuf::from(s.trim_start_matches('\u{feff}').trim_end());
            if !p.is_absolute() || p.components().any(|e|matches!(e,std::path::Component::ParentDir)) || !p.file_name()?.to_str()?.eq_ignore_ascii_case(c.exe) { return None; }
            #[cfg(windows)]
            if !matches!(p.components().next(),Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(),std::path::Prefix::Disk(_))) { return None; }
            Some(p)
        }).filter(|p|p.is_file());
        let managed = registered.is_some();
        let exe = registered
            .unwrap_or_else(|| self.root.join("Programs").join(c.default_dir).join(c.exe));
        if !exe.is_file() {
            return None;
        }
        let enabled = self.enabled(id);
        let actions = if managed && enabled {
            c.actions.iter().map(|a| a.to_string()).collect()
        } else {
            vec![]
        };
        Some(Installation {
            id: id.into(),
            name: c.name.into(),
            executable: exe,
            enabled,
            actions,
        })
    }
    pub fn list(&self) -> Vec<Installation> {
        self.snapshot().apps
    }
    pub fn resolve(&self, id: &str, action: Option<&str>) -> io::Result<PathBuf> {
        let app = self.find(id).ok_or(io::ErrorKind::NotFound)?;
        if !app.enabled {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if action.is_some_and(|name| !app.actions.iter().any(|a| a == name)) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        Ok(app.executable)
    }
    pub fn can_signal(&self, from: &str, to: &str, action: &str) -> bool {
        self.enabled(from) && self.resolve(to, Some(action)).is_ok()
    }
    pub fn launch(&self, id: &str) -> io::Result<Child> {
        Command::new(self.resolve(id, None)?).spawn()
    }
    pub fn dispatch(&self, request: &Request) -> io::Result<Child> {
        if !self.enabled(request.sender.as_str()) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let _ = crate::encode_payload(request).map_err(|_| invalid())?;
        let (id, action, args) = match &request.action {
            Action::Launch { app } => return self.launch(app.as_str()),
            Action::OpenWith { app, intent, path } => {
                let exe = self.resolve(app.as_str(), Some(intent.name()))?;
                if !intent.accepts(Path::new(path)) {
                    return Err(invalid());
                }
                return start_framed(&exe, request);
            }
            Action::OpenArchive { archive } => {
                let exe = self.resolve("native.pack", Some("pack.archive.open"))?;
                if !Path::new(archive).is_file() {
                    return Err(io::ErrorKind::NotFound.into());
                }
                return start_archive(&exe, request);
            }
            Action::OpenFolder { folder } if Path::new(folder).is_dir() => {
                ("native.path", "path.folder.open", vec![folder.as_str()])
            }
            Action::ClipOpen {} => ("native.clip", "clip.history.open", vec![]),
            Action::ClipPause { paused } => (
                "native.clip",
                "clip.history.pause",
                vec![if *paused {
                    "--native-pause"
                } else {
                    "--native-resume"
                }],
            ),
            Action::CaptureSettings {} => ("native.srez", "srez.settings.open", vec!["--settings"]),
            Action::CaptureOpen {
                mode: crate::CaptureMode::Region,
            } => ("native.srez", "srez.capture.open", vec!["--native-capture"]),
            Action::HubOpen {} => ("native.hub", "hub.open", vec![]),
            Action::RunOpen {} => ("native.run", "run.open", vec![]),
            _ => return Err(io::ErrorKind::Unsupported.into()),
        };
        Command::new(self.resolve(id, Some(action))?)
            .args(args)
            .spawn()
    }
}

/// Watch the catalog without polling on a UI thread. A change includes removal and opt-out.
pub struct Subscription {
    previous: crate::manifest::Snapshot,
}
impl Subscription {
    pub fn new(catalog: &Catalog) -> Self {
        Self {
            previous: catalog.snapshot(),
        }
    }
    pub fn poll(&mut self, catalog: &Catalog) -> Option<Vec<Installation>> {
        let now = catalog.snapshot();
        if self.previous == now {
            return None;
        }
        self.previous = now;
        Some(self.previous.apps.clone())
    }
    pub fn current(&self) -> &crate::manifest::Snapshot {
        &self.previous
    }
}
pub fn request(sender: &str, action: Action) -> io::Result<Request> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nano = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let id = format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        std::process::id(),
        nano >> 48,
        (nano >> 32) & 65535,
        nano & 65535,
        serial & 0xffffffffffff
    );
    Request::new(&id, sender, action).map_err(|_| invalid())
}
pub fn activate(sender: &str, id: &str) -> io::Result<Request> {
    request(
        sender,
        Action::Launch {
            app: AppId::parse(id).map_err(|_| invalid())?,
        },
    )
}

/// Only acknowledge receipt. The archive contents are parsed in the application's worker.
pub fn acknowledge(req: &Request, mut output: impl Write) -> io::Result<()> {
    let response = Response::<()> {
        request_id: req.request_id.clone(),
        status: Status::Accepted,
        result: None,
    };
    let bytes = response.encode_payload().map_err(|_| invalid())?;
    output.write_all(&bytes)?;
    output.write_all(b"\n")?;
    output.flush()
}
pub fn start_archive(exe: &Path, request: &Request) -> io::Result<Child> {
    if !matches!(request.action, Action::OpenArchive { .. }) {
        return Err(invalid());
    }
    start_framed(exe, request)
}
fn start_framed(exe: &Path, request: &Request) -> io::Result<Child> {
    let frame = crate::encode_frame(request).map_err(|_| invalid())?;
    let mut child = Command::new(exe)
        .arg("--native-request")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        use std::io::BufRead;
        let result = (|| -> io::Result<Vec<u8>> {
            input.write_all(&frame)?;
            drop(input);
            let mut data = Vec::new();
            io::BufReader::new(output)
                .take(4097)
                .read_until(b'\n', &mut data)?;
            Ok(data)
        })();
        let _ = tx.send(result);
    });
    let start = Instant::now();
    let ok = rx
        .recv_timeout(Duration::from_secs(5))
        .ok()
        .and_then(Result::ok)
        .filter(|b| b.len() <= 4096)
        .and_then(|b| Response::<()>::decode(&b, request).ok())
        .is_some_and(|r| r.status == Status::Accepted);
    if ok {
        return Ok(child);
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(if start.elapsed() >= Duration::from_secs(5) {
        io::ErrorKind::TimedOut
    } else {
        io::ErrorKind::InvalidData
    }
    .into())
}

/// Only the component's own executable can be registered through this API.
pub fn register_self(id: &str) -> io::Result<()> {
    let catalog = Catalog::current()?;
    let c = component(id).ok_or_else(invalid)?;
    let exe = std::env::current_exe()?;
    if !exe
        .file_name()
        .and_then(|x| x.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(c.exe))
    {
        return Err(invalid());
    }
    let marker = catalog.marker(c, "path");
    let data = exe.to_str().ok_or_else(invalid)?;
    if fs::read_to_string(&marker).ok().as_deref() == Some(data) {
        return Ok(());
    }
    fs::create_dir_all(marker.parent().unwrap())?;
    let tmp = marker.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = fs::File::create_new(&tmp)?;
    let res = (|| {
        f.write_all(data.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, &marker)
    })();
    if res.is_err() {
        let _ = fs::remove_file(tmp);
    }
    res
}
