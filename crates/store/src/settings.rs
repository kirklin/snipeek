use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use snipeek_core::annotation::{Color, Look};
use snipeek_core::backdrop::Backdrop;
use snipeek_core::color::ColorFormat;
use snipeek_core::text::Font;

/// What can be started with a shortcut or from the menu bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Capture,
    /// Captures the whole display with the mouse at once.
    Screen,
    DelayedCapture,
    Pin,
    Text,
    Translate,
    Measure,
    LongCapture,
    Record,
    TogglePins,
    ReleasePins,
    History,
    Settings,
}

impl Command {
    pub const ALL: [Self; 13] = [
        Self::Capture,
        Self::Screen,
        Self::DelayedCapture,
        Self::Pin,
        Self::Text,
        Self::Translate,
        Self::Measure,
        Self::LongCapture,
        Self::Record,
        Self::TogglePins,
        Self::ReleasePins,
        Self::History,
        Self::Settings,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Capture => "capture",
            Self::Screen => "screen",
            Self::DelayedCapture => "delayed_capture",
            Self::Pin => "pin",
            Self::Text => "text",
            Self::Translate => "translate",
            Self::Measure => "measure",
            Self::LongCapture => "long_capture",
            Self::Record => "record",
            Self::TogglePins => "toggle_pins",
            Self::ReleasePins => "release_pins",
            Self::History => "history",
            Self::Settings => "settings",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|command| command.id() == id)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    System,
    Chinese,
    English,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileType {
    #[default]
    Png,
    Jpeg,
    Webp,
    Heic,
}

impl FileType {
    pub const ALL: [Self; 4] = [Self::Png, Self::Jpeg, Self::Webp, Self::Heic];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Heic => "heic",
        }
    }

    /// The type of a file by the end of its name.
    pub fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_lowercase();
        match extension.as_str() {
            "jpeg" => Some(Self::Jpeg),
            "heif" => Some(Self::Heic),
            _ => Self::ALL
                .into_iter()
                .find(|kind| kind.extension() == extension),
        }
    }

    /// Whether files can have light above white beside the picture.
    pub fn has_light(self) -> bool {
        matches!(self, Self::Jpeg | Self::Heic)
    }

    /// Whether files get smaller by leaving out detail.
    pub fn has_quality(self) -> bool {
        matches!(self, Self::Jpeg | Self::Heic)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The keys of each command, written like `cmd+shift+KeyA`. Commands without keys are absent.
    pub shortcuts: BTreeMap<Command, String>,
    /// The commands that were given their usual keys once. Whoever takes those away does not get
    /// them again.
    #[serde(default = "first_with_keys")]
    pub given_keys: BTreeSet<Command>,
    /// Whether the keys macOS has for screenshots work here while Snipeek runs.
    pub system_keys: bool,
    /// Whether that was offered once.
    pub offered_system_keys: bool,
    pub language: Language,
    pub theme: ThemeChoice,
    /// Whether new versions are looked for and downloaded without being asked for.
    pub automatic_updates: bool,
    /// The version that ran last.
    pub last_version: Option<String>,
    pub save_folder: PathBuf,
    /// Saves a file of every capture that is copied or pinned, too.
    pub save_all: bool,
    pub file_type: FileType,
    /// How much detail types that leave some out keep, from 1 to 100.
    pub quality: u8,
    /// How files are named, with places like `{date}` for what differs.
    pub file_name: String,
    /// Shows a small picture of what was captured, which can be dragged into other apps.
    pub show_thumbnail: bool,
    /// Whether the mouse pointer is in captures.
    pub show_pointer: bool,
    /// Whether light that is brighter than white is kept, as HDR photos and videos have it.
    pub hdr: bool,
    /// Seconds a delayed capture waits.
    pub delay: u32,
    pub color_format: ColorFormat,
    /// Shows sizes in the pixels of the image rather than in points.
    pub pixels: bool,
    /// Days captures are kept for, or 0 to keep them until they are deleted.
    pub keep_days: u32,
    /// Whether text that is copied from a picture has its lines, or only its paragraphs.
    pub keep_breaks: bool,
    /// The language to translate to, or nothing to go by what is to be translated.
    pub translate_to: Option<String>,
    /// Whether long captures scroll the page by themselves.
    pub long_scrolls: bool,
    pub record_audio: bool,
    pub record_microphone: bool,
    pub record_clicks: bool,
    pub record_pointer: bool,
    /// Frames in a second.
    pub record_frames: u32,
    /// Records every pixel of the display rather than one for each point.
    pub record_sharp: bool,
    pub backdrop: Backdrop,
    /// How each tool draws, by its name.
    pub looks: BTreeMap<String, Look>,
    /// Colors that were mixed or picked, the latest first.
    pub colors: Vec<Color>,
    /// The fonts that texts were written in, the latest first.
    pub fonts: Vec<Font>,
}

