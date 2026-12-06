//! Embedded stroke icons, served to GPUI's `svg()` element as assets. The
//! same set and style as airsplice-player.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, SharedString};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Display,
    ChevronDown,
    ChevronRight,
    Check,
    Warning,
    Speaker,
    Remote,
    Plus,
    Close,
    Settings,
}

impl Icon {
    pub fn path(self) -> SharedString {
        format!("icons/{}.svg", self.name()).into()
    }

    fn name(self) -> &'static str {
        match self {
            Icon::Display => "display",
            Icon::ChevronDown => "chevron-down",
            Icon::ChevronRight => "chevron-right",
            Icon::Check => "check",
            Icon::Warning => "warning",
            Icon::Speaker => "speaker",
            Icon::Remote => "remote",
            Icon::Plus => "plus",
            Icon::Close => "close",
            Icon::Settings => "settings",
        }
    }

    fn body(self) -> &'static str {
        match self {
            Icon::Display => r##"<rect x="2.5" y="4" width="19" height="13" rx="2"/><path d="M8 21h8M12 17v4"/>"##,
            Icon::ChevronDown => r##"<path d="M6 9l6 6 6-6"/>"##,
            Icon::ChevronRight => r##"<path d="M9 6l6 6-6 6"/>"##,
            Icon::Check => r##"<path d="M5 12.5l4.5 4.5L19 7"/>"##,
            Icon::Warning => r##"<path d="M12 3.5L2.5 20h19z"/><path d="M12 10v4.5M12 17.5h.01"/>"##,
            Icon::Speaker => r##"<path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z"/><path d="M15.5 9a4 4 0 0 1 0 6M18 6.5a7.5 7.5 0 0 1 0 11"/>"##,
            // A signal going out both ways.
            Icon::Remote => r##"<circle cx="12" cy="12" r="2" fill="#fff"/><path d="M8.5 8.5a5 5 0 0 0 0 7M15.5 8.5a5 5 0 0 1 0 7M5.6 5.6a9 9 0 0 0 0 12.8M18.4 5.6a9 9 0 0 1 0 12.8"/>"##,
            Icon::Plus => r##"<path d="M12 5v14M5 12h14"/>"##,
            Icon::Close => r##"<path d="M6 6l12 12M18 6L6 18"/>"##,
            Icon::Settings => r##"<circle cx="12" cy="12" r="3"/><circle cx="12" cy="12" r="6.5"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"/>"##,
        }
    }

    const ALL: [Icon; 10] = [Icon::Display, Icon::ChevronDown, Icon::ChevronRight, Icon::Check, Icon::Warning, Icon::Speaker, Icon::Remote, Icon::Plus, Icon::Close, Icon::Settings];
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let Some(icon) = Icon::ALL.iter().find(|i| i.path().as_ref() == path) else {
            return Ok(None);
        };
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{}</svg>"##,
            icon.body()
        );
        Ok(Some(Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Icon::ALL.iter().map(|i| i.path()).filter(|p| p.starts_with(path)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_parses_with_the_renderer_gpui_uses() {
        for icon in Icon::ALL {
            let data = Assets.load(&icon.path()).unwrap().expect("icon served");
            let tree = usvg::Tree::from_data(&data, &usvg::Options::default());
            assert!(tree.is_ok(), "{icon:?}: {:?}", tree.err());
            assert!(tree.unwrap().root().has_children(), "{icon:?} is empty");
        }
        assert!(Assets.load("icons/missing.svg").unwrap().is_none());
    }
}
