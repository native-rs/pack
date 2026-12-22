//! Archive operations shared by the Pack window and the command-line interface.
mod containers;
mod seven_read;
mod seven_write;
mod tar_io;
mod zip_input;
mod zip_output;
use sevenz_rust2::{ArchiveEntry, ArchiveWriter, encoder_options::Lzma2Options};
use zip_output::ZipOutput;
mod parallel;
use std::io::Seek;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Zip,
    Tar,
    TarGz,
    Seven,
    Rar,
}
impl Format {
    pub fn from_path(p: &Path) -> Option<Self> {
        let name = p.file_name()?.to_str()?.to_ascii_lowercase();
        [
            (".tar.gz", Self::TarGz),
            (".tgz", Self::TarGz),
            (".tar", Self::Tar),
            (".zip", Self::Zip),
            (".7z", Self::Seven),
            (".rar", Self::Rar),
        ]
        .into_iter()
        .find(|(ext, _)| name.len() > ext.len() && name.ends_with(ext))
        .map(|(_, format)| format)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Zip => "ZIP",
            Self::Seven => "7z",
            Self::Rar => "RAR",
            Self::Tar => "TAR",
            Self::TarGz => "TAR.GZ",
        }
    }
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Zip => ".zip",
            Self::Seven => ".7z",
            Self::Rar => ".rar",
            Self::Tar => ".tar",
            Self::TarGz => ".tar.gz",
        }
    }
}

use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
    time::Duration,
};

use tempfile::NamedTempFile;
use zip::{CompressionMethod, ZipArchive, ZipWriter, result::ZipError, write::SimpleFileOptions};
use zip_input::ZipInput;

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
    list_with_cancel(archive, || false)
}

pub fn list_with_cancel(archive: &Path, cancelled: impl Fn() -> bool) -> io::Result<Vec<Entry>> {
    inspect(archive, cancelled).map(|listing| listing.entries)
}

/// A ZIP may have readable names even when Pack cannot open its encrypted contents.
pub struct Listing {
    pub entries: Vec<Entry>,
    pub encrypted_zip: bool,
}

pub fn inspect(archive: &Path, cancelled: impl Fn() -> bool) -> io::Result<Listing> {
    check_cancelled(&cancelled)?;
    if let Some(fmt @ (Format::Seven | Format::Rar)) = Format::from_path(archive) {
        let mut entries = Vec::new();
        containers::visit(&mut File::open(archive)?, fmt, &cancelled, |e| {
            entries.push(e);
            Ok(())
        })?;
        return Ok(Listing {
            entries,
            encrypted_zip: false,
        });
    }
    if let Some(fmt @ (Format::Tar | Format::TarGz)) = Format::from_path(archive) {
        let mut entries = Vec::new();
        tar_io::walk(
            &mut File::open(archive)?,
            fmt == Format::TarGz,
            &cancelled,
            |entry, _| {
                entries.push(entry);
                Ok(())
            },
        )?;
        return Ok(Listing {
            entries,
            encrypted_zip: false,
        });
    }
    let mut zip = open(archive)?;
    let mut encrypted_zip = false;
    let entries = (0..zip.len())
        .map(|index| {
            check_cancelled(&cancelled)?;
            let item = zip.by_index_raw(index).map_err(zip_error)?;
            encrypted_zip |= item.encrypted();
            Ok(Entry {
                name: item.name().map_err(zip_error)?.into_owned(),
                size: item.size(),
                is_dir: item.is_dir(),
            })
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(Listing {
        entries,
        encrypted_zip,
    })
}

/// Extract into a new directory. Each file becomes visible after it is completely
/// written and checked. A cancelled operation leaves completed files in place.
pub fn extract(
    archive: &Path,
    destination: &Path,
    cancelled: impl Fn() -> bool,
    progress: impl FnMut(Progress),
) -> io::Result<Progress> {
    unpack(archive, destination, false, cancelled, progress, free_space).map(|(stats, _)| stats)
}

/// Phase events for presenters that need the current archive's real size and the actual
/// output folder, even when cancellation or an error interrupts the transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractStage {
    Prepared { bytes: u64, files: u64 },
    Destination(PathBuf),
}

/// The desktop command may select a new sibling. Explicit CLI paths always stay exact.
pub fn extract_beside(
    archive: &Path,
    cancelled: impl Fn() -> bool,
    progress: impl FnMut(Progress),
) -> io::Result<(Progress, PathBuf)> {
    extract_beside_observed(archive, cancelled, progress, |_| {})
}

/// Observe preparation and the actual folder without changing no-clobber semantics.
pub fn extract_beside_observed(
    archive: &Path,
    cancelled: impl Fn() -> bool,
    progress: impl FnMut(Progress),
    stage: impl FnMut(ExtractStage),
) -> io::Result<(Progress, PathBuf)> {
    let base = if Format::from_path(archive) == Some(Format::TarGz)
        && archive
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("gz"))
    {
        archive.with_extension("")
    } else {
        archive.to_path_buf()
    };
    let stem = base
        .file_stem()
        .ok_or_else(|| invalid("У архива нет имени"))?;
    unpack_observed(
        archive,
        &archive.with_file_name(stem),
        true,
        cancelled,
        progress,
        free_space,
        stage,
    )
}

