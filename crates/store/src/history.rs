use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, Row, params};
use snipeek_core::annotation::Annotation;
use snipeek_core::ocr::{self, TextLine};
use snipeek_core::{Bitmap, Rect};

/// How many captures keep the whole screen, so their selection can be changed later.
const WHOLE_SCREENS: i64 = 50;
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS shots (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        created_at INTEGER NOT NULL,
        width INTEGER NOT NULL,
        height INTEGER NOT NULL,
        scale REAL NOT NULL,
        app TEXT NOT NULL,
        title TEXT NOT NULL,
        marks TEXT NOT NULL,
        selection TEXT,
        lines TEXT,
        text TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX IF NOT EXISTS shots_by_time ON shots (created_at DESC);
";
const COLUMNS: &str = "id, created_at, width, height, scale, app, title, marks, selection, lines";

/// A capture to keep.
pub struct NewShot<'a> {
    pub image: &'a Bitmap,
    pub marks: &'a [Annotation],
    /// The app and the title of the window that was captured.
    pub app: &'a str,
    pub title: &'a str,
    /// The whole screen and where in it the image was cut out.
    pub screen: Option<(&'a Bitmap, Rect)>,
    /// Seconds since 1970.
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    pub id: i64,
    pub created_at: i64,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub app: String,
    pub title: String,
    pub marks: Vec<Annotation>,
    /// Where in the whole screen the image was cut out, while the screen is still kept.
    pub selection: Option<Rect>,
    /// Nothing until the text has been read.
    pub lines: Option<Vec<TextLine>>,
}

/// The captures, their text in a database and their pixels in files beside it.
pub struct History {
    database: Connection,
    folder: PathBuf,
}

impl History {
    pub fn open(home: &Path) -> Result<Self> {
        let folder = home.join("captures");
        std::fs::create_dir_all(&folder)
            .with_context(|| format!("cannot use {}", folder.display()))?;
        let database = Connection::open(home.join("history.db"))?;
        database.pragma_update(None, "journal_mode", "WAL")?;
        database.execute_batch(SCHEMA)?;
        Ok(Self { database, folder })
    }

    pub fn image_path(&self, id: i64) -> PathBuf {
        self.folder.join(format!("{id}.png"))
    }

    /// The whole screen of a capture, which only recent ones have.
    pub fn screen_path(&self, id: i64) -> PathBuf {
        self.folder.join(format!("{id}.screen.png"))
    }

    pub fn add(&mut self, shot: &NewShot) -> Result<i64> {
        let (image, screen) = (shot.image, shot.screen);
        // The files are written first: a row must never lack its image.
        let change = self.database.transaction()?;
        change.execute(
            "INSERT INTO shots (created_at, width, height, scale, app, title, marks, selection)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                shot.created_at,
                image.width,
                image.height,
                image.scale,
                shot.app,
                shot.title,
                serde_json::to_string(shot.marks)?,
                screen
                    .map(|(_, area)| serde_json::to_string(&area))
                    .transpose()?,
            ],
        )?;
        let id = change.last_insert_rowid();
        std::fs::write(self.folder.join(format!("{id}.png")), image.to_kept_png()?)?;
        if let Some((screen, _)) = screen {
            std::fs::write(
                self.folder.join(format!("{id}.screen.png")),
                screen.to_kept_png()?,
            )?;
        }
        change.commit()?;
        self.drop_old_screens()?;
        Ok(id)
    }

    fn drop_old_screens(&self) -> Result<()> {
        let mut old = self.database.prepare(
            "UPDATE shots SET selection = NULL WHERE selection IS NOT NULL AND id NOT IN
             (SELECT id FROM shots WHERE selection IS NOT NULL ORDER BY id DESC LIMIT ?1)
             RETURNING id",
        )?;
        for id in old.query_map([WHOLE_SCREENS], |row| row.get(0))? {
            let _ = std::fs::remove_file(self.screen_path(id?));
        }
        Ok(())
    }

    pub fn set_marks(&self, id: i64, marks: &[Annotation]) -> Result<()> {
        let marks = serde_json::to_string(marks)?;
        self.database.execute(
            "UPDATE shots SET marks = ?2 WHERE id = ?1",
            params![id, marks],
        )?;
        Ok(())
    }

    pub fn set_lines(&self, id: i64, lines: &[TextLine]) -> Result<()> {
        self.database.execute(
            "UPDATE shots SET lines = ?2, text = ?3 WHERE id = ?1",
            params![id, serde_json::to_string(lines)?, ocr::full_text(lines)],
        )?;
        Ok(())
    }

    /// The captures whose text, app or title contain every word of `query`, the newest first.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Shot>> {
        let words: Vec<String> = query
            .split_whitespace()
            .map(|word| {
                let plain = word
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_");
                format!("%{plain}%")
            })
            .collect();
        let filter: String = (1..=words.len())
            .map(|n| {
                let like = |column| format!("{column} LIKE ?{n} ESCAPE '\\'");
                format!(
                    " AND ({} OR {} OR {})",
                    like("text"),
                    like("app"),
                    like("title")
                )
            })
            .collect();
        let mut found = self.database.prepare(&format!(
            "SELECT {COLUMNS} FROM shots WHERE 1{filter} ORDER BY created_at DESC, id DESC LIMIT {limit}"
        ))?;
        let shots = found.query_map(rusqlite::params_from_iter(words), read)?;
        Ok(shots.collect::<rusqlite::Result<_>>()?)
    }

    /// The newest captures, without their text, which takes the longest to read.
    pub fn latest(&self, limit: usize) -> Result<Vec<Shot>> {
        let columns = COLUMNS.replace("lines", "NULL");
        let mut found = self.database.prepare(&format!(
            "SELECT {columns} FROM shots ORDER BY created_at DESC, id DESC LIMIT {limit}"
        ))?;
        let shots = found.query_map([], read)?;
        Ok(shots.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get(&self, id: i64) -> Result<Option<Shot>> {
        let query = format!("SELECT {COLUMNS} FROM shots WHERE id = ?1");
        Ok(self.database.query_row(&query, [id], read).optional()?)
    }

    pub fn image(&self, shot: &Shot) -> Result<Bitmap> {
        read_image(&self.image_path(shot.id), shot.scale)
    }

    /// The ids of captures whose text has not been read yet, as after a crash.
    pub fn unread(&self) -> Result<Vec<i64>> {
        let mut found = self
            .database
            .prepare("SELECT id FROM shots WHERE lines IS NULL ORDER BY id DESC")?;
        let ids = found.query_map([], |row| row.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.database
            .execute("DELETE FROM shots WHERE id = ?1", [id])?;
        self.remove_files(id);
        Ok(())
    }

    /// Deletes captures made before a time and returns how many there were.
    pub fn delete_before(&self, time: i64) -> Result<usize> {
        let mut old = self
            .database
            .prepare("DELETE FROM shots WHERE created_at < ?1 RETURNING id")?;
        let ids: Vec<i64> = old
            .query_map([time], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        ids.iter().for_each(|id| self.remove_files(*id));
        Ok(ids.len())
    }

    /// How many captures there are, and how many bytes their pictures take.
    pub fn size(&self) -> Result<(usize, u64)> {
        let count = "SELECT COUNT(*) FROM shots";
        let count: i64 = self.database.query_row(count, [], |row| row.get(0))?;
        let files = std::fs::read_dir(&self.folder)?.flatten();
        let bytes = files.filter_map(|file| Some(file.metadata().ok()?.len()));
        Ok((count as usize, bytes.sum()))
    }

    fn remove_files(&self, id: i64) {
        // A capture may have no whole screen, and a missing file is as good as a deleted one.
        let _ = std::fs::remove_file(self.image_path(id));
        let _ = std::fs::remove_file(self.screen_path(id));
    }
}

fn read_image(path: &Path, scale: f32) -> Result<Bitmap> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    Bitmap::decode(&bytes, scale)
}

fn read(row: &Row) -> rusqlite::Result<Shot> {
    fn json<T: serde::de::DeserializeOwned>(text: Option<String>) -> Option<T> {
        serde_json::from_str(&text?).ok()
    }
    Ok(Shot {
        id: row.get(0)?,
        created_at: row.get(1)?,
        width: row.get(2)?,
        height: row.get(3)?,
        scale: row.get(4)?,
        app: row.get(5)?,
        title: row.get(6)?,
        marks: json(row.get(7)?).unwrap_or_default(),
        selection: json(row.get(8)?),
        lines: json(row.get(9)?),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use snipeek_core::annotation::{Shape, Style};

    use super::*;

    /// A folder of its own for each test, gone at its end.
    pub struct Folder(pub PathBuf);

    impl Folder {
        pub fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let name = format!(
                "snipeek-store-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn image(value: u8) -> Bitmap {
        Bitmap::new(8, 6, 2., [value, 0, 0, 255].repeat(48)).unwrap()
    }

    fn add(history: &mut History, value: u8, app: &str, text: &str) -> i64 {
        let picture = image(value);
        let screen = Some((&picture, Rect::new(1., 1., 4., 4.)));
        let shot = NewShot {
            image: &picture,
            marks: &[],
            app,
            title: "",
            screen,
            created_at: i64::from(value),
        };
        let id = history.add(&shot).unwrap();
        let line = TextLine {
            text: text.into(),
            rect: Rect::default(),
            units: Vec::new(),
        };
        history.set_lines(id, &[line]).unwrap();
        id
    }

    #[test]
    fn a_capture_comes_back_after_reopening() {
        let folder = Folder::new();
        let mut history = History::open(&folder.0).unwrap();
        let id = add(&mut history, 5, "Safari", "hello");
        let style = Style {
            color: [1, 2, 3, 255],
            width: 2.,
            filled: true,
            ..Style::default()
        };
        let shape = Shape::Ellipse {
            rect: Rect::new(1., 2., 3., 4.),
        };
        let marks = [Annotation {
            id: 0,
            shape,
            style,
        }];
        history.set_marks(id, &marks).unwrap();
        drop(history);

        let history = History::open(&folder.0).unwrap();
        let shot = history.get(id).unwrap().unwrap();
        assert_eq!((shot.app.as_str(), &shot.marks[..]), ("Safari", &marks[..]));
        assert_eq!(history.image(&shot).unwrap().pixels, image(5).pixels);
        assert_eq!(shot.selection, Some(Rect::new(1., 1., 4., 4.)));
        assert!(history.screen_path(id).exists());
    }

    #[test]
    fn search_finds_words_in_any_language_and_takes_symbols_as_they_are() {
        let folder = Folder::new();
        let mut history = History::open(&folder.0).unwrap();
        let invoice = add(&mut history, 1, "Mail", "发票金额 100% 已付");
        let chat = add(&mut history, 2, "WeChat", "明天开会 room_7");
        let found = |query: &str| -> Vec<i64> {
            history
                .search(query, 10)
                .unwrap()
                .iter()
                .map(|shot| shot.id)
                .collect()
        };
        assert_eq!(found(""), [chat, invoice]);
        assert_eq!(found("发票"), [invoice]);
        assert_eq!(found("mail 已付"), [invoice]);
        assert!(found("mail 开会").is_empty());
        assert_eq!(found("0%"), [invoice]);
        assert_eq!(found("room_"), [chat]);
        assert_eq!(found("m_7"), [chat]);
        assert!(found("o__").is_empty());
    }

    #[test]
    fn the_latest_come_first_and_without_their_text() {
        let folder = Folder::new();
        let mut history = History::open(&folder.0).unwrap();
        let ids = [3, 9, 6].map(|time| add(&mut history, time, "Notes", "words"));
        let latest = history.latest(2).unwrap();
        assert_eq!(
            latest.iter().map(|shot| shot.id).collect::<Vec<_>>(),
            ids[1..]
        );
        assert!(
            latest
                .iter()
                .all(|shot| shot.lines.is_none() && shot.app == "Notes")
        );
    }

    #[test]
    fn only_recent_captures_keep_the_whole_screen() {
        let folder = Folder::new();
        let mut history = History::open(&folder.0).unwrap();
        let first = add(&mut history, 0, "", "");
        (1..=WHOLE_SCREENS as u8).for_each(|n| {
            add(&mut history, n, "", "");
        });
        let shot = history.get(first).unwrap().unwrap();
        assert_eq!(shot.selection, None);
        assert!(!history.screen_path(first).exists() && history.image_path(first).exists());
        assert!(history.screen_path(first + 1).exists());
    }

    #[test]
    fn the_size_is_that_of_all_pictures() {
        let folder = Folder::new();
        let mut history = History::open(&folder.0).unwrap();
        assert_eq!(history.size().unwrap(), (0, 0));
        let ids = [1, 2].map(|value| add(&mut history, value, "Notes", ""));
        // The picture of the whole screen counts, too.
        let files = ids.map(|id| [history.image_path(id), history.screen_path(id)]);
        let length = |file: &PathBuf| std::fs::metadata(file).unwrap().len();
        let all: u64 = files.as_flattened().iter().map(length).sum();
        assert_eq!(history.size().unwrap(), (2, all));
        history.delete_before(i64::MAX).unwrap();
        assert_eq!(history.size().unwrap(), (0, 0));
    }

    #[test]
    fn deleting_takes_the_files_along() {
        let folder = Folder::new();
        let mut history = History::open(&folder.0).unwrap();
        let ids: Vec<i64> = (1..=4).map(|n| add(&mut history, n, "", "")).collect();
        history.delete(ids[3]).unwrap();
        assert_eq!(history.delete_before(3).unwrap(), 2);
        let left: Vec<i64> = history
            .search("", 10)
            .unwrap()
            .iter()
            .map(|shot| shot.id)
            .collect();
        assert_eq!(left, [ids[2]]);
        assert_eq!(
            std::fs::read_dir(folder.0.join("captures"))
                .unwrap()
                .count(),
            2
        );
    }
}
