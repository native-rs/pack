//! Versioned local service contracts.

pub mod core;
pub mod flow;
pub mod manifest;
pub mod runtime;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, Read};

pub const MAX_FRAME: usize = 256 * 1024;
pub const PROTOCOL: Version = Version { major: 1, minor: 2 };

#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize)]
#[serde(transparent)]
pub struct AppId(String);

impl AppId {
    pub fn parse(value: &str) -> Result<Self, Error> {
        let name = value.strip_prefix("native.").ok_or(Error::Identity)?;
        if name.len() > 48
            || !name.starts_with(|c: char| c.is_ascii_lowercase())
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(Error::Identity);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for AppId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Self::parse(&id).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid application identity")]
    Identity,
    #[error("invalid request identifier")]
    RequestId,
    #[error("unsupported Bridge protocol")]
    UnsupportedProtocol,
    #[error("unknown Bridge action")]
    UnknownAction,
    #[error("unsupported Bridge action version")]
    ActionVersion,
    #[error("invalid action arguments")]
    Arguments,
    #[error("invalid frame size")]
    FrameSize,
    #[error("invalid Bridge JSON")]
    Json(#[from] serde_json::Error),
    #[error("Bridge stream I/O failed")]
    Io(#[from] io::Error),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    Region,
    Annotate,
    Record,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Ready,
    Busy,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferMode {
    Copy,
    Move,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    Ask,
    Skip,
    KeepBoth,
    Replace,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", content = "arguments", deny_unknown_fields)]
pub enum Action {
    #[serde(rename = "bridge.hello")]
    Hello {},
    #[serde(rename = "flow.transfer.cancel")]
    TransferCancel { operation_id: String },
    #[serde(rename = "shift.open")]
    ShiftOpen {},
    #[serde(rename = "ctrl.open")]
    CtrlOpen {},
    #[serde(rename = "run.open")]
    RunOpen {},
    #[serde(rename = "hub.open")]
    HubOpen {},
    #[serde(rename = "srez.settings.open")]
    CaptureSettings {},
    #[serde(rename = "clip.history.open")]
    ClipOpen {},
    #[serde(rename = "bridge.launch")]
    Launch { app: AppId },
    #[serde(rename = "bridge.providers")]
    Providers { intent: manifest::Intent },
    #[serde(rename = "bridge.open_with")]
    OpenWith {
        app: AppId,
        intent: manifest::Intent,
        path: String,
    },
    #[serde(rename = "bridge.catalog")]
    Catalog {},
    #[serde(rename = "app.activate")]
    Activate {},
    #[serde(rename = "app.update_readiness")]
    UpdateReadiness {},
    #[serde(rename = "srez.capture.open")]
    CaptureOpen { mode: CaptureMode },
    #[serde(rename = "clip.history.pause")]
    ClipPause { paused: bool },
    #[serde(rename = "path.folder.open")]
    OpenFolder { folder: String },
    #[serde(rename = "pack.archive.open")]
    OpenArchive { archive: String },
    #[serde(rename = "flow.transfer.submit")]
    TransferSubmit {
        operation_id: String,
        mode: TransferMode,
        sources: Vec<String>,
        destination: String,
        conflict: ConflictPolicy,
    },
    #[serde(rename = "flow.transfer.get_status")]
    TransferStatus { operation_id: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub protocol: Version,
    pub request_id: String,
    pub sender: AppId,
    pub action: Action,
}

#[derive(Serialize, Deserialize)]
struct WireRequest {
    protocol: Version,
    request_id: String,
    sender: AppId,
    action_version: u16,
    action: String,
    arguments: Value,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    Accepted,
    Unsupported,
    Unavailable,
    Denied,
    InvalidArguments,
    Busy,
    TimedOut,
    Conflict,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Response<T> {
    pub request_id: String,
    pub status: Status,
    pub result: Option<T>,
}

impl Request {
    pub fn new(request_id: &str, sender: &str, action: Action) -> Result<Self, Error> {
        let request = Self {
            protocol: PROTOCOL,
            request_id: request_id.into(),
            sender: AppId::parse(sender)?,
            action,
        };
        request.validate()?;
        Ok(request)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.is_empty() || bytes.len() > MAX_FRAME {
            return Err(Error::FrameSize);
        }
        let wire: WireRequest = serde_json::from_slice(bytes)?;
        if wire.protocol.major != PROTOCOL.major {
            return Err(Error::UnsupportedProtocol);
        }
        if wire.action_version != 1 {
            return Err(Error::ActionVersion);
        }
        if !matches!(
            wire.action.as_str(),
            "bridge.hello"
                | "flow.transfer.cancel"
                | "shift.open"
                | "ctrl.open"
                | "run.open"
                | "hub.open"
                | "srez.settings.open"
                | "clip.history.open"
                | "bridge.launch"
                | "bridge.catalog"
                | "bridge.providers"
                | "bridge.open_with"
                | "app.activate"
                | "app.update_readiness"
                | "srez.capture.open"
                | "clip.history.pause"
                | "path.folder.open"
                | "pack.archive.open"
                | "flow.transfer.submit"
                | "flow.transfer.get_status"
        ) {
            return Err(Error::UnknownAction);
        }
        let request = Self {
            protocol: wire.protocol,
            request_id: wire.request_id,
            sender: wire.sender,
            action: serde_json::from_value(serde_json::json!({
                "action": wire.action, "arguments": wire.arguments
            }))
            .map_err(|_| Error::Arguments)?,
        };
        request.validate()?;
        Ok(request)
    }

    fn validate(&self) -> Result<(), Error> {
        if self.protocol.major != PROTOCOL.major {
            return Err(Error::UnsupportedProtocol);
        }
        if !is_id(&self.request_id) {
            return Err(Error::RequestId);
        }
        match &self.action {
            Action::OpenWith { path, .. } if !file_path(path) => Err(Error::Arguments),
            Action::OpenFolder { folder } if !file_path(folder) => Err(Error::Arguments),
            Action::OpenArchive { archive } if !file_path(archive) || !archive_name(archive) => {
                Err(Error::Arguments)
            }
            Action::TransferSubmit {
                operation_id,
                sources,
                destination,
                ..
            } if !is_id(operation_id)
                || !(1..=4096).contains(&sources.len())
                || !file_path(destination)
                || sources.iter().any(|source| !file_path(source)) =>
            {
                Err(Error::Arguments)
            }
            Action::TransferCancel { operation_id } | Action::TransferStatus { operation_id }
                if !is_id(operation_id) =>
            {
                Err(Error::Arguments)
            }
            _ => Ok(()),
        }
    }
}

/// JSON only. Use with transports such as Bridge that supply their own length header.
pub fn encode_payload(request: &Request) -> Result<Vec<u8>, Error> {
    request.validate()?;
    let action = serde_json::to_value(&request.action)?;
    let payload = serde_json::to_vec(&serde_json::json!({
        "protocol": request.protocol,
        "request_id": request.request_id,
        "sender": request.sender,
        "action_version": 1,
        "action": action["action"],
        "arguments": action["arguments"]
    }))?;
    if payload.len() > MAX_FRAME {
        return Err(Error::FrameSize);
    }
    Ok(payload)
}

/// A complete stream frame, including the little-endian length exactly once.
pub fn encode_frame(request: &Request) -> Result<Vec<u8>, Error> {
    let payload = encode_payload(request)?;
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend((payload.len() as u32).to_le_bytes());
    frame.extend(payload);
    Ok(frame)
}

pub fn read_frame(stream: &mut impl Read) -> Result<Request, Error> {
    let mut header = [0; 4];
    stream.read_exact(&mut header)?;
    let length = u32::from_le_bytes(header) as usize;
    if !(1..=MAX_FRAME).contains(&length) {
        return Err(Error::FrameSize);
    }
    let mut payload = vec![0; length];
    stream.read_exact(&mut payload)?;
    Request::decode(&payload)
}

impl<T: Serialize> Response<T> {
    /// JSON payload for Bridge. Correlation is mandatory even for error responses.
    pub fn encode_payload(&self) -> Result<Vec<u8>, Error> {
        if !is_id(&self.request_id) {
            return Err(Error::RequestId);
        }
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() > MAX_FRAME {
            return Err(Error::FrameSize);
        }
        Ok(bytes)
    }
}

impl<T: serde::de::DeserializeOwned> Response<T> {
    pub fn decode(bytes: &[u8], request: &Request) -> Result<Self, Error> {
        if bytes.is_empty() || bytes.len() > MAX_FRAME {
            return Err(Error::FrameSize);
        }
        let response: Self = serde_json::from_slice(bytes)?;
        if !is_id(&response.request_id) || response.request_id != request.request_id {
            return Err(Error::RequestId);
        }
        Ok(response)
    }
}

fn is_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

/// Supported names for Pack handoff. A gzip stream alone is not a TAR archive.
pub fn archive_name(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    [".zip", ".tar", ".tar.gz", ".tgz", ".7z", ".rar"]
        .iter()
        .any(|suffix| {
            name.len() > suffix.len()
                && name
                    .get(name.len() - suffix.len()..)
                    .is_some_and(|s| s.eq_ignore_ascii_case(suffix))
        })
}

fn file_path(path: &str) -> bool {
    if path.len() > 132_000
        || path.encode_utf16().count() > 32_767
        || path.chars().any(char::is_control)
    {
        return false;
    }
    let path = path.replace('/', "\\");
    let (path, unc) = if let Some(extended) = path.strip_prefix(r"\\?\") {
        if extended
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("UNC\\"))
        {
            (&extended[4..], true)
        } else {
            (extended, false)
        }
    } else if let Some(network) = path.strip_prefix(r"\\") {
        (network, true)
    } else {
        (path.as_str(), false)
    };
    if path.contains(['*', '?']) {
        return false;
    }
    if unc {
        let mut parts = path.split('\\');
        return matches!((parts.next(), parts.next()), (Some(host), Some(share)) if !matches!(host, "" | "." | "..") && !matches!(share, "" | "." | ".."))
            && !path.contains(':');
    }
    matches!(path.as_bytes(), [drive, b':', b'\\', rest @ ..] if drive.is_ascii_alphabetic() && !rest.contains(&b':'))
}
