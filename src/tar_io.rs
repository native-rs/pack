//! Stream ordinary TAR and compressed TAR without invoking system programs.
//! Only entry bytes pass through here. Destination names go through Pack's preflight.
use super::*;
use flate2::{Compression, read::MultiGzDecoder, write::GzEncoder};
use std::io::{BufReader, BufWriter};

pub(super) fn walk(
    file: &mut File,
    gzip: bool,
    cancel: &impl Fn() -> bool,
    mut visit: impl FnMut(Entry, &mut dyn Read) -> io::Result<()>,
) -> io::Result<()> {
    // Plain TAR can seek past payloads. Compressed streams must remain cancellable
    // while consuming the body of even a single very large member.
    enum Source<'a> {
        Tar(BufReader<&'a mut File>),
        Gzip(Box<MultiGzDecoder<BufReader<&'a mut File>>>),
    }
    struct Guard<'a> {
        source: Source<'a>,
        cancel: &'a dyn Fn() -> bool,
        count: u64,
    }
    impl Read for Guard<'_> {
        fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
            // Interrupted is retried by read_exact, so translate outside the archive.
            if (self.cancel)() {
                return Err(io::Error::other("Операция отменена"));
            }
            let n = match &mut self.source {
                Source::Tar(t) => t.read(dst)?,
                Source::Gzip(g) => g.read(dst)?,
            };
            self.count += n as u64;
            Ok(n)
        }
    }
    impl Seek for Guard<'_> {
        fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
            match &mut self.source {
                Source::Tar(t) => {
                    if let io::SeekFrom::Current(delta) = pos {
                        let next = self
                            .count
                            .checked_add_signed(delta)
                            .ok_or_else(|| invalid("Смещение выходит за границы TAR"))?;
                        // TAR skips a member and then aligns to a 512-byte block.
                        // When this fits in the buffer, keep the already-read headers.
                        t.seek_relative(delta)?;
                        self.count = next;
                    } else {
                        self.count = t.seek(pos)?;
                    }
                    Ok(self.count)
                }
                Source::Gzip(_) => Err(ErrorKind::Unsupported.into()),
            }
        }
    }
    let input = BufReader::with_capacity(32 * 1024, file);
    let source = if gzip {
        Source::Gzip(Box::new(MultiGzDecoder::new(input)))
    } else {
        Source::Tar(input)
    };
    let mut archive = tar::Archive::new(Guard {
        source,
        cancel,
        count: 0,
    });
    let result = (|| {
        let mut min_size = 512;
        let entries = if gzip {
            archive.entries()?
        } else {
            archive.entries_with_seek()?
        };
        for item in entries {
            check_cancelled(cancel)?;
            let mut item = item?;
            min_size = item
                .raw_file_position()
                .checked_add(item.size())
                .and_then(|v| v.checked_add(512))
                .ok_or_else(|| invalid("Слишком большой файл в TAR"))?;
            let ty = item.header().entry_type();
            if !(ty.is_file() || ty.is_dir()) || (ty.is_dir() && item.size() != 0) {
                return Err(invalid("В TAR поддерживаются только обычные файлы и папки"));
            }
            let raw = item.path_bytes();
            let raw =
                std::str::from_utf8(&raw).map_err(|_| invalid("В TAR требуется имя в UTF-8"))?;
            let name = raw.trim_start_matches("./");
            if ty.is_dir() && (name == "." || name.is_empty() && raw.starts_with("./")) {
                continue;
            }
            if name.is_empty() || (!ty.is_dir() && name.ends_with(['/', '\\'])) {
                return Err(invalid("Неверное имя записи TAR"));
            }
            let record = Entry {
                name: name.to_string(),
                size: item.size(),
                is_dir: ty.is_dir(),
            };
            visit(record, &mut item)?;
        }
        // Read beyond the end marker to verify the gzip checksum, including on list().
        let mut guard = archive.into_inner();
        let mut buf = [0; 8192];
        loop {
            let n = guard.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if buf[..n].iter().any(|b| *b != 0) {
                return Err(invalid("Лишние данные после конца TAR"));
            }
        }
        if guard.count < min_size || !guard.count.is_multiple_of(512) {
            return Err(invalid("Неполный архив TAR"));
        }
        Ok(())
    })();
    check_cancelled(cancel)?;
    result
}

enum Sink<'a> {
    Tar(BufWriter<&'a mut File>),
    Gzip(Box<GzEncoder<BufWriter<&'a mut File>>>),
}
impl Write for Sink<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        match self {
            Self::Tar(w) => w.write(b),
            Self::Gzip(w) => w.write(b),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Tar(w) => w.flush(),
            Self::Gzip(w) => w.flush(),
        }
    }
}
pub(super) struct Writer<'a>(tar::Builder<Sink<'a>>);
impl<'a> Writer<'a> {
    pub fn new(out: &'a mut File, gzip: bool) -> Self {
        let buf = BufWriter::with_capacity(128 * 1024, out);
        let sink = if gzip {
            Sink::Gzip(Box::new(GzEncoder::new(buf, Compression::fast())))
        } else {
            Sink::Tar(buf)
        };
        Self(tar::Builder::new(sink))
    }
    pub fn add(&mut self, name: &str, meta: &fs::Metadata, source: impl Read) -> io::Result<()> {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(if meta.is_dir() {
            tar::EntryType::Directory
        } else {
            tar::EntryType::Regular
        });
        h.set_mode(if meta.is_dir() { 0o755 } else { 0o644 });
        h.set_mtime(
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |t| t.as_secs()),
        );
        h.set_size(if meta.is_file() { meta.len() } else { 0 });
        self.0.append_data(&mut h, name, source)
    }
    pub fn finish(self) -> io::Result<()> {
        match self.0.into_inner()? {
            Sink::Gzip(g) => g.finish()?.flush(),
            Sink::Tar(mut b) => b.flush(),
        }
    }
}

pub(super) struct Meter<'a> {
    pub input: io::Take<File>,
    pub cancelled: &'a dyn Fn() -> bool,
    pub progress: &'a mut dyn FnMut(u64),
}
impl Read for Meter<'_> {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        if (self.cancelled)() {
            return Err(io::Error::other("Операция отменена"));
        }
        let n = self.input.read(dst)?;
        if n == 0 && self.input.limit() > 0 {
            return Err(invalid("Исходный файл изменился"));
        }
        if n > 0 {
            (self.progress)(n as u64);
        }
        Ok(n)
    }
}