/// How files are named until another way is chosen.
pub const FILE_NAME: &str = "Snipeek {date} {time}";

/// The keys macOS has for screenshots, and what they do here once they are taken from it.
pub const SYSTEM_KEYS: [(Command, &str); 3] = [
    (Command::Screen, "shift+cmd+Digit3"),
    (Command::Capture, "shift+cmd+Digit4"),
    (Command::Record, "shift+cmd+Digit5"),
];

/// The keys Snipeek has until others are chosen.
pub fn default_shortcuts() -> BTreeMap<Command, String> {
    let shortcuts = [
        (Command::Capture, "F1"),
        (Command::Pin, "F3"),
        (Command::TogglePins, "shift+F3"),
        (Command::Text, "alt+F1"),
        (Command::Translate, "alt+F2"),
        (Command::Measure, "shift+F1"),
    ];
    shortcuts
        .map(|(command, keys)| (command, keys.to_owned()))
        .into()
}

/// The commands with usual keys in versions that did not note which they were.
fn first_with_keys() -> BTreeSet<Command> {
    use Command::{Capture, Measure, Pin, Text, TogglePins};
    [Capture, Pin, TogglePins, Text, Measure].into()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            shortcuts: default_shortcuts(),
            given_keys: default_shortcuts().into_keys().collect(),
            system_keys: false,
            offered_system_keys: false,
            language: Language::default(),
            theme: ThemeChoice::default(),
            automatic_updates: true,
            last_version: None,
            save_folder: dirs::picture_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("Snipeek"),
            save_all: false,
            file_type: FileType::default(),
            quality: 90,
            file_name: FILE_NAME.into(),
            show_thumbnail: true,
            show_pointer: false,
            hdr: false,
            delay: 5,
            color_format: ColorFormat::default(),
            pixels: false,
            keep_days: 30,
            keep_breaks: false,
            translate_to: None,
            long_scrolls: true,
            record_audio: false,
            record_microphone: false,
            record_clicks: true,
            record_pointer: true,
            record_frames: 60,
            record_sharp: true,
            backdrop: Backdrop::default(),
            looks: BTreeMap::new(),
            colors: Vec::new(),
            fonts: Vec::new(),
        }
    }
}

impl Settings {
    /// The keys of the system that work here, except for those that were given to something else.
    pub fn taken_keys(&self) -> impl Iterator<Item = (Command, &'static str)> {
        let keys = SYSTEM_KEYS.into_iter().filter(|_| self.system_keys);
        keys.filter(|(_, keys)| self.shortcuts.values().all(|own| own != keys))
    }

    /// What keys do here.
    pub fn command_of(&self, keys: &str) -> Option<Command> {
        let own = self.shortcuts.iter().find(|(_, own)| *own == keys);
        let taken = || self.taken_keys().find(|(_, taken)| *taken == keys);
        own.map(|(command, _)| *command)
            .or_else(|| taken().map(|(command, _)| command))
    }

    fn path(home: &Path) -> PathBuf {
        home.join("settings.json")
    }

    /// Reads the settings, or the default ones when there are none. A file that cannot be read
    /// is set aside, not overwritten.
    pub fn load(home: &Path) -> Self {
        let path = Self::path(home);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        let settings = serde_json::from_str(&text).unwrap_or_else(|_| {
            let _ = std::fs::rename(&path, path.with_extension("damaged.json"));
            Self::default()
        });
        settings.with_new_keys()
    }

