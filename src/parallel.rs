//! Bounded ZIP chunks and solid 7z blocks, joined in input order. Oversize entries stream
//! through the ordinary writer. Do not retain file handles for a whole tree.
use super::*;
use std::io::{BufReader, Cursor};
const CHUNK: u64 = 4 * 1024 * 1024;
const MAX_GROUP: usize = 64;
// sevenz reads 4 KiB at a time. Give large members read-ahead without
// retaining entire solid groups. At most one buffer per active worker.
const SOLID_READ_AHEAD: usize = 64 * 1024;
type Job = (PathBuf, String, u64);

use sevenz_rust2::{PreparedBlock, SourceReader, prepare_block};
pub(super) enum Destination<'a, 'b> {
    Zip(&'a mut ZipWriter<ZipOutput<&'b mut File>>),
    Seven(&'a mut ArchiveWriter<&'b mut File>),
}
enum Block {
    Zip(ZipArchive<Cursor<Vec<u8>>>),
    Seven(PreparedBlock),
    Empty(Vec<ArchiveEntry>),
}
// A worker only opens its current input. Do not copy all uncompressed
// inputs of a solid block into memory before feeding the encoder.
struct SolidInput {
    path: PathBuf,
    file: Option<BufReader<File>>,
    remaining: u64,
    eof: bool,
}

impl SolidInput {
    fn new(path: PathBuf, len: u64) -> Self {
        Self {
            path,
            file: None,
            remaining: len,
            eof: false,
        }
    }
}

impl Read for SolidInput {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.eof {
            return Ok(0);
        }
        let file = match &mut self.file {
            Some(file) => file,
            none => {
                let read_ahead = if self.remaining >= SOLID_READ_AHEAD as u64 {
                    SOLID_READ_AHEAD
                } else {
                    0
                };
                none.insert(BufReader::with_capacity(
                    read_ahead,
                    File::open(&self.path)?,
                ))
            }
        };
        // At the expected end, probe one byte before reporting EOF.
        // Never feed an extra byte of a growing file to the encoder.
        let limit = self.remaining.max(1).min(buf.len() as u64) as usize;
        let got = loop {
            match file.read(&mut buf[..limit]) {
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                result => break result?,
            }
        };
        if self.remaining == 0 && got == 0 {
            self.eof = true;
            self.file = None;
            return Ok(0);
        }
        if self.remaining == 0 || got == 0 {
            return Err(invalid("Исходный файл изменился"));
        }
        self.remaining -= got as u64;
        Ok(got)
    }
}

fn solid(batch: Vec<Job>) -> io::Result<(Block, u64, u64)> {
    let mut files = Vec::with_capacity(batch.len());
    let mut readers = Vec::with_capacity(batch.len());
    let count = batch.len() as u64;
    let mut total = 0;
    for (path, name, len) in batch {
        let mut entry = ArchiveEntry::new_file(&name);
        // Keep the entry in file order, but omit a substream for zero-length
        // files. The corresponding reader still probes EOF to detect growth.
        entry.has_stream = len != 0;
        files.push(entry);
        readers.push(SourceReader::new(SolidInput::new(path, len)));
        total += len;
    }
    if total == 0 {
        // A 7z folder must have at least one substream. Emit these entries
        // as ordinary no-stream files after checking they are still empty.
        for reader in &mut readers {
            if reader.read(&mut [0u8; 1])? != 0 {
                return Err(invalid("Исходный файл изменился"));
            }
        }
        return Ok((Block::Empty(files), 0, count));
    }
    let methods = std::sync::Arc::new(vec![Lzma2Options::from_level(0).into()]);
    let block = prepare_block(methods, files, readers).map_err(|error| match error {
        // Preserve the original I/O error (and message) from the lazy input.
        sevenz_rust2::Error::Io(error, _) => error,
        other => io::Error::other(other),
    })?;
    Ok((Block::Seven(block), total, count))
}
fn compress(batch: Vec<Job>) -> io::Result<(Block, u64, u64)> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut bytes = 0;
    let count = batch.len() as u64;
    let mut buffer = vec![0; 128 * 1024];
    for (path, name, len) in batch {
        let mut file = File::open(&path)?.take(len + 1);
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(compression_method(&path)),
        )
        .map_err(zip_error)?;
        let mut read = 0;
        transfer(&mut file, &mut zip, &mut buffer, &|| false, |n| read += n)?;
        if read != len {
            return Err(invalid("Исходный файл изменился"));
        }
        bytes += read;
    }
    Ok((
        Block::Zip(zip.finish_into_readable().map_err(zip_error)?),
        bytes,
        count,
    ))
}

