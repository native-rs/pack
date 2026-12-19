//! Two small, fully decoded ZIP members can wait for disk durability concurrently.
//! Only the caller publishes, in archive order. Never publish from the worker.
use std::{
    io,
    path::PathBuf,
    sync::mpsc::{self, Receiver, SyncSender},
    thread::{self, JoinHandle},
};
use tempfile::NamedTempFile;

pub(super) struct Staged {
    pub(super) temporary: NamedTempFile,
    pub(super) target: PathBuf,
}

pub(super) fn data_sync(item: &Staged) -> io::Result<()> {
    item.temporary.as_file().sync_data()
}

type Sync = fn(&Staged) -> io::Result<()>;

fn checked(item: Staged, sync: Sync) -> io::Result<Staged> {
    sync(&item)?;
    Ok(item)
}

pub(super) struct Pair {
    send: Option<SyncSender<Staged>>,
    results: Option<Receiver<io::Result<Staged>>>,
    worker: Option<JoinHandle<()>>,
    pending: bool,
    sync: Sync,
}

impl Pair {
    pub(super) fn new(sync: Sync) -> io::Result<Self> {
        let (send, input) = mpsc::sync_channel(1);
        let (output, results) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("pack-zip-flush".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                for member in input {
                    if output.send(checked(member, sync)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            send: Some(send),
            results: Some(results),
            worker: Some(worker),
            pending: false,
            sync,
        })
    }

    pub(super) fn push(
        &mut self,
        item: Staged,
        mut publish: impl FnMut(Staged) -> io::Result<()>,
    ) -> io::Result<()> {
        if !self.pending {
            self.send
                .as_ref()
                .unwrap()
                .send(item)
                .map_err(|_| io::Error::other("ZIP disk worker stopped"))?;
            self.pending = true;
            return Ok(());
        }
        let second = checked(item, self.sync);
        // Report the earlier member's error first. The later temp is RAII-owned
        // and cannot be published if either sync or the earlier publication fails.
        self.finish(&mut publish)?;
        publish(second?)
    }

    pub(super) fn finish(
        &mut self,
        mut publish: impl FnMut(Staged) -> io::Result<()>,
    ) -> io::Result<()> {
        if !self.pending {
            return Ok(());
        }
        self.pending = false;
        let item = self
            .results
            .as_ref()
            .unwrap()
            .recv()
            .map_err(|_| io::Error::other("ZIP disk worker stopped"))??;
        publish(item)
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        // Cancellation drops any uncommitted temp, even while the worker is in
        // sync_data. Closing both channels before joining avoids send/recv deadlock.
        drop(self.send.take());
        drop(self.results.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write, path::Path};

    fn staged(root: &Path, name: &str) -> io::Result<Staged> {
        let mut temporary = NamedTempFile::new_in(root)?;
        temporary.write_all(name.as_bytes())?;
        Ok(Staged {
            temporary,
            target: root.join(name),
        })
    }
    fn injected_sync(entry: &Staged) -> io::Result<()> {
        let name = entry.target.file_name().unwrap().to_string_lossy();
        if name.starts_with("fail") {
            return Err(io::Error::other(name.into_owned()));
        }
        data_sync(entry)
    }
    fn publish(entry: Staged) -> io::Result<()> {
        entry
            .temporary
            .persist_noclobber(entry.target)
            .map(|_| ())
            .map_err(|e| e.error)
    }
    fn count(root: &Path) -> usize {
        fs::read_dir(root).unwrap().count()
    }

    #[test]
    fn first_sync_error_wins_and_neither_member_is_published() -> io::Result<()> {
        let d = tempfile::tempdir()?;
        let mut q = Pair::new(injected_sync)?;
        q.push(staged(d.path(), "fail-first")?, publish)?;
        let error = q
            .push(staged(d.path(), "fail-second")?, publish)
            .unwrap_err();
        assert_eq!(error.to_string(), "fail-first");
        drop(q);
        assert_eq!(count(d.path()), 0);
        Ok(())
    }
    #[test]
    fn failed_second_sync_keeps_only_the_successfully_published_prefix() -> io::Result<()> {
        let d = tempfile::tempdir()?;
        let mut q = Pair::new(injected_sync)?;
        q.push(staged(d.path(), "first")?, publish)?;
        assert!(!d.path().join("first").exists());
        let error = q
            .push(staged(d.path(), "fail-second")?, publish)
            .unwrap_err();
        assert_eq!(error.to_string(), "fail-second");
        drop(q);
        assert_eq!(fs::read(d.path().join("first"))?, b"first");
        assert_eq!(count(d.path()), 1);
        Ok(())
    }
    #[test]
    fn preexisting_target_is_never_replaced_and_later_temps_are_cleaned() -> io::Result<()> {
        let d = tempfile::tempdir()?;
        fs::write(d.path().join("first"), b"keep")?;
        let mut q = Pair::new(data_sync)?;
        q.push(staged(d.path(), "first")?, publish)?;
        let error = q.push(staged(d.path(), "second")?, publish).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        drop(q);
        assert_eq!(fs::read(d.path().join("first"))?, b"keep");
        assert_eq!(count(d.path()), 1);
        Ok(())
    }
    #[test]
    fn abandoning_pending_work_joins_worker_and_removes_last_temp() -> io::Result<()> {
        let d = tempfile::tempdir()?;
        let mut q = Pair::new(data_sync)?;
        q.push(staged(d.path(), "first")?, publish)?;
        drop(q);
        assert_eq!(count(d.path()), 0);
        Ok(())
    }
    #[test]
    fn odd_tail_sync_failure_creates_no_output() -> io::Result<()> {
        let d = tempfile::tempdir()?;
        let mut q = Pair::new(injected_sync)?;
        q.push(staged(d.path(), "fail-tail")?, publish)?;
        assert_eq!(q.finish(publish).unwrap_err().to_string(), "fail-tail");
        drop(q);
        assert_eq!(count(d.path()), 0);
        Ok(())
    }
}