    /// Gives commands that are new in this version their usual keys, unless those are taken.
    fn with_new_keys(mut self) -> Self {
        for (command, keys) in default_shortcuts() {
            let is_taken = self.shortcuts.values().any(|taken| *taken == keys);
            if self.given_keys.insert(command) && !is_taken {
                self.shortcuts.entry(command).or_insert(keys);
            }
        }
        self
    }

    pub fn save(&self, home: &Path) -> Result<()> {
        std::fs::create_dir_all(home)?;
        let path = Self::path(home);
        // Written beside it and moved into place, so a crash leaves the old settings.
        let draft = path.with_extension("new");
        std::fs::write(&draft, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&draft, &path).context("the settings cannot be saved")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::tests::Folder;

    #[test]
    fn settings_come_back_as_they_were_saved() {
        let folder = Folder::new();
        let mut settings = Settings {
            keep_days: 7,
            ..Settings::default()
        };
        settings
            .shortcuts
            .insert(Command::Record, "cmd+shift+KeyR".into());
        settings.shortcuts.remove(&Command::Text);
        let look = Look {
            color: [1, 2, 3, 128],
            size: 3.5,
            filled: true,
            dash: Default::default(),
            double: false,
            font: Font::named("Georgia"),
            form: Default::default(),
        };
        settings.fonts.push(look.font);
        settings.looks.insert("arrow".into(), look);
        settings.save(&folder.0).unwrap();
        assert_eq!(Settings::load(&folder.0), settings);
    }

    #[test]
    fn a_new_command_gets_its_keys_once() {
        let folder = Folder::new();
        let load = |text: &str| {
            std::fs::write(folder.0.join("settings.json"), text).unwrap();
            Settings::load(&folder.0)
        };
        // As an earlier version left them, without keys for reading text.
        let settings = load(r#"{"shortcuts": {"capture": "F1"}}"#);
        let keys = |settings: &Settings, command| settings.shortcuts.get(&command).cloned();
        assert_eq!(keys(&settings, Command::Translate), Some("alt+F2".into()));
        assert_eq!(keys(&settings, Command::Text), None);
        // Once they were taken away, they stay away.
        let mut settings = settings;
        settings.shortcuts.remove(&Command::Translate);
        settings.save(&folder.0).unwrap();
        assert_eq!(Settings::load(&folder.0), settings);
        // Keys that do something else go on doing that.
        let settings = load(r#"{"shortcuts": {"record": "alt+F2"}}"#);
        assert_eq!(keys(&settings, Command::Record), Some("alt+F2".into()));
        assert_eq!(keys(&settings, Command::Translate), None);
    }

    #[test]
    fn keys_of_the_system_come_after_those_that_were_chosen() {
        let mut settings = Settings::default();
        assert_eq!(settings.taken_keys().count(), 0);
        settings.system_keys = true;
        assert_eq!(settings.taken_keys().count(), 3);
        let text = "shift+cmd+Digit5".to_owned();
        settings.shortcuts.insert(Command::Text, text);
        let taken: Vec<_> = settings.taken_keys().map(|(command, _)| command).collect();
        assert_eq!(taken, [Command::Screen, Command::Capture]);
        let command = |number| settings.command_of(&format!("shift+cmd+Digit{number}"));
        assert_eq!(command(3), Some(Command::Screen));
        assert_eq!(command(5), Some(Command::Text));
        assert_eq!(command(6), None);
    }

    #[test]
    fn file_types_are_known_by_the_end_of_the_name() {
        let kind = |name: &str| FileType::of(Path::new(name));
        assert_eq!(kind("a.JPEG"), Some(FileType::Jpeg));
        assert_eq!(kind("a.b.webp"), Some(FileType::Webp));
        assert_eq!((kind("a.gif"), kind("png")), (None, None));
    }

    #[test]
    fn missing_values_get_their_default_and_a_damaged_file_is_kept() {
        let folder = Folder::new();
        std::fs::write(
            folder.0.join("settings.json"),
            r#"{"keep_days": 3, "old": 1}"#,
        )
        .unwrap();
        assert_eq!(
            Settings::load(&folder.0),
            Settings {
                keep_days: 3,
                ..Default::default()
            }
        );
        std::fs::write(folder.0.join("settings.json"), "{").unwrap();
        assert_eq!(Settings::load(&folder.0), Settings::default());
        assert!(folder.0.join("settings.damaged.json").exists());
    }
}
