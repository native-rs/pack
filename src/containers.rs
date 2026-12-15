//! Adapt 7z and RAR to Pack's existing preflight and no-clobber writer.
//! Neither decoder receives a destination path.
use super::*;
use sevenz_rust2::{ArchiveEntry, ArchiveReader, Password};
use std::io::Cursor;
use std::sync::mpsc::{self, SyncSender};
const MEMORY: u64 = 256 * 1024 * 1024;
fn seven(file: &mut File) -> io::Result<ArchiveReader<&mut File>> {
    let mut reader =
        ArchiveReader::new_with_memory_limit(file, Password::empty(), (MEMORY / 1024) as usize)
            .map_err(|error| {
                if matches!(&error, sevenz_rust2::Error::UnsupportedCompressionMethod(method) if method == "AES256_SHA256") {
                    io::Error::new(ErrorKind::Unsupported, "Архив 7z защищён паролем. Pack пока не поддерживает такие архивы.")
                } else {
                    io::Error::other(error)
                }
            })?;
    reader.set_thread_count(1);
    Ok(reader)
}
fn entry(a: &ArchiveEntry) -> io::Result<Entry> {
    let attr = a.windows_attributes();
    if a.is_anti_item() || attr & 0x400 != 0 || (attr >> 16) & 0xf000 == 0xa000 {
        return Err(invalid("Ссылки и записи удаления не поддерживаются"));
    }
    Ok(Entry {
        name: a.name().to_owned(),
        size: a.size(),
        is_dir: a.is_directory(),
    })
}
fn rar_options() -> rars::ArchiveReadOptions<'static> {
    rars::ArchiveReadOptions::new()
        .with_max_header_bytes(64 * 1024 * 1024)
        .with_max_header_count(1_000_000)
        .with_max_reader_workspace_bytes(MEMORY)
        .with_rar50_dictionary_size_limit(MEMORY)
        .with_rar50_buffered_decode_limit(MEMORY)
}
fn rar(file: &File) -> io::Result<rars::Archive> {
    rars::ArchiveReader::read_reader_with_options(file.try_clone()?, rar_options())
        .map_err(io::Error::other)
}
fn rar_entry(m: &rars::ArchiveMemberMeta) -> io::Result<Entry> {
    if m.is_redirection
        || m.is_encrypted
        || m.is_split_before
        || m.is_split_after
        || m.file_attr & 0xf000 == 0xa000
    {
        return Err(invalid(
            "Ссылки, зашифрованные и многотомные RAR не поддерживаются",
        ));
    }
    let name = std::str::from_utf8(&m.name)
        .map_err(|_| invalid("Не удалось прочитать имя в RAR"))?
        .to_owned();
    Ok(Entry {
        name,
        size: m.unpacked_size,
        is_dir: m.is_directory,
    })
}
pub(super) fn visit(
    file: &mut File,
    fmt: Format,
    cancelled: &impl Fn() -> bool,
    mut visit: impl FnMut(Entry) -> io::Result<()>,
) -> io::Result<()> {
    if fmt == Format::Rar {
        for member in rar(file)?.members() {
            check_cancelled(cancelled)?;
            visit(rar_entry(&member.meta)?)?;
        }
    } else {
        let reader = seven(file)?;
        let archive = reader.archive();
        // Sevenz visits the streams in block order, then directories and empty files.
        for empty in [false, true] {
            for (index, f) in archive.files.iter().enumerate() {
                check_cancelled(cancelled)?;
                if archive.is_file_encrypted(index) {
                    return Err(invalid("Зашифрованные 7z не поддерживаются"));
                }
                if archive.stream_map.file_block_index[index].is_none() == empty {
                    visit(entry(f)?)?
                }
            }
        }
    }
    Ok(())
}

pub(super) fn decode(
    file: &mut File,
    fmt: Format,
    cancelled: &impl Fn() -> bool,
    mut consume: impl FnMut(&mut dyn Read, Option<Entry>) -> io::Result<()>,
) -> io::Result<()> {
    if fmt == Format::Seven {
        let mut reader = seven(file)?;
        let mut failure = None;
        let result = reader.for_each_entries(|raw, input| {
            let item = entry(raw)?;
            if let Err(e) = consume(input, Some(item)) {
                failure = Some(e);
                return Err(io::Error::other("Операция остановлена").into());
            }
            Ok(true)
        });
        if let Some(e) = failure {
            return Err(e);
        }
        return result.map_err(io::Error::other);
    }
    // rars pushes bytes through Write. A bounded pipe lets the normal Read
    // path check sizes and cancellation without buffering an entire member.
    let archive = rar(file)?;
    std::thread::scope(|scope| {
        let (send, recv) = mpsc::sync_channel::<(Entry, Pipe)>(0);
        let worker = scope.spawn(move || -> io::Result<()> {
            let mut last: Option<SyncSender<Vec<u8>>> = None;
            let finish = |tx: Option<SyncSender<Vec<u8>>>| -> io::Result<()> {
                if let Some(tx) = tx {
                    tx.send(Vec::new()).map_err(|_| closed())?;
                }
                Ok(())
            };
            archive
                .extract_with_control(rar_options(), |m| {
                    finish(last.take())?;
                    let entry = rar_entry(&m.meta)?;
                    let dir = entry.is_dir;
                    let (tx, rx) = mpsc::sync_channel(2);
                    send.send((entry, Pipe(rx, Cursor::default())))
                        .map_err(|_| closed())?;
                    if dir {
                        return Ok(rars::ExtractionDecision::Extract(Box::new(io::sink())));
                    }
                    last = Some(tx.clone());
                    Ok(rars::ExtractionDecision::Extract(Box::new(Producer(tx))))
                })
                .map_err(io::Error::other)?;
            finish(last)
        });
        let result = (|| -> io::Result<()> {
            for (item, mut stream) in recv {
                check_cancelled(cancelled)?;
                consume(&mut stream, Some(item))?;
            }
            Ok(())
        })();
        let done = worker
            .join()
            .map_err(|_| invalid("Ошибка декодирования RAR"))?;
        if result
            .as_ref()
            .is_err_and(|e| e.kind() != ErrorKind::UnexpectedEof)
        {
            return result;
        }
        done.and(result)
    })
}
fn closed() -> io::Error {
    io::Error::from(ErrorKind::BrokenPipe)
}
struct Producer(SyncSender<Vec<u8>>);
impl Write for Producer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = buf.len().min(128 * 1024);
        if n > 0 {
            self.0.send(buf[..n].to_vec()).map_err(|_| closed())?;
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
struct Pipe(mpsc::Receiver<Vec<u8>>, Cursor<Vec<u8>>);
impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let n = self.1.read(buf)?;
        if n > 0 {
            return Ok(n);
        }
        self.1 = Cursor::new(
            self.0
                .recv()
                .map_err(|_| io::Error::from(ErrorKind::UnexpectedEof))?,
        );
        self.1.read(buf)
    }
}
