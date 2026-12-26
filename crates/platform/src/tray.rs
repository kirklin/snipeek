//! The icon in the menu bar and its menu.

use std::sync::Arc;

use anyhow::Result;
use async_channel::Receiver;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub enum Entry {
    /// An id to report back, a title and the keys to show, written like `cmd+shift+KeyA`.
    Item {
        id: String,
        title: String,
        keys: Option<String>,
    },
    /// An item with a tick when it is on.
    Check {
        id: String,
        title: String,
        on: bool,
    },
    Line,
}

pub struct Tray {
    icon: TrayIcon,
}

impl Tray {
    /// Must be called on the main thread. `mask` holds the shape of the icon as `size` rows of
    /// alpha values; the system colors it. The receiver gets the ids of chosen items.
    pub fn new(mask: &[u8], size: u32, entries: &[Entry]) -> Result<(Self, Receiver<String>)> {
        let (sender, receiver) = async_channel::unbounded();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let _ = sender.try_send(event.id.0);
        })));
        let pixels = mask.iter().flat_map(|alpha| [0, 0, 0, *alpha]).collect();
        let icon = TrayIconBuilder::new()
            .with_icon_templated(Icon::from_rgba(pixels, size, size)?)
            .with_tooltip("Snipeek")
            .with_menu(Box::new(menu(entries)?))
            .build()?;
        Ok((Self { icon }, receiver))
    }

    pub fn set_menu(&self, entries: &[Entry]) -> Result<()> {
        self.icon.set_menu(Some(Box::new(menu(entries)?)));
        Ok(())
    }

    /// Text beside the icon, such as the time a recording has run for.
    pub fn set_title(&self, title: Option<&str>) {
        self.icon.set_title(title);
    }
}

pub(crate) fn menu(entries: &[Entry]) -> Result<Menu> {
    let menu = Menu::new();
    for entry in entries {
        match entry {
            Entry::Item { id, title, keys } => {
                let keys = keys.as_ref().and_then(|keys| keys.parse().ok());
                menu.append(&MenuItem::with_id(id.as_str(), title, true, keys))?;
            }
            Entry::Check { id, title, on } => {
                menu.append(&CheckMenuItem::with_id(id.as_str(), title, true, *on, None))?;
            }
            Entry::Line => menu.append(&PredefinedMenuItem::separator())?,
        }
    }
    Ok(menu)
}
