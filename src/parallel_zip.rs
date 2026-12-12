//! Independent deflate streams, joined in input order. Oversize entries stream
//! through the ordinary writer. Do not retain file handles for a whole tree.
use super::*;
use std::io::Cursor;
const CHUNK: u64 = 4 * 1024 * 1024;
const MAX_GROUP: usize = 64;
type Job = (PathBuf, String, u64);

fn compress(batch: Vec<Job>) -> io::Result<(ZipArchive<Cursor<Vec<u8>>>, u64, u64)> {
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
    Ok((zip.finish_into_readable().map_err(zip_error)?, bytes, count))
}

pub(super) fn batch(
    queue: &mut Vec<(PathBuf, String)>,
    seen: &mut HashSet<String>,
    zip: &mut ZipWriter<&mut File>,
    current: &mut Progress,
    cancelled: &impl Fn() -> bool,
    progress: &mut impl FnMut(Progress),
    workers: usize,
) -> io::Result<bool> {
    if workers < 2 || queue.len() < 2 {
        return Ok(false);
    }
    let mut batches = Vec::new();
    let mut index = queue.len();
    for _ in 0..workers {
        let mut group = Vec::new();
        let mut size = 0;
        while index > 0 && group.len() < MAX_GROUP.min(queue.len().div_ceil(workers)) {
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
    std::thread::scope(|scope| -> io::Result<()> {
        let mut tasks = Vec::new();
        for group in batches {
            tasks.push(std::thread::Builder::new().spawn_scoped(scope, move || compress(group))?);
        }
        for task in tasks {
            let (archive, bytes, count) = task
                .join()
                .map_err(|_| io::Error::other("Сбой потока сжатия"))??;
            check_cancelled(cancelled)?;
            zip.merge_archive(archive).map_err(zip_error)?;
            current.bytes += bytes;
            current.files += count;
            progress(*current);
        }
        Ok(())
    })?;
    Ok(true)
}
