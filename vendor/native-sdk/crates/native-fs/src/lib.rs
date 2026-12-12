//! Filesystem primitives shared by Path and Flow.

use std::{
    borrow::Cow,
    cmp::Ordering,
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    time::SystemTime,
};

#[cfg(windows)]
mod volume;
#[cfg(windows)]
pub use volume::{Drive, DriveKind, VolumeSpace, volume_space, windows_drives};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    File,
    Directory,
    Link,
    Other,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: OsString,
    pub kind: Kind,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub hidden: bool,
    directory: bool,
    cloud_only: bool,
}

impl Entry {
    pub fn display_name(&self) -> Cow<'_, str> {
        self.name.to_string_lossy()
    }
    pub fn is_dir(&self) -> bool {
        self.directory
    }
    pub fn is_cloud_placeholder(&self) -> bool {
        self.cloud_only
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ListingError {
    #[error("directory scan cancelled")]
    Cancelled,
    #[error("directory scan failed")]
    Io(#[from] io::Error),
}

/// Run on a worker. Cancellation is cooperative between OS requests and callbacks.
pub fn scan(
    directory: &Path,
    batch_size: usize,
    cancelled: impl Fn() -> bool,
    mut emit: impl FnMut(Vec<Entry>),
) -> Result<usize, ListingError> {
    if cancelled() {
        return Err(ListingError::Cancelled);
    }
    let batch_size = batch_size.clamp(1, 4096);
    let mut batch = Vec::with_capacity(batch_size);
    let mut total = 0;
    for entry in fs::read_dir(directory)? {
        if cancelled() {
            return Err(ListingError::Cancelled);
        }
        let entry = entry?;
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        let kind = if metadata.is_symlink() {
            Kind::Link
        } else if metadata.is_dir() {
            Kind::Directory
        } else if metadata.is_file() {
            Kind::File
        } else {
            Kind::Other
        };
        let name = entry.file_name();
        let directory = directory_flag(&metadata);
        batch.push(Entry {
            hidden: hidden(&metadata, &name),
            name,
            kind,
            size: (kind == Kind::File).then_some(metadata.len()),
            modified: metadata.modified().ok(),
            directory,
            cloud_only: cloud_flag(&metadata),
        });
        total += 1;
        if batch.len() == batch_size {
            emit(std::mem::replace(
                &mut batch,
                Vec::with_capacity(batch_size),
            ));
        }
    }
    if cancelled() {
        return Err(ListingError::Cancelled);
    }
    if !batch.is_empty() {
        emit(batch);
    }
    Ok(total)
}

#[cfg(windows)]
fn directory_flag(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY
        != 0
}

#[cfg(not(windows))]
fn directory_flag(metadata: &fs::Metadata) -> bool {
    metadata.is_dir()
}

#[cfg(windows)]
fn cloud_flag(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    };
    metadata.file_attributes()
        & (FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
            | FILE_ATTRIBUTE_RECALL_ON_OPEN)
        != 0
}

#[cfg(not(windows))]
fn cloud_flag(_: &fs::Metadata) -> bool {
    false
}

#[cfg(windows)]
fn hidden(metadata: &fs::Metadata, _: &std::ffi::OsStr) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN != 0
}

#[cfg(not(windows))]
fn hidden(_: &fs::Metadata, name: &std::ffi::OsStr) -> bool {
    name.as_encoded_bytes().starts_with(b".")
}

/// Directories first, then a case-folded numeric name comparison with an exact tie-breaker.
pub fn sort_by_name(entries: &mut [Entry]) {
    #[derive(Eq, PartialEq)]
    struct Key(bool, String, OsString);

    impl Ord for Key {
        fn cmp(&self, other: &Self) -> Ordering {
            self.0
                .cmp(&other.0)
                .then_with(|| natural_order(self.1.as_bytes(), other.1.as_bytes()))
                .then_with(|| self.2.cmp(&other.2))
        }
    }

    impl PartialOrd for Key {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            Some(self.cmp(other))
        }
    }

    entries.sort_by_cached_key(|entry| {
        Key(
            !entry.is_dir(),
            entry.display_name().to_lowercase(),
            entry.name.clone(),
        )
    });
}

/// A prepared filter for the current directory. Ordinary text matches a name substring.
pub struct NameFilter {
    text: String,
    extensions: Vec<String>,
    ignored: Vec<String>,
    wildcard: bool,
    show_hidden: bool,
}

impl NameFilter {
    pub fn new(query: &str, show_hidden: bool) -> Self {
        let mut words = Vec::new();
        let mut extensions = Vec::new();
        let mut ignored = Vec::new();
        let query = query.to_lowercase();
        for word in query.split_whitespace() {
            let directive = word
                .strip_prefix("-ext:")
                .map(|list| (list, &mut ignored))
                .or_else(|| {
                    word.strip_prefix("ext:")
                        .map(|list| (list, &mut extensions))
                });
            if let Some((list, output)) = directive.filter(|(list, _)| !list.is_empty()) {
                output.extend(
                    list.split([',', ';'])
                        .map(|ext| ext.trim_start_matches(['.', '*']))
                        .filter(|ext| !ext.is_empty())
                        .map(str::to_owned),
                );
            } else {
                words.push(word);
            }
        }
        let text = words.join(" ");
        Self {
            wildcard: text.contains(['*', '?']),
            text,
            extensions,
            ignored,
            show_hidden,
        }
    }

