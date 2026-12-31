//! Our own artwork on top of the icons the component library ships.

use std::borrow::Cow;

use gpui_kit::{AssetSource, SharedString, assets::Assets};

// The library brings only those its own components use.
gpui_kit::assets::icon_assets!(MoreIcons, [FolderPlus, KeyRound, Pencil, Waypoints]);

pub const MARK: &str = "shelldeck/mark.svg";
pub const DISCONNECTED: &str = "shelldeck/disconnected.svg";
pub const DOWNLOAD: &str = "shelldeck/download.svg";
pub const FOLDER_HISTORY: &str = "shelldeck/folder-history.svg";
pub const FOLDER_TERMINAL: &str = "shelldeck/folder-terminal.svg";
pub const SCROLL_START: &str = "shelldeck/scroll-start.svg";
pub const SCROLL_END: &str = "shelldeck/scroll-end.svg";
pub const TRANSFER: &str = "shelldeck/transfer.svg";

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        let ours: &[u8] = match path {
            MARK => include_bytes!("../assets/mark.svg"),
            DISCONNECTED => include_bytes!("../assets/disconnected.svg"),
            DOWNLOAD => include_bytes!("../assets/download.svg"),
            FOLDER_HISTORY => include_bytes!("../assets/folder-history.svg"),
            FOLDER_TERMINAL => include_bytes!("../assets/folder-terminal.svg"),
            SCROLL_START => include_bytes!("../assets/scroll-start.svg"),
            SCROLL_END => include_bytes!("../assets/scroll-end.svg"),
            TRANSFER => include_bytes!("../assets/transfer.svg"),
            _ => {
                return match MoreIcons.load(path)? {
                    Some(icon) => Ok(Some(icon)),
                    None => Assets.load(path),
                };
            }
        };
        Ok(Some(Cow::Borrowed(ours)))
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        Assets.list(path)
    }
}
