use std::{
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    Optical,
    Memory,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Drive {
    pub letter: char,
    pub root: PathBuf,
    pub kind: DriveKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VolumeSpace {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub free_bytes: u64,
}

impl VolumeSpace {
    /// Fullness in the capacity visible to the current account, including disk quotas.
    pub fn used_fraction(self) -> f32 {
        if self.total_bytes == 0 {
            return 0.0;
        }
        let used = self.total_bytes.saturating_sub(self.available_bytes);
        (used as f64 / self.total_bytes as f64) as f32
    }
}

/// Enumerate drive letters. Capacity is read separately because network and removable I/O can block.
pub fn windows_drives() -> io::Result<Vec<Drive>> {
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut drives = Vec::new();
    for offset in 0..26 {
        if mask & (1 << offset) == 0 {
            continue;
        }
        let letter = char::from(b'A' + offset);
        let wide = [letter as u16, b':' as u16, b'\\' as u16, 0];
        let kind = match unsafe { GetDriveTypeW(wide.as_ptr()) } {
            2 => DriveKind::Removable,
            3 => DriveKind::Fixed,
            4 => DriveKind::Network,
            5 => DriveKind::Optical,
            6 => DriveKind::Memory,
            _ => DriveKind::Unknown,
        };
        drives.push(Drive {
            letter,
            root: PathBuf::from(format!("{letter}:\\")),
            kind,
        });
    }
    Ok(drives)
}

pub fn volume_space(directory: &Path) -> io::Result<VolumeSpace> {
    if directory.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty volume path",
        ));
    }
    let mut path: Vec<u16> = directory.as_os_str().encode_wide().collect();
    if path.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "volume path contains NUL",
        ));
    }
    path.push(0);
    let (mut available_bytes, mut total_bytes, mut free_bytes) = (0, 0, 0);
    let read = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut available_bytes,
            &mut total_bytes,
            &mut free_bytes,
        )
    };
    if read == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(VolumeSpace {
        total_bytes,
        available_bytes,
        free_bytes,
    })
}