    pub fn accepts(&self, entry: &Entry) -> bool {
        if entry.hidden && !self.show_hidden {
            return false;
        }
        if !self.extensions.is_empty() || !self.ignored.is_empty() {
            let extension = Path::new(&entry.name)
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            if self.ignored.contains(&extension)
                || (!self.extensions.is_empty() && !self.extensions.contains(&extension))
            {
                return false;
            }
        }
        if self.text.is_empty() {
            return true;
        }
        let name = entry.display_name().to_lowercase();
        if self.wildcard {
            wildcard(&self.text, &name)
        } else {
            name.contains(&self.text)
        }
    }
}

fn wildcard(pattern: &str, name: &str) -> bool {
    let mut pattern = pattern.chars().peekable();
    let mut name = name.chars().peekable();
    let mut retry = None;
    while let Some(&next) = name.peek() {
        match pattern.peek() {
            Some('*') => {
                pattern.next();
                retry = Some((pattern.clone(), name.clone()));
            }
            Some(&expected) if expected == '?' || expected == next => {
                pattern.next();
                name.next();
            }
            _ => {
                let Some((after_star, next_start)) = retry.as_mut() else {
                    return false;
                };
                next_start.next();
                name = next_start.clone();
                pattern = after_star.clone();
            }
        }
    }
    pattern.all(|symbol| symbol == '*')
}

fn natural_order(mut a: &[u8], mut b: &[u8]) -> Ordering {
    while let (Some(x), Some(y)) = (a.first(), b.first()) {
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let (left, rest_a) = digits(a);
            let (right, rest_b) = digits(b);
            let order = left.len().cmp(&right.len()).then_with(|| left.cmp(right));
            if order != Ordering::Equal {
                return order;
            }
            (a, b) = (rest_a, rest_b);
        } else {
            let order = x.cmp(y);
            if order != Ordering::Equal {
                return order;
            }
            (a, b) = (&a[1..], &b[1..]);
        }
    }
    a.len().cmp(&b.len())
}

fn digits(text: &[u8]) -> (&[u8], &[u8]) {
    let end = text
        .iter()
        .position(|byte| !byte.is_ascii_digit())
        .unwrap_or(text.len());
    let (run, rest) = text.split_at(end);
    let significant = run.iter().position(|&b| b != b'0').unwrap_or(run.len());
    (&run[significant..], rest)
}

/// Copies file bytes through a temporary file beside the destination.
/// A successful copy leaves the source in place and preserves an existing destination.
pub fn copy_file(
    source: &Path,
    destination: &Path,
    cancelled: impl Fn() -> bool,
    mut progress: impl FnMut(u64),
) -> io::Result<u64> {
    check_cancel(&cancelled)?;
    if destination.symlink_metadata().is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination exists",
        ));
    }
    let mut input = File::open(source)?;
    let before = input.metadata()?;
    if !before.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a file",
        ));
    }
    let directory = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::Builder::new()
        .prefix(".native-copy-")
        .tempfile_in(directory)?;
    let mut buffer = [0; 64 * 1024];
    let mut count = 0;
    loop {
        check_cancel(&cancelled)?;
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        temp.write_all(&buffer[..n])?;
        count += n as u64;
        progress(count);
    }
    let after = input.metadata()?;
    if before.len() != count
        || before.modified().ok() != after.modified().ok()
        || count != after.len()
    {
        return Err(io::Error::other("source changed during copy"));
    }
    temp.as_file().sync_all()?;
    check_cancel(&cancelled)?;
    temp.persist_noclobber(destination)
        .map_err(|error| error.error)?;
    Ok(count)
}

fn check_cancel(cancelled: &impl Fn() -> bool) -> io::Result<()> {
    if cancelled() {
        Err(io::Error::new(io::ErrorKind::Interrupted, "copy cancelled"))
    } else {
        Ok(())
    }
}

/// Renames within a volume without replacing another entry.
#[cfg(windows)]
pub fn rename_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    fn extended(path: &Path) -> io::Result<Vec<u16>> {
        if path.as_os_str().is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty path"));
        }
        let absolute = std::path::absolute(path)?;
        let mut wide: Vec<_> = absolute.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path contains NUL",
            ));
        }
        const SLASH: u16 = b'\\' as u16;
        const QUESTION: u16 = b'?' as u16;
        if wide.starts_with(&[SLASH, SLASH, QUESTION, SLASH]) {
            wide.push(0);
            return Ok(wide);
        }
        let mut full: Vec<_> = r"\\?\".encode_utf16().collect();
        if wide.starts_with(&[SLASH, SLASH]) {
            full.extend("UNC\\".encode_utf16());
            full.extend_from_slice(&wide[2..]);
        } else {
            full.extend(wide);
        }
        full.push(0);
        Ok(full)
    }

    let source = extended(source)?;
    let destination = extended(destination)?;
    let success = unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 0) };
    if success == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