fn unpack(
    archive: &Path,
    destination: &Path,
    allow_suffix: bool,
    cancelled: impl Fn() -> bool,
    progress: impl FnMut(Progress),
    available: impl FnOnce(&Path) -> Option<u64>,
) -> io::Result<(Progress, PathBuf)> {
    unpack_observed(
        archive,
        destination,
        allow_suffix,
        cancelled,
        progress,
        available,
        |_| {},
    )
}

fn unpack_observed(
    archive: &Path,
    destination: &Path,
    allow_suffix: bool,
    cancelled: impl Fn() -> bool,
    mut progress: impl FnMut(Progress),
    available: impl FnOnce(&Path) -> Option<u64>,
    mut stage: impl FnMut(ExtractStage),
) -> io::Result<(Progress, PathBuf)> {
    check_cancelled(&cancelled)?;
    let mut input = File::open(archive)?;
    let fmt = Format::from_path(archive).unwrap_or(Format::Zip);
    let mut zip = if fmt == Format::Zip {
        Some(ZipArchive::new(input.try_clone()?).map_err(zip_error)?)
    } else {
        None
    };
    let mut required = 0u64;
    let mut paths = Vec::new();
    {
        let mut seen = HashSet::new();
        let mut files = HashSet::new();
        let mut directories = HashSet::new();
        let mut plan = |entry: Entry| -> io::Result<()> {
            let relative = relative_path(&entry.name)?;
            let key = relative.to_string_lossy().to_lowercase();
            for ancestor in relative.ancestors().skip(1) {
                let parent = ancestor.to_string_lossy().to_lowercase();
                if files.contains(&parent) {
                    return Err(invalid("Файл в архиве используется как папка"));
                }
                directories.insert(parent);
            }
            if !entry.is_dir {
                if directories.contains(&key) {
                    return Err(invalid("Папка в архиве используется как файл"));
                }
                required = required
                    .checked_add(entry.size)
                    .ok_or_else(|| invalid("Общий размер файлов превышает допустимый"))?;
                files.insert(key.clone());
            }
            if !seen.insert(key) {
                return Err(invalid("В архиве есть совпадающие имена"));
            }
            paths.push((relative, entry.is_dir, entry.size));
            Ok(())
        };
        if let Some(zip) = zip.as_mut() {
            for index in 0..zip.len() {
                check_cancelled(&cancelled)?;
                let item = zip.by_index_raw(index).map_err(zip_error)?;
                if item.encrypted() {
                    return Err(io::Error::new(
                        ErrorKind::Unsupported,
                        "Архив ZIP защищён паролем. Pack пока не поддерживает распаковку таких архивов.",
                    ));
                }
                if item
                    .unix_mode()
                    .is_some_and(|mode| mode & 0o170000 == 0o120000)
                {
                    return Err(invalid("Символьные ссылки в архиве не поддерживаются"));
                }
                plan(Entry {
                    name: item.name().map_err(zip_error)?.into_owned(),
                    size: item.size(),
                    is_dir: item.is_dir(),
                })?;
            }
        } else if matches!(fmt, Format::Rar | Format::Seven) {
            containers::visit(&mut input, fmt, &cancelled, plan)?;
        } else {
            tar_io::walk(&mut input, fmt == Format::TarGz, &cancelled, |entry, _| {
                plan(entry)
            })?;
        }
    }

    check_cancelled(&cancelled)?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if available(parent).is_some_and(|bytes| bytes < required) {
        return Err(io::Error::new(
            ErrorKind::StorageFull,
            "Недостаточно места для распаковки. Освободи место на диске",
        ));
    }
    stage(ExtractStage::Prepared {
        bytes: required,
        files: paths.iter().filter(|(_, dir, _)| !dir).count() as u64,
    });
    let destination = reserve_folder(destination, allow_suffix, &cancelled)?;
    stage(ExtractStage::Destination(destination.clone()));
    let mut current = Progress::default();
    if fmt == Format::Seven {
        let stopped = AtomicBool::new(false);
        // Written bytes, or a finished file. The worker then waits for the reply, so that a
        // cancellation requested from `progress` stops it before the next member.
        let (send, receive) = mpsc::channel::<Result<u64, SyncSender<()>>>();
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
        let entries = std::thread::scope(|scope| {
            let (input, paths, destination, stopped) = (&input, &paths, &destination, &stopped);
            let decoder = scope.spawn(move || {
                seven_read::decode(input, workers, stopped, &|buffer, position, entry, item| {
                    let planned = paths
                        .get(position)
                        .ok_or_else(|| invalid("Архив изменился"))?;
                    let file = write_member(
                        destination,
                        planned,
                        Some(entry),
                        item,
                        buffer,
                        &|| stopped.load(Ordering::Relaxed),
                        |bytes| _ = send.send(Ok(bytes)),
                    )?;
                    if file {
                        let (reply, handled) = mpsc::sync_channel(1);
                        if send.send(Err(reply)).is_ok() {
                            _ = handled.recv();
                        }
                    }
                    Ok(())
                })
            });
            loop {
                let reply = match receive.recv_timeout(Duration::from_millis(50)) {
                    Ok(Ok(bytes)) => {
                        current.bytes += bytes;
                        None
                    }
                    Ok(Err(reply)) => {
                        current.files += 1;
                        Some(reply)
                    }
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                progress(current);
                if cancelled() {
                    stopped.store(true, Ordering::Relaxed);
                }
                if let Some(reply) = reply {
                    _ = reply.send(());
                }
            }
            decoder
                .join()
                .map_err(|_| invalid("Ошибка декодирования 7z"))?
        })?;
        if entries != paths.len() {
            return Err(invalid("Архив изменился"));
        }
        return Ok((current, destination));
    }
    let mut buffer = vec![0; 128 * 1024];
    let mut paths = paths.into_iter();
    let mut write_entry = |item: &mut dyn Read, entry: Option<Entry>| -> io::Result<()> {
        check_cancelled(&cancelled)?;
        let planned = paths.next().ok_or_else(|| invalid("Архив изменился"))?;
        let file = write_member(
            &destination,
            &planned,
            entry,
            item,
            &mut buffer,
            &cancelled,
            |bytes| {
                current.bytes += bytes;
                progress(current);
            },
        )?;
        if file {
            current.files += 1;
            progress(current);
        }
        Ok(())
    };
    if let Some(mut zip) = zip.take() {
        for i in 0..zip.len() {
            let mut item = zip.by_index(i).map_err(zip_error)?;
            write_entry(&mut item, None)?;
        }
    } else if fmt == Format::Rar {
        input.rewind()?;
        containers::decode(&mut input, &cancelled, &mut write_entry)?;
    } else {
        input.rewind()?;
        tar_io::walk(&mut input, fmt == Format::TarGz, &cancelled, |e, reader| {
            write_entry(reader, Some(e))
        })?;
    }
    if paths.len() != 0 {
        return Err(invalid("Архив изменился"));
    }
    Ok((current, destination))
}

/// Writes one planned member under `destination` without replacing anything.
/// Returns whether it was a file.
fn write_member(
    destination: &Path,
    (relative, dir, size): &(PathBuf, bool, u64),
    entry: Option<Entry>,
    item: &mut dyn Read,
    buffer: &mut [u8],
    cancelled: &impl Fn() -> bool,
    mut progress: impl FnMut(u64),
) -> io::Result<bool> {
    if let Some(entry) = entry
        && (entry.is_dir != *dir || entry.size != *size || relative_path(&entry.name)? != *relative)
    {
        return Err(invalid("Архив изменился"));
    }
    let target = destination.join(relative);
    if *dir {
        fs::create_dir_all(&target)?;
        return Ok(false);
    }
    let parent = target.parent().unwrap_or(destination);
    fs::create_dir_all(parent)?;
    let mut temporary = NamedTempFile::new_in(parent)?;
    let mut written = 0;
    transfer(
        &mut item.take(size.saturating_add(1)),
        &mut temporary,
        buffer,
        cancelled,
        |bytes| {
            written += bytes;
            progress(bytes);
        },
    )?;
    if written != *size {
        return Err(invalid("Размер извлечённого файла не совпадает с архивом"));
    }
    publish_member(temporary, &target, cancelled, File::sync_data)?;
    Ok(true)
}

// Match the data-flush contract of released Pack 0.3.5. Atomic publication alone
// does not force file bytes to storage. This is not a directory or archive transaction.
fn publish_member(
    temporary: NamedTempFile,
    target: &Path,
    cancelled: &impl Fn() -> bool,
    sync: impl FnOnce(&File) -> io::Result<()>,
) -> io::Result<()> {
    check_cancelled(cancelled)?;
    sync(temporary.as_file())?;
    check_cancelled(cancelled)?;
    temporary
        .persist_noclobber(target)
        .map_err(|error| error.error)?;
    Ok(())
}

// Claim the folder with a single filesystem operation. Never reuse an existing folder.
fn reserve_folder(
    base: &Path,
    allow_suffix: bool,
    cancelled: &impl Fn() -> bool,
) -> io::Result<PathBuf> {
    let name = base.file_name().ok_or_else(|| invalid("Нет имени папки"))?;
    let mut path = base.to_owned();
    for index in 2u64.. {
        check_cancelled(cancelled)?;
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if allow_suffix && error.kind() == ErrorKind::AlreadyExists => {
                let mut candidate = name.to_owned();
                candidate.push(format!(" ({index})"));
                path = base.with_file_name(candidate);
            }
            Err(error) => return Err(error),
        }
    }
    Err(invalid("Не удалось подобрать имя папки"))
}

