//! Typed Flow client. Do not retry a submission on a lost acknowledgement.
use crate::{Action, Request, Response, Status, runtime::Catalog};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Progress {
    pub operation_id: String,
    pub state: String,
    pub bytes: u64,
    pub total: u64,
    pub completed: usize,
    pub skipped: usize,
}
impl Progress {
    pub fn finished(&self) -> bool {
        matches!(self.state.as_str(), "done" | "cancelled" | "failed")
    }
}

pub fn directory() -> io::Result<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?);
    if !base.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(base.join("native/Flow"))
}

/// A local progress snapshot without a new process or access to the user's file names.
pub fn progress(id: &str) -> io::Result<Progress> {
    if !crate::is_id(id) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = directory()?.join("status").join(format!("{id}.json"));
    let p: Progress = serde_json::from_reader(std::fs::File::open(path)?.take(8192))?;
    if p.operation_id != id {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(p)
}

pub fn call(c: &Catalog, req: &Request) -> io::Result<Response<Progress>> {
    let (name, id) = match &req.action {
        Action::TransferSubmit { operation_id, .. } => ("flow.transfer.submit", operation_id),
        Action::TransferStatus { operation_id } => ("flow.transfer.get_status", operation_id),
        Action::TransferCancel { operation_id } => ("flow.transfer.cancel", operation_id),
        _ => return Err(io::ErrorKind::Unsupported.into()),
    };
    if !c.enabled(req.sender.as_str()) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let exe = c.resolve("native.flow", Some(name))?;
    let frame = crate::encode_frame(req).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut child = Command::new(exe)
        .arg("--native-request")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let io_result = (|| -> io::Result<Vec<u8>> {
            input.write_all(&frame)?;
            drop(input);
            let mut buf = vec![];
            io::BufReader::new(output)
                .take(8193)
                .read_until(b'\n', &mut buf)?;
            Ok(buf)
        })();
        let _ = tx.send(io_result);
    });
    // The receiver may be the long-lived GUI. Never kill it or replay a request.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    let data = rx
        .recv_timeout(Duration::from_secs(6))
        .map_err(|_| io::ErrorKind::TimedOut)??;
    decode(req, id, &data)
}
fn decode(req: &Request, id: &str, data: &[u8]) -> io::Result<Response<Progress>> {
    if data.len() > 8192 || data.last() != Some(&b'\n') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let r = Response::<Progress>::decode(data, req).map_err(|_| io::ErrorKind::InvalidData)?;
    if matches!(r.status, Status::Ok | Status::Accepted)
        && r.result.as_ref().is_none_or(|p| p.operation_id != id)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_both_ids_and_frame_end() {
        let id = "11111111-2222-3333-4444-555555555555";
        let req = crate::runtime::request(
            "native.path",
            Action::TransferStatus {
                operation_id: id.into(),
            },
        )
        .unwrap();
        let mut bytes = Response {
            request_id: req.request_id.clone(),
            status: Status::Ok,
            result: Some(Progress {
                operation_id: id.into(),
                state: "done".into(),
                bytes: 2,
                total: 2,
                completed: 1,
                skipped: 0,
            }),
        }
        .encode_payload()
        .unwrap();
        assert!(decode(&req, id, &bytes).is_err());
        bytes.push(b'\n');
        assert!(decode(&req, id, &bytes).unwrap().result.unwrap().finished());
        assert!(decode(&req, "wrong", &bytes).is_err());
        assert!(progress("../not-an-id").is_err());
    }
}
