//! Explicit, per-user Explorer action. Never changes the default application or UserChoice.
use std::{
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA,
        ERROR_PATH_NOT_FOUND, ERROR_UNSUPPORTED_TYPE, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0,
        WIN32_ERROR,
    },
    Storage::FileSystem::DELETE,
    System::{
        Registry::*,
        Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
    UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify},
};

const EXTENSIONS: [&str; 5] = [".zip", ".7z", ".rar", ".tar", ".tgz"];
const VERB: &str = "native-rs.pack.Open";
const LABEL: &str = "Открыть в Pack";
const OWNER: &str = "NativePackOwner";

fn path(extension: &str) -> String {
    format!(r"Software\Classes\SystemFileAssociations\{extension}\shell\{VERB}")
}

fn local_app() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    if !exe
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("Pack.exe"))
        || !matches!(exe.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
        || exe.to_str().is_none_or(|s| s.contains('"'))
    {
        return Err(io::Error::other(
            "Интеграция доступна для установленного Pack.",
        ));
    }
    Ok(exe)
}

fn fields(exe: &Path) -> (&str, String) {
    // local_app validated UTF-8 before a registration can be modified.
    let owner = exe.to_str().expect("valid Pack.exe path");
    (owner, format!("\"{owner}\" \"%1\""))
}

fn wide(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text)
        .encode_wide()
        .chain([0])
        .collect()
}

fn check(code: WIN32_ERROR) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    fn open(root: HKEY, path: &str) -> io::Result<Option<Self>> {
        let path = wide(path);
        let mut h = null_mut();
        let code = unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ, &mut h) };
        if code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
            return Ok(None);
        }
        check(code)?;
        Ok(Some(Self(h)))
    }

    fn create(root: HKEY, path: &str) -> io::Result<Self> {
        let path = wide(path);
        let mut h = null_mut();
        let mut disposition = 0;
        check(unsafe {
            RegCreateKeyExW(
                root,
                path.as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                null(),
                &mut h,
                &mut disposition,
            )
        })?;
        let key = Self(h);
        if disposition != REG_CREATED_NEW_KEY {
            return Err(io::Error::from_raw_os_error(ERROR_ALREADY_EXISTS as i32));
        }
        Ok(key)
    }

    fn count(&self) -> io::Result<(u32, u32)> {
        let (mut child, mut values) = (0, 0);
        check(unsafe {
            RegQueryInfoKeyW(
                self.0,
                null_mut(),
                null_mut(),
                null(),
                &mut child,
                null_mut(),
                null_mut(),
                &mut values,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        })?;
        Ok((child, values))
    }

    fn value_is(&self, name: &str, expected: &str) -> io::Result<bool> {
        let name = wide(name);
        let data = wide(expected);
        let mut actual = vec![0u16; data.len()];
        let mut size = (actual.len() * 2) as u32;
        // Only compare literal REG_SZ values, never expanded commands.
        let code = unsafe {
            RegGetValueW(
                self.0,
                null(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                actual.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if code == 0 {
            Ok(size == (data.len() * 2) as u32 && data == actual)
        } else if code == ERROR_FILE_NOT_FOUND
            || code == ERROR_MORE_DATA
            || code == ERROR_UNSUPPORTED_TYPE
        {
            Ok(false)
        } else {
            check(code)?;
            unreachable!()
        }
    }

    fn set(&self, name: &str, data: &str) -> io::Result<()> {
        let name = wide(name);
        let data = wide(data);
        check(unsafe {
            RegSetValueExW(
                self.0,
                name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Existing {
    Missing,
    Owned,
    Foreign,
}

fn state(ext: &str, exe: &Path) -> io::Result<Existing> {
    let (owner, cmd) = fields(exe);
    let Some(key) = Key::open(HKEY_CURRENT_USER, &path(ext))? else {
        return Ok(Existing::Missing);
    };
    if !key.value_is(OWNER, owner)? || !key.value_is("", LABEL)? || key.count()? != (1, 2) {
        return Ok(Existing::Foreign);
    }
    let Some(sub) = Key::open(key.0, "command")? else {
        return Ok(Existing::Foreign);
    };
    Ok(if sub.count()? == (0, 1) && sub.value_is("", &cmd)? {
        Existing::Owned
    } else {
        Existing::Foreign
    })
}

fn check_installed(exe: &Path) -> io::Result<()> {
    use native_contracts::runtime::Catalog;
    let c = Catalog::current()?;
    if !c.find("native.pack").is_some_and(|i| i.executable == exe) {
        return Err(io::Error::other(
            "Сначала установите Pack обычным установщиком.",
        ));
    }
    Ok(())
}

pub(super) fn enabled() -> io::Result<bool> {
    let exe = local_app()?;
    check_installed(&exe)?;
    for ext in EXTENSIONS {
        if state(ext, &exe)? == Existing::Owned {
            return Ok(true);
        }
    }
    Ok(false)
}

fn delete(ext: &str) -> io::Result<()> {
    let full = path(ext);
    let (parent, name) = full.rsplit_once('\\').expect("known registry parent");
    let parent = wide(parent);
    let name = wide(name);
    let mut h = null_mut();
    let code = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            parent.as_ptr(),
            0,
            KEY_READ | KEY_WRITE | DELETE,
            &mut h,
        )
    };
    if code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
        return Ok(());
    }
    check(code)?;
    let parent = Key(h);
    let code = unsafe { RegDeleteTreeW(parent.0, name.as_ptr()) };
    if code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
        Ok(())
    } else {
        check(code)
    }
}

struct WriteGuard(HANDLE);
impl WriteGuard {
    fn lock() -> io::Result<Self> {
        let name = wide(r"Local\native-rs.pack.OpenMenu.Write");
        let h = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        match unsafe { WaitForSingleObject(h, 0) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(h)),
            _ => {
                unsafe { CloseHandle(h) };
                Err(io::Error::other(
                    "Другая копия Pack уже меняет меню. Повторите ещё раз.",
                ))
            }
        }
    }
}
impl Drop for WriteGuard {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

pub(super) fn set_enabled(on: bool) -> io::Result<()> {
    let _guard = WriteGuard::lock()?;
    let exe = local_app()?;
    if on {
        check_installed(&exe)?;
    }
    let result = if on { add(&exe) } else { remove(&exe) };
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
    result
}

fn add(exe: &Path) -> io::Result<()> {
    let (owner, cmd) = fields(exe);
    let mut missing = Vec::new();
    for ext in EXTENSIONS {
        match state(ext, exe)? {
            Existing::Missing => missing.push(ext),
            Existing::Owned => (),
            Existing::Foreign => {
                return Err(io::Error::other(
                    "В меню уже есть изменённая запись Pack. Она не перезаписана.",
                ));
            }
        }
    }
    let mut created = Vec::new();
    let apply = (|| {
        for ext in missing {
            let key = Key::create(HKEY_CURRENT_USER, &path(ext))?;
            created.push(ext);
            key.set(OWNER, owner)?;
            key.set("", LABEL)?;
            Key::create(key.0, "command")?.set("", &cmd)?;
        }
        Ok(())
    })();
    if let Err(error) = apply {
        for ext in created.into_iter().rev() {
            delete(ext)
                .map_err(|cleanup| io::Error::other(format!("{error}; откат: {cleanup}")))?;
        }
        return Err(error);
    }
    Ok(())
}

fn remove(exe: &Path) -> io::Result<()> {
    for ext in EXTENSIONS {
        if state(ext, exe)? == Existing::Owned {
            delete(ext)?;
        }
    }
    Ok(())
}
