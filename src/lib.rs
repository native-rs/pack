//! ZIP operations shared by the Pack window and the command-line interface.

use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

use tempfile::NamedTempFile;
use zip::{CompressionMethod, ZipArchive, ZipWriter, result::ZipError, write::SimpleFileOptions};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub files: u64,
    pub bytes: u64,
}

pub fn list(archive: &Path) -> io::Result<Vec<Entry>> {
    let mut zip = open(archive)?;
    (0..zip.len())
        .map(|index| {
            let item = zip.by_index_raw(index).map_err(zip_error)?;
            Ok(Entry {
                name: item.name().map_err(zip_error)?.into_owned(),
                size: item.size(),
                is_dir: item.is_dir(),
            })
        })
        .collect()
}

/// Extract into a new directory. Each file becomes visible after it is completely
/// written and checked. A cancelled operation leaves completed files in place.
pub fn extract(
    archive: &Path,
    destination: &Path,
    cancelled: impl Fn() -> bool,
    mut progress: impl FnMut(Progress),
) -> io::Result<Progress> {
    let mut zip = open(archive)?;
    let mut paths = Vec::with_capacity(zip.len());
    let mut seen = HashSet::new();
    let mut files = HashSet::new();
    let mut directories = HashSet::new();
    for index in 0..zip.len() {
        check_cancelled(&cancelled)?;
        let item = zip.by_index_raw(index).map_err(zip_error)?;
        let name = item.name().map_err(zip_error)?;
        let relative = relative_path(&name)?;
        if item
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(invalid("Символьные ссылки в архиве не поддерживаются"));
        }
        let key = relative.to_string_lossy().to_lowercase();
        // Check both entry orders before creating any output on disk.
        for ancestor in relative.ancestors().skip(1) {
            let parent = ancestor.to_string_lossy().to_lowercase();
            if files.contains(&parent) {
                return Err(invalid("Файл в архиве используется как папка"));
            }
            directories.insert(parent);
        }
        if !item.is_dir() {
            if directories.contains(&key) {
                return Err(invalid("Папка в архиве используется как файл"));
            }
            files.insert(key.clone());
        }
        if !seen.insert(key) {
            return Err(invalid("В архиве есть совпадающие имена"));
        }
        paths.push(relative);
    }

    check_cancelled(&cancelled)?;
    fs::create_dir(destination)?;
    let mut current = Progress::default();
    let mut buffer = vec![0; 128 * 1024];
    for (index, relative) in paths.into_iter().enumerate() {
        check_cancelled(&cancelled)?;
        let mut item = zip.by_index(index).map_err(zip_error)?;
        let target = destination.join(relative);
        if item.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }

        let parent = target.parent().unwrap_or(destination);
        fs::create_dir_all(parent)?;
        let mut temporary = NamedTempFile::new_in(parent)?;
        transfer(
            &mut item,
            &mut temporary,
            &mut buffer,
            &cancelled,
            |bytes| {
                current.bytes += bytes;
                progress(current);
            },
        )?;
        temporary.as_file().flush()?;
        check_cancelled(&cancelled)?;
        temporary
            .persist_noclobber(target)
            .map_err(|error| error.error)?;
        current.files += 1;
        progress(current);
    }
    Ok(current)
}