pub(super) fn batch(
    queue: &mut Vec<(PathBuf, String)>,
    seen: &mut HashSet<String>,
    mut output: Destination<'_, '_>,
    current: &mut Progress,
    cancelled: &impl Fn() -> bool,
    progress: &mut impl FnMut(Progress),
    workers: usize,
) -> io::Result<bool> {
    if workers < 2 || queue.len() < 2 {
        return Ok(false);
    }
    let seven = matches!(output, Destination::Seven(_));
    let max_group = if seven { 128 } else { MAX_GROUP };
    let mut batches = Vec::new();
    let mut index = queue.len();
    for _ in 0..workers {
        let mut group = Vec::new();
        let mut size = 0;
        while index > 0 && group.len() < max_group.min(queue.len().div_ceil(workers)) {
            check_cancelled(cancelled)?;
            let (path, name) = &queue[index - 1];
            let meta = path.symlink_metadata()?;
            if !meta.is_file() || meta.len() > CHUNK - size {
                break;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    break;
                }
            }
            group.push((path.clone(), name.clone(), meta.len()));
            size += meta.len();
            index -= 1;
        }
        if group.is_empty() {
            break;
        }
        batches.push(group);
    }
    if batches.len() < 2 {
        return Ok(false);
    }
    for (_, name, _) in batches.iter().flatten() {
        if !seen.insert(name.to_lowercase()) {
            return Err(invalid("У выбранных файлов или папок совпадают имена"));
        }
    }
    queue.truncate(index);
    if let Destination::Zip(zip) = &mut output
        && batches
            .iter()
            .flatten()
            .all(|(path, _, _)| compression_method(path) == CompressionMethod::Stored)
    {
        // Stored members have nothing to compress in parallel. Write them in the
        // existing order without creating whole ZIP chunks only to copy them back.
        let mut buffer = vec![0; 128 * 1024];
        for group in batches {
            let count = group.len() as u64;
            let mut bytes = 0;
            for (path, name, len) in group {
                check_cancelled(cancelled)?;
                let mut file = File::open(path)?.take(len + 1);
                zip.start_file(
                    name,
                    SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
                )
                .map_err(zip_error)?;
                let mut read = 0;
                transfer(&mut file, zip, &mut buffer, cancelled, |n| read += n)?;
                if read != len {
                    return Err(invalid("Исходный файл изменился"));
                }
                bytes += read;
            }
            check_cancelled(cancelled)?;
            current.bytes += bytes;
            current.files += count;
            progress(*current);
        }
        return Ok(true);
    }
    std::thread::scope(|scope| -> io::Result<()> {
        let mut tasks = Vec::new();
        for group in batches {
            tasks.push(std::thread::Builder::new().spawn_scoped(scope, move || {
                if seven { solid(group) } else { compress(group) }
            })?);
        }
        for task in tasks {
            let (archive, bytes, count) = task
                .join()
                .map_err(|_| io::Error::other("Сбой потока сжатия"))??;
            check_cancelled(cancelled)?;
            match (&mut output, archive) {
                (Destination::Zip(zip), Block::Zip(chunk)) => {
                    zip.merge_archive(chunk).map_err(zip_error)?
                }
                (Destination::Seven(writer), Block::Seven(chunk)) => {
                    writer
                        .push_prepared_block(chunk)
                        .map_err(io::Error::other)?;
                }
                (Destination::Seven(writer), Block::Empty(files)) => {
                    for entry in files {
                        check_cancelled(cancelled)?;
                        writer
                            .push_archive_entry(entry, None::<io::Empty>)
                            .map_err(io::Error::other)?;
                    }
                }
                _ => unreachable!("single format per archive"),
            }
            current.bytes += bytes;
            current.files += count;
            progress(*current);
        }
        Ok(())
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_reader_streams_to_exact_eof_and_rejects_a_changed_size() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("input.bin");
        let mut exact = SolidInput::new(path.clone(), 8193);
        assert!(exact.file.is_none());
        assert_eq!(exact.read(&mut [])?, 0); // no open until the first actual read
        fs::write(&path, vec![23; 8193])?;
        let mut data = Vec::new();
        exact.read_to_end(&mut data)?;
        assert_eq!(data, vec![23; 8193]);
        assert!(exact.file.is_none()); // release the handle before the next entry
        assert_eq!(exact.read(&mut [0])?, 0);

        for wrong in [8192, 8194] {
            let error = SolidInput::new(path.clone(), wrong)
                .read_to_end(&mut Vec::new())
                .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidData);
        }
        Ok(())
    }

    #[test]
    fn changed_member_rejects_the_entire_prepared_block() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let a = temp.path().join("a.txt");
        let b = temp.path().join("b.txt");
        fs::write(&a, b"length stays five")?;
        fs::write(&b, b"now longer than expected")?;
        let Err(error) = solid(vec![(a, "a.txt".into(), 17), (b, "b.txt".into(), 1)]) else {
            panic!("a changed file must reject the entire block");
        };
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert_eq!(error.to_string(), "Исходный файл изменился");
        Ok(())
    }

    #[test]
    fn zero_length_sources_must_still_reach_eof() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("grown");
        fs::write(&path, [1])?;
        for mixed in [false, true] {
            let mut group = vec![(path.clone(), "expected-empty".into(), 0)];
            if mixed {
                group.push((path.clone(), "ordinary".into(), 1));
            }
            let Err(error) = solid(group) else {
                panic!("a previously empty file grew");
            };
            assert_eq!(error.kind(), ErrorKind::InvalidData);
        }
        Ok(())
    }

    #[test]
    fn ordered_empty_members_have_no_stream_and_no_phantom_block() -> io::Result<()> {
        use sevenz_rust2::{ArchiveReader, Password};
        use std::cell::Cell;

        let dir = tempfile::tempdir()?;
        // Two groups: empty entries at each end and between real streams,
        // followed by a group of only empty files. Force two workers even on CI.
        let lengths = [0usize, 3, 0, 7, 0, 0, 0, 0, 0, 0];
        let mut jobs = Vec::new();
        for (i, len) in lengths.iter().copied().enumerate() {
            let name = format!("{i:02} — Накладная 東京.xml");
            let path = dir.path().join(&name);
            fs::write(&path, vec![i as u8; len])?;
            jobs.push((path, name));
        }
        let output = dir.path().join("members.7z");
        let mut file = File::create(&output)?;
        let mut writer = ArchiveWriter::new(&mut file).map_err(io::Error::other)?;
        let mut queue = jobs.iter().rev().cloned().collect();
        let mut stats = Progress::default();
        assert!(batch(
            &mut queue,
            &mut HashSet::new(),
            Destination::Seven(&mut writer),
            &mut stats,
            &|| false,
            &mut |_| {},
            2,
        )?);
        assert!(queue.is_empty());
        assert_eq!(
            stats,
            Progress {
                files: 10,
                bytes: 10
            }
        );
        writer.finish()?;
        drop(file);
        let reader = ArchiveReader::new(File::open(&output)?, Password::empty())
            .map_err(io::Error::other)?;
        let archive = reader.archive();
        assert_eq!(archive.blocks.len(), 1);
        assert_eq!(archive.files.len(), jobs.len());
        for ((entry, (_, name)), len) in archive.files.iter().zip(&jobs).zip(lengths) {
            assert_eq!(entry.name(), name);
            assert!(!entry.is_directory());
            assert_eq!(entry.has_stream(), len != 0);
            assert_eq!(entry.size(), len as u64);
        }
        let dest = dir.path().join("out");
        assert_eq!(extract(&output, &dest, || false, |_| {})?, stats);
        for (path, name) in &jobs {
            assert_eq!(fs::read(path)?, fs::read(dest.join(name))?);
        }
        let partial = dir.path().join("partial");
        let stop = Cell::new(false);
        let error = extract(
            &output,
            &partial,
            || stop.get(),
            |event| {
                if event.files == 1 {
                    stop.set(true);
                }
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Interrupted);
        let finished: Vec<_> = fs::read_dir(partial)?.collect::<io::Result<_>>()?;
        assert_eq!(finished.len(), 1);
        let path = finished[0].path();
        assert_eq!(
            fs::read(&path)?,
            fs::read(dir.path().join(path.file_name().unwrap()))?
        );
        Ok(())
    }
}