// A missing estimate must not block network drives. Writes remain fallible.
#[cfg(windows)]
fn free_space(parent: &Path) -> Option<u64> {
    let mut path = parent.canonicalize().ok()?;
    path.push("");
    native_fs::volume_space(&path)
        .ok()
        .map(|space| space.available_bytes)
}

#[cfg(not(windows))]
fn free_space(_: &Path) -> Option<u64> {
    None
}

/// Create an archive beside the destination and publish it once writing succeeds.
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
    let mut current = Progress::default();
    {
        enum Output<'a> {
            Zip(Box<ZipWriter<ZipOutput<&'a mut File>>>),
            Tar(tar_io::Writer<'a>),
            Seven(Box<ArchiveWriter<&'a mut File>>),
        }
        let mut writer = match Format::from_path(destination).unwrap_or(Format::Zip) {
            Format::Zip => Output::Zip(Box::new(ZipWriter::new(ZipOutput::new(
                temporary.as_file_mut(),
            )?))),
            Format::Rar => return Err(invalid("RAR доступен только для чтения")),
            Format::Seven => {
                let mut seven =
                    ArchiveWriter::new(temporary.as_file_mut()).map_err(io::Error::other)?;
                seven.set_content_methods(vec![Lzma2Options::from_level(1).into()]);
                Output::Seven(Box::new(seven))
            }
            fmt => Output::Tar(tar_io::Writer::new(
                temporary.as_file_mut(),
                fmt == Format::TarGz,
            )),
        };

        let mut buffer = vec![0; 128 * 1024];
        let mut seen = HashSet::new();
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
        // Folders go to the archive while the tree is walked. ZIP and 7z files wait in
        // `files`, so a run of small ones is not cut short by every folder between them.
        let mut files = Vec::new();
        while let Some((source, entry_name)) = queue.pop() {
            check_cancelled(&cancelled)?;
            if !seen.insert(entry_name.to_lowercase()) {
                return Err(invalid("У выбранных файлов или папок совпадают имена"));
            }
            let metadata = source.symlink_metadata()?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 {
                    return Err(invalid(
                        "Ссылки и точки повторной обработки не поддерживаются",
                    ));
                }
            }
            if metadata.is_dir() {
                match &mut writer {
                    Output::Zip(zip) => {
                        zip.add_directory(format!("{entry_name}/"), SimpleFileOptions::default())
                            .map_err(zip_error)?;
                    }
                    Output::Seven(seven) => {
                        seven
                            .push_archive_entry(
                                ArchiveEntry::new_directory(&entry_name),
                                None::<io::Empty>,
                            )
                            .map_err(io::Error::other)?;
                    }
                    Output::Tar(tar) => tar.add(&entry_name, &metadata, io::empty())?,
                }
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
            } else if !metadata.is_file() {
                return Err(invalid("Поддерживаются только обычные файлы и папки"));
            } else if let Output::Tar(tar) = &mut writer {
                let reader = tar_io::Meter {
                    input: File::open(source)?.take(metadata.len()),
                    cancelled: &cancelled,
                    progress: &mut |bytes| {
                        current.bytes += bytes;
                        progress(current);
                    },
                };
                let result = tar.add(&entry_name, &metadata, reader);
                check_cancelled(&cancelled)?;
                result?;
                current.files += 1;
                progress(current);
            } else {
                files.push((source, entry_name));
            }
        }
        files.reverse();
        let mut queue = files;
        while !queue.is_empty() {
            let output = match &mut writer {
                Output::Zip(zip) => parallel::Destination::Zip(zip),
                Output::Seven(seven) => parallel::Destination::Seven(seven),
                Output::Tar(_) => unreachable!("TAR members are written during the walk"),
            };
            if parallel::batch(
                &mut queue,
                output,
                &mut current,
                &cancelled,
                &mut progress,
                workers,
            )? {
                continue;
            }
            let (source, entry_name) = queue.pop().unwrap();
            check_cancelled(&cancelled)?;
            let metadata = source.symlink_metadata()?;
            if !metadata.is_file() {
                return Err(invalid("Исходный файл изменился"));
            }
            let mut report = |bytes| {
                current.bytes += bytes;
                progress(current);
            };
            match &mut writer {
                Output::Zip(zip) => {
                    let mut input = File::open(&source)?;
                    let method = if seven_write::packed(&mut input, metadata.len(), false)? {
                        CompressionMethod::Stored
                    } else {
                        compression_method(&source)
                    };
                    let options = SimpleFileOptions::default()
                        .compression_method(method)
                        .large_file(metadata.len() >= 0xFFFF_0000);
                    zip.start_file(entry_name, options).map_err(zip_error)?;
                    transfer(&mut input, zip, &mut buffer, &cancelled, &mut report)?;
                }
                Output::Seven(seven) => {
                    let length = metadata.len();
                    let mut file = File::open(&source)?;
                    let options = if compression_method(&source) == CompressionMethod::Stored
                        || seven_write::packed(&mut file, length, true)?
                    {
                        Some(sevenz_rust2::EncoderMethod::COPY.into())
                    } else {
                        seven_write::options(length, workers).map(Into::into)
                    };
                    let changed = options.is_some();
                    if let Some(options) = options {
                        seven.set_content_methods(vec![options]);
                    }
                    let reader = tar_io::Meter {
                        input: file.take(length),
                        cancelled: &cancelled,
                        progress: &mut report,
                    };
                    let result = seven
                        .push_archive_entry(ArchiveEntry::new_file(&entry_name), Some(reader))
                        .map(|entry| entry.size());
                    if changed {
                        seven.set_content_methods(vec![Lzma2Options::from_level(1).into()]);
                    }
                    check_cancelled(&cancelled)?;
                    if result.map_err(io::Error::other)? != length {
                        return Err(invalid("Исходный файл изменился"));
                    }
                }
                Output::Tar(_) => unreachable!("TAR members are written during the walk"),
            }
            current.files += 1;
            progress(current);
        }

        match writer {
            Output::Zip(zip) => {
                // A buffered write error must abort before sync and publication.
                zip.finish().map_err(zip_error)?.flush()?;
            }
            Output::Seven(seven) => {
                seven.finish()?;
            }
            Output::Tar(tar) => tar.finish()?,
        }
    }
    temporary.as_file().sync_all()?;
    check_cancelled(&cancelled)?;
    temporary
        .persist_noclobber(destination)
        .map_err(|error| error.error)?;
    Ok(current)
}