/// Create a ZIP beside the destination and publish it once writing succeeds.
pub fn create(
    sources: &[PathBuf],
    destination: &Path,
    cancelled: impl Fn() -> bool,
    mut progress: impl FnMut(Progress),
) -> io::Result<Progress> {
    if sources.is_empty() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "Выбери файлы для архива",
        ));
    }
    if destination.symlink_metadata().is_ok() {
        return Err(io::Error::new(
            ErrorKind::AlreadyExists,
            "Архив с таким именем уже есть",
        ));
    }
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = fs::canonicalize(parent)?;
    let mut roots = HashSet::new();
    let mut queue = Vec::with_capacity(sources.len());
    for source in sources {
        check_cancelled(&cancelled)?;
        let metadata = source.symlink_metadata()?;
        let name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("У исходного пути нет подходящего имени"))?;
        validate_file_name(name)?;
        if !roots.insert(name.to_lowercase()) {
            return Err(invalid("У выбранных файлов или папок совпадают имена"));
        }
        if metadata.is_dir() && parent.starts_with(fs::canonicalize(source)?) {
            return Err(invalid("Выбери папку назначения вне исходной папки"));
        }
        queue.push((source.clone(), name.to_owned()));
    }
    queue.reverse();
    let mut temporary = NamedTempFile::new_in(parent)?;
    let mut zip = ZipWriter::new(temporary.as_file_mut());
    let mut current = Progress::default();
    let mut buffer = vec![0; 128 * 1024];
    let mut seen = HashSet::new();
    while let Some((source, entry_name)) = queue.pop() {
        check_cancelled(&cancelled)?;
        if !seen.insert(entry_name.to_lowercase()) {
            return Err(invalid("У выбранных файлов или папок совпадают имена"));
        }
        let metadata = source.symlink_metadata()?;
        if metadata.is_dir() {
            zip.add_directory(format!("{entry_name}/"), SimpleFileOptions::default())
                .map_err(zip_error)?;
            let mut children = Vec::new();
            for child in fs::read_dir(source)? {
                check_cancelled(&cancelled)?;
                let child = child?;
                let child_name = child.file_name();
                let child_name = child_name
                    .to_str()
                    .ok_or_else(|| invalid("Имя файла не поддерживается"))?;
                validate_file_name(child_name)?;
                children.push((child.path(), format!("{entry_name}/{child_name}")));
            }
            children.sort_unstable_by(|a, b| b.1.cmp(&a.1));
            queue.extend(children);
        } else if metadata.is_file() {
            let method = compression_method(&source);
            let options = SimpleFileOptions::default()
                .compression_method(method)
                .large_file(metadata.len() >= 0xFFFF_0000);
            let mut input = File::open(source)?;
            zip.start_file(entry_name, options).map_err(zip_error)?;
            transfer(&mut input, &mut zip, &mut buffer, &cancelled, |bytes| {
                current.bytes += bytes;
                progress(current);
            })?;
            current.files += 1;
            progress(current);
        } else {
            return Err(invalid("Поддерживаются только обычные файлы и папки"));
        }
    }

    zip.finish().map_err(zip_error)?.sync_all()?;
    check_cancelled(&cancelled)?;
    temporary
        .persist_noclobber(destination)
        .map_err(|error| error.error)?;
    Ok(current)
}

fn open(path: &Path) -> io::Result<ZipArchive<File>> {
    ZipArchive::new(File::open(path)?).map_err(zip_error)
}

fn transfer(
    source: &mut impl Read,
    destination: &mut impl Write,
    buffer: &mut [u8],
    cancelled: &impl Fn() -> bool,
    mut progress: impl FnMut(u64),
) -> io::Result<()> {
    loop {
        check_cancelled(cancelled)?;
        let read = source.read(buffer)?;
        if read == 0 {
            return Ok(());
        }
        destination.write_all(&buffer[..read])?;
        progress(read as u64);
    }
}

fn relative_path(name: &str) -> io::Result<PathBuf> {
    let mut path = PathBuf::new();
    for part in name.trim_end_matches(['/', '\\']).split(['/', '\\']) {
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
        ) || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|digit| {
                matches!(
                    digit,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            });
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part
                .chars()
                .any(|character| character.is_control() || "<>:\"|?*".contains(character))
            || reserved
        {
            return Err(invalid(format!("Неподдерживаемый путь в архиве: {name}")));
        }
        path.push(part);
    }
    Ok(path)
}

fn validate_file_name(name: &str) -> io::Result<()> {
    if name.contains(['/', '\\']) {
        return Err(invalid(format!("Неподдерживаемое имя файла: {name}")));
    }
    relative_path(name).map(|_| ())
}

fn compression_method(path: &Path) -> CompressionMethod {
    let extension = path
        .extension()
        .and_then(|part| part.to_str())
        .unwrap_or_default();
    if [
        "jpg", "jpeg", "png", "webp", "mp3", "mp4", "mkv", "zip", "7z", "rar", "gz", "zst",
    ]
    .iter()
    .any(|candidate| extension.eq_ignore_ascii_case(candidate))
    {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    }
}

fn check_cancelled(cancelled: &impl Fn() -> bool) -> io::Result<()> {
    if cancelled() {
        Err(io::Error::new(ErrorKind::Interrupted, "Операция отменена"))
    } else {
        Ok(())
    }
}

fn zip_error(error: ZipError) -> io::Error {
    match error {
        ZipError::Io(error) => error,
        error => invalid(error.to_string()),
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message.into())
}
