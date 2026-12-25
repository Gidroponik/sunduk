//! The coloured pictures of the program. The small one-colour symbols come from the icon set.

use crate::ui::Symbols;
use gpui_kit::prelude::*;
use gpui_kit::{AssetSource, Img, SharedString, img, px};
use std::borrow::Cow;

macro_rules! pictures {
    ($($name:ident => $file:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Art { $($name,)* }

        impl Art {
            const ALL: &[Art] = &[$(Art::$name,)*];

            fn path(self) -> &'static str {
                match self { $(Art::$name => concat!("art/", $file, ".svg"),)* }
            }

            fn data(self) -> &'static [u8] {
                match self {
                    $(Art::$name => include_bytes!(concat!("../art/", $file, ".svg")),)*
                }
            }
        }
    };
}

pictures! {
    Add => "add",
    Box => "box",
    Delete => "delete",
    Extract => "extract",
    Find => "find",
    Info => "info",
    Logo => "logo",
    Mail => "mail",
    Open => "open",
    Test => "test",
    View => "view",
    App => "s-app",
    Archive => "s-archive",
    Audio => "s-audio",
    Code => "s-code",
    Desktop => "s-desktop",
    Downloads => "s-download",
    Drive => "s-drive",
    File => "s-file",
    Folder => "s-folder",
    Home => "s-home",
    Image => "s-image",
    Key => "s-key",
    SmallLogo => "s-logo",
    Star => "s-star",
    Text => "s-text",
    Up => "s-up",
    Video => "s-video",
}

pub fn art(art: Art, size: f32) -> Img {
    img(art.path()).flex_none().size(px(size))
}

/// Everything the program loads by name.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        match Art::ALL.iter().find(|art| art.path() == path) {
            Some(art) => Ok(Some(Cow::Borrowed(art.data()))),
            None => Symbols.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        Symbols.list(path)
    }
}