fn open(path: &Path) -> io::Result<ZipArchive<ZipInput<File>>> {
    ZipArchive::new(ZipInput::new(File::open(path)?)?).map_err(zip_error)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_sync_failure_and_cancellation_during_sync_do_not_publish() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("entry");
        let failed = publish_member(
            NamedTempFile::new_in(&dir)?,
            &target,
            &|| false,
            |_| Err(ErrorKind::StorageFull.into()),
        );
        assert_eq!(failed.unwrap_err().kind(), ErrorKind::StorageFull);
        assert_eq!(fs::read_dir(&dir)?.count(), 0);

        let cancelled = std::cell::Cell::new(false);
        let stopped = publish_member(
            NamedTempFile::new_in(&dir)?,
            &target,
            &|| cancelled.get(),
            |_| {
                cancelled.set(true);
                Ok(())
            },
        );
        assert_eq!(stopped.unwrap_err().kind(), ErrorKind::Interrupted);
        assert_eq!(fs::read_dir(&dir)?.count(), 0);
        Ok(())
    }

    #[test]
    fn checks_total_space_before_creating_the_destination() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("файлы");
        fs::create_dir(&source)?;
        fs::write(source.join("a"), [1; 16])?;
        fs::write(source.join("b"), [2; 16])?;
        let archive = temp.path().join("test.zip");
        create(&[source], &archive, || false, |_| {})?;
        let dest = temp.path().join("new");
        let run = |bytes| unpack(&archive, &dest, false, || false, |_| {}, |_| Some(bytes));
        assert_eq!(run(31).unwrap_err().kind(), ErrorKind::StorageFull);
        assert!(!dest.exists());
        assert_eq!(run(32)?.0.bytes, 32);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn reads_available_space_on_the_windows_test_volume() {
        assert!(free_space(&std::env::temp_dir()).is_some_and(|n| n > 0));
    }

    #[test]
    fn a_failed_write_never_reports_an_unfinished_block() {
        struct FullDisk;
        impl Write for FullDisk {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(ErrorKind::StorageFull.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut bytes = 0;
        let result = transfer(
            &mut &b"test"[..],
            &mut FullDisk,
            &mut [0; 8],
            &|| false,
            |n| bytes += n,
        );
        assert_eq!(result.unwrap_err().kind(), ErrorKind::StorageFull);
        assert_eq!(bytes, 0);
    }
}
