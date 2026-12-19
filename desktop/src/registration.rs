//! Remove only this installation's discovery record. Never touch the user's .off preference.
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FileDispositionInfo, SetFileInformationByHandle,
};

pub(super) fn unregister_self() -> io::Result<()> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .filter(|root| root.is_absolute())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let owner = std::env::current_exe()?;
    remove_if_owned(&root.join("native/components/native.pack.path"), &owner)
}

fn remove_if_owned(marker: &Path, owner: &Path) -> io::Result<()> {
    // Use the same handle to read and delete. Never unlink a path after closing it:
    // another installer could have replaced the record in between.
    let mut file = match OpenOptions::new()
        .access_mode(0x8000_0000 | 0x0001_0000) // GENERIC_READ | DELETE
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(marker)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || meta.len() > 131_072 {
        return Ok(());
    }
    let mut actual = Vec::new();
    (&mut file).take(131_073).read_to_end(&mut actual)?;
    let Some(owner) = owner.to_str() else {
        return Ok(());
    };
    if actual != owner.as_bytes() {
        return Ok(());
    }
    let info = FILE_DISPOSITION_INFO {
        DeleteFile: true.into(),
    };
    // SAFETY: the live file handle has DELETE access, and info is the documented buffer.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
