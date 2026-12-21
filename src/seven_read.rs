//! Decode the blocks of a 7z archive on several threads.
//! A block is decoded by one thread. The threads split Pack's dictionary limit, so together
//! they stay within what one block was allowed before.
use super::*;
use sevenz_rust2::{Archive, BlockDecoder, Password};
use std::io::SeekFrom;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

/// A cursor of its own over a file shared between threads.
struct At<'a> {
    file: &'a File,
    at: u64,
}
impl Read for At<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(unix)]
        let read = std::os::unix::fs::FileExt::read_at(self.file, buf, self.at)?;
        #[cfg(windows)]
        let read = std::os::windows::fs::FileExt::seek_read(self.file, buf, self.at)?;
        self.at += read as u64;
        Ok(read)
    }
}
impl Seek for At<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
            SeekFrom::End(by) => self.file.metadata()?.len().checked_add_signed(by),
        };
        self.at = at.ok_or_else(|| invalid("Повреждённый архив 7z"))?;
        Ok(self.at)
    }
}

struct Run<'a, F> {
    file: &'a File,
    archive: &'a Archive,
    stopped: &'a AtomicBool,
    each: &'a F,
}
impl<F: Fn(&mut [u8], usize, Entry, &mut dyn Read) -> io::Result<()>> Run<'_, F> {
    /// Decodes one block whose first entry is planned at `start`. `false` when `defer` is
    /// set and the block needs more than `memory` bytes: nothing of it was written yet.
    fn block(
        &self,
        index: usize,
        start: usize,
        memory: u64,
        defer: bool,
        buffer: &mut [u8],
    ) -> io::Result<bool> {
        let mut position = start;
        let mut failure = None;
        let mut source = At {
            file: self.file,
            at: 0,
        };
        let password = Password::empty();
        let result = BlockDecoder::new_with_memory_limit(
            1,
            (memory / 1024) as usize,
            index,
            self.archive,
            &password,
            &mut source,
        )
        .for_each_entries(&mut |raw, input| {
            let outcome = check_cancelled(&|| self.stopped.load(Ordering::Relaxed))
                .and_then(|()| containers::entry(raw))
                .and_then(|item| (self.each)(buffer, position, item, input));
            position += 1;
            outcome.map(|()| true).map_err(|error| {
                failure = Some(error);
                io::Error::other("Операция остановлена").into()
            })
        });
        if let Some(error) = failure {
            return Err(error);
        }
        match result {
            Ok(_) => Ok(true),
            Err(sevenz_rust2::Error::MaxMemLimited { .. }) if defer && position == start => {
                Ok(false)
            }
            Err(error) => Err(io::Error::other(error)),
        }
    }
}

/// Calls `each` once per entry with a scratch buffer, the entry's position in the order of
/// `containers::visit`, and its data. Entries of different blocks arrive concurrently.
/// Setting `stopped` cancels; a failure sets it. Returns the number of entries.
pub(super) fn decode(
    file: &File,
    workers: usize,
    stopped: &AtomicBool,
    each: &(impl Fn(&mut [u8], usize, Entry, &mut dyn Read) -> io::Result<()> + Sync),
) -> io::Result<usize> {
    let mut handle = file.try_clone()?;
    let reader = containers::seven(&mut handle)?;
    let archive = reader.archive();
    let map = &archive.stream_map;
    let mut streams = 0;
    let rank: Vec<usize> = map
        .file_block_index
        .iter()
        .map(|block| {
            let before = streams;
            streams += usize::from(block.is_some());
            before
        })
        .collect();
    let starts: Vec<usize> = map
        .block_first_file_index
        .iter()
        .map(|&first| rank.get(first).copied().unwrap_or(streams))
        .collect();
    let workers = workers.clamp(1, starts.len().max(1));
    let run = Run {
        file,
        archive,
        stopped,
        each,
    };
    let next = AtomicUsize::new(0);
    let failure = Mutex::new(None);
    let deferred = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let mut buffer = vec![0; 128 * 1024];
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= starts.len() || stopped.load(Ordering::Relaxed) {
                        break;
                    }
                    let memory = containers::MEMORY / workers as u64;
                    match run.block(index, starts[index], memory, true, &mut buffer) {
                        Ok(true) => {}
                        Ok(false) => deferred.lock().unwrap().push(index),
                        Err(error) => {
                            // The first failure is the cause; later ones only see `stopped`.
                            let mut failure = failure.lock().unwrap();
                            failure.get_or_insert(error);
                            stopped.store(true, Ordering::Relaxed);
                            break;
                        }
                    }
                }
            });
        }
    });
    if let Some(error) = failure.into_inner().unwrap() {
        return Err(error);
    }
    check_cancelled(&|| stopped.load(Ordering::Relaxed))?;
    let mut buffer = vec![0; 128 * 1024];
    // A dictionary over a worker's share gets the whole limit, one block at a time.
    for index in deferred.into_inner().unwrap() {
        run.block(index, starts[index], containers::MEMORY, false, &mut buffer)?;
    }
    let mut position = streams;
    for (raw, block) in archive.files.iter().zip(&map.file_block_index) {
        if block.is_none() {
            check_cancelled(&|| stopped.load(Ordering::Relaxed))?;
            each(&mut [], position, containers::entry(raw)?, &mut io::empty())?;
            position += 1;
        }
    }
    Ok(position)
}
