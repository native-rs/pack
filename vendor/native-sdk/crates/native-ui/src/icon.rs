//! Command icons: Fluent UI System Icons from `native-rs/design` (`icons/actions`), drawn
//! as single-colour SVG. Only the window's own buttons use the Windows icon font, as every
//! Windows title bar does.
//!
//! [`Icon`] has one variant per file of the Design release this crate is built from, named
//! after the file (`arrow_left.svg` is `Icon::ArrowLeft`), so a program never ships its own
//! copy of an action icon. File, folder and drive icons are not here: components request
//! those from the Windows Shell so they match the rest of the system.

/// Icon font shipped with Windows 11.
pub const ICON_FONT: &str = "Segoe Fluent Icons";
/// Same code points on Windows 10.
pub const ICON_FONT_FALLBACK: &str = "Segoe MDL2 Assets";

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

/// Names by meaning for the commands most programs have.
#[allow(non_upper_case_globals)]
impl Icon {
    pub const Back: Self = Self::ArrowLeft;
    pub const Forward: Self = Self::ArrowRight;
    pub const Up: Self = Self::ArrowUp;
    pub const Refresh: Self = Self::ArrowClockwise;
    pub const NewFolder: Self = Self::FolderAdd;
    pub const Paste: Self = Self::ClipboardPaste;
    pub const Sort: Self = Self::ArrowSort;
    pub const View: Self = Self::GridDots;
    pub const More: Self = Self::MoreHorizontal;
    pub const Download: Self = Self::ArrowDownload;
    pub const Accept: Self = Self::Checkmark;
    pub const Cancel: Self = Self::Dismiss;
    pub const Menu: Self = Self::Navigation;
}

impl Icon {
    /// Code point shared by `Segoe Fluent Icons` and `Segoe MDL2 Assets`, for the four
    /// window buttons. `None` for every command icon: those are SVG.
    pub const fn glyph(self) -> Option<char> {
        match self {
            Self::WindowMinimize => Some('\u{E921}'),
            Self::WindowMaximize => Some('\u{E922}'),
            Self::WindowRestore => Some('\u{E923}'),
            Self::WindowClose => Some('\u{E8BB}'),
            _ => None,
        }
    }
}
