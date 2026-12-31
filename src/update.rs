//! Keeps Snipeek up to date. A new version is downloaded in the background and takes the place of
//! this one when Snipeek quits, or at once when the user says so.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, ensure};
use gpui::App;
use semver::Version;
use serde::Deserialize;
use snipeek_platform::update as system;

use crate::app::{self, Snipeek};
use crate::lang::tr;
use crate::long::LongCapture;
use crate::{notice, output};

/// How long after the start the first look is, how often it is time for one, and how long one that
/// failed is left alone.
const FIRST: Duration = Duration::from_secs(10);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const HOUR: Duration = Duration::from_secs(60 * 60);

/// What tells about the newest version is short. More than this is something else.
const MOST: u64 = 64 * 1024;

/// Where new versions come from, as the package says it.
#[derive(Clone)]
pub struct Source {
    /// The address of the file about the newest version. The package is beside it.
    pub feed: String,
    /// The public half of the key that file is signed with.
    pub key: [u8; 32],
}

impl Source {
    fn of_package() -> Option<Self> {
        let feed = system::info("SnipeekUpdateFeed").filter(|feed| !feed.is_empty())?;
        let key = bytes(&system::info("SnipeekUpdateKey")?)?;
        // A bare executable has nothing that could be replaced.
        system::running_app()?;
        Some(Self { feed, key })
    }
}

/// The newest version.
#[derive(Debug, Deserialize, PartialEq)]
struct Release {
    version: Version,
    /// The oldest macOS it runs on, such as `15.0`.
    system: String,
    /// The name of the package and how many bytes it has.
    package: String,
    size: u64,
    /// The SHA-256 of the package.
    digest: String,
}

impl Release {
    /// Reads the file about the newest version: a line with the signature, and what is signed.
    fn read(file: &[u8], key: &[u8; 32]) -> Result<Self> {
        let end = file.iter().position(|byte| *byte == b'\n');
        let (signature, text) = file.split_at(end.context("there is no signature")?);
        let (signature, text) = (std::str::from_utf8(signature)?, &text[1..]);
        let signature = bytes(signature).context("the signature is not one")?;
        ensure!(
            system::is_signed(text, &signature, key),
            "the signature is wrong"
        );
        let release: Self = serde_json::from_slice(text)?;
        let name = Path::new(&release.package);
        ensure!(
            name.file_name() == Some(name.as_os_str()),
            "{name:?} is no name of a file"
        );
        Ok(release)
    }

    fn runs_on(&self, (major, minor): (u32, u32)) -> bool {
        let mut parts = self.system.split('.').map(|part| part.parse().unwrap_or(0));
        let oldest: (u32, u32) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        oldest <= (major, minor)
    }
}

fn bytes<const COUNT: usize>(hex: &str) -> Option<[u8; COUNT]> {
    let digits: Option<Vec<u8>> = hex
        .chars()
        .map(|digit| digit.to_digit(16).map(|digit| digit as u8))
        .collect();
    let digits = digits.filter(|digits| digits.len() == COUNT * 2)?;
    Some(std::array::from_fn(|at| {
        digits[at * 2] << 4 | digits[at * 2 + 1]
    }))
}

/// What is going on, or how it ended.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Quiet,
    Looking,
    /// The version and how much of it is there, in percent.
    Loading(Version, u8),
    Latest,
    /// There is a new version, but only for a later macOS.
    NeedsSystem(Version, String),
    LookingFailed,
    LoadingFailed(Version),
}

/// A new version that only has to be put in place.
#[derive(Clone)]
pub struct Ready {
    pub version: Version,
    pub app: PathBuf,
}

pub struct Updates {
    /// Nothing for a build that is not meant to be updated.
    pub source: Option<Source>,
    pub state: State,
    pub ready: Option<Ready>,
    /// Whether the app is where it cannot be replaced, such as on a disk image.
    pub is_fixed: bool,
    /// When it was last known what the newest version is.
    looked: Option<SystemTime>,
}

impl Updates {
    pub fn new() -> Self {
        let app = system::running_app();
        Self {
            source: Source::of_package(),
            state: State::Quiet,
            ready: None,
            is_fixed: app.is_some_and(|app| !system::can_replace(&app)),
            looked: None,
        }
    }

    pub fn is_at_work(&self) -> bool {
        matches!(self.state, State::Looking | State::Loading(..))
    }

    fn is_due(&self) -> bool {
        // A clock that was put back does not keep it from looking.
        let since = self.looked.map(|looked| looked.elapsed());
        !matches!(since, Some(Ok(since)) if since < DAY)
    }
}

impl Default for Updates {
    fn default() -> Self {
        Self::new()
    }
}

/// The version that runs. That of the package counts, because it is what new ones are compared with.
pub fn version() -> Version {
    let package = system::info("CFBundleShortVersionString");
    package
        .and_then(|version| version.parse().ok())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").parse().expect("Cargo checks it"))
}

fn folder(home: &Path) -> PathBuf {
    home.join("update")
}

pub fn start(cx: &mut App) {
    let (version, home) = (version(), Snipeek::get(cx).home.clone());
    let last = Snipeek::get(cx).settings.last_version.clone();
    let last = last.and_then(|last| last.parse::<Version>().ok());
    if last.as_ref() != Some(&version) {
        // What was downloaded has done its work.
        let _ = std::fs::remove_dir_all(folder(&home));
        let text = version.to_string();
        Snipeek::update_settings(cx, |settings| settings.last_version = Some(text));
        if last.is_some_and(|last| last < version) {
            notice::show(
                tr(
                    format!("已更新到 {version}"),
                    format!("Updated to {version}"),
                ),
                cx,
            );
        }
    }
    cx.on_app_quit(|cx| {
        if let Err(error) = put_in_place(cx) {
            eprintln!("the new version is not in place: {error:#}");
        }
        async {}
    })
    .detach();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(FIRST).await;
        loop {
            cx.update(look_if_due);
            cx.background_executor().timer(HOUR).await;
        }
    })
    .detach();
}

/// Looks for a new version unless that was done today or the user does not want it.
pub fn look_if_due(cx: &mut App) {
    let snipeek = Snipeek::get(cx);
    if snipeek.settings.automatic_updates && snipeek.updates.is_due() {
        look(false, cx);
    }
}

/// Looks for a new version and downloads it. Unless the user asked for that, only success shows.
pub fn look(is_asked: bool, cx: &mut App) {
    let updates = &Snipeek::get(cx).updates;
    let Some(source) = updates.source.clone() else {
        return;
    };
    if updates.is_at_work() || updates.is_fixed {
        return;
    }
    let ready = updates.ready.as_ref().map(|ready| ready.version.clone());
    let newest = ready.unwrap_or_else(version);
    let folder = folder(&Snipeek::get(cx).home);
    let (sender, steps) = async_channel::unbounded();
    set(State::Looking, cx);
    // It waits for the network, which must not keep other work in the background from being done.
    std::thread::spawn(move || {
        let tell = |state| {
            let _ = sender.send_blocking(Step::Now(state));
        };
        let end = find(&source, &newest, &folder, is_asked, &tell);
        let _ = sender.send_blocking(end);
    });
    cx.spawn(async move |cx| {
        while let Ok(step) = steps.recv().await {
            cx.update(|cx| take(step, is_asked, cx));
        }
    })
    .detach();
}

enum Step {
    Now(State),
    Found(Ready),
}

fn set(state: State, cx: &mut App) {
    Snipeek::update(cx, |snipeek| snipeek.updates.state = state);
    cx.refresh_windows();
}

fn take(step: Step, is_asked: bool, cx: &mut App) {
    let is_known = !matches!(
        step,
        Step::Now(State::Looking | State::Loading(..) | State::LookingFailed)
    );
    if is_known {
        Snipeek::update(cx, |snipeek| {
            snipeek.updates.looked = Some(SystemTime::now());
        });
    }
    match step {
        Step::Now(State::LookingFailed | State::LoadingFailed(_)) if !is_asked => {
            set(State::Quiet, cx);
        }
        Step::Now(state) => set(state, cx),
        Step::Found(ready) => {
            Snipeek::update(cx, |snipeek| snipeek.updates.ready = Some(ready));
            set(State::Quiet, cx);
            app::refresh_menu(cx);
            // Whoever asked sees it where they did.
            if !is_asked {
                announce(cx);
            }
        }
    }
}

/// Finds out about the newest version, and gets it if it is newer than `newest`.
fn find(
    source: &Source,
    newest: &Version,
    folder: &Path,
    is_asked: bool,
    tell: &(dyn Fn(State) + Sync),
) -> Step {
    let read = || -> Result<Release> {
        std::fs::create_dir_all(folder)?;
        let file = folder.join("newest");
        system::fetch(&source.feed, &file, MOST, is_asked, |_| {})?;
        Release::read(&std::fs::read(file)?, &source.key)
    };
    let release = match read() {
        Ok(release) => release,
        Err(error) => {
            eprintln!("the newest version is not known: {error:#}");
            return Step::Now(State::LookingFailed);
        }
    };
    if release.version <= *newest {
        return Step::Now(State::Latest);
    }
    if !release.runs_on(system::system_version()) {
        return Step::Now(State::NeedsSystem(release.version, release.system));
    }
    match get(source, &release, folder, is_asked, tell) {
        Ok(app) => Step::Found(Ready {
            version: release.version,
            app,
        }),
        Err(error) => {
            eprintln!("version {} is not here: {error:#}", release.version);
            Step::Now(State::LoadingFailed(release.version))
        }
    }
}

/// Downloads a version, unless that was done before, and unpacks and checks it.
fn get(
    source: &Source,
    release: &Release,
    folder: &Path,
    is_asked: bool,
    tell: &(dyn Fn(State) + Sync),
) -> Result<PathBuf> {
    let version = &release.version;
    let package = folder.join(&release.package);
    let wanted: [u8; 32] = bytes(&release.digest).context("the digest is not one")?;
    let is_here = || system::digest(&package).is_ok_and(|digest| digest == wanted);
    if !is_here() {
        tell(State::Loading(version.clone(), 0));
        let (beside, _) = source.feed.rsplit_once('/').context("no address")?;
        let address = format!("{beside}/{}", release.package);
        let told = std::sync::atomic::AtomicU8::new(0);
        system::fetch(&address, &package, release.size, is_asked, |bytes| {
            let percent = (bytes * 100 / release.size.max(1)).min(100) as u8;
            if told.swap(percent, std::sync::atomic::Ordering::Relaxed) != percent {
                tell(State::Loading(version.clone(), percent));
            }
        })?;
        if !is_here() {
            let _ = std::fs::remove_file(&package);
            anyhow::bail!("the package is not the one that was signed");
        }
    }
    let unpacked = folder.join(version.to_string());
    let _ = std::fs::remove_dir_all(&unpacked);
    std::fs::create_dir_all(&unpacked)?;
    let app = system::unpack(&package, &unpacked)?;
    let identifier = system::info("CFBundleIdentifier").context("the app has no identifier")?;
    system::check(&app, &identifier, &version.to_string())?;
    // Earlier ones that never came into place.
    for entry in std::fs::read_dir(folder)?.flatten() {
        let path = entry.path();
        if path != package && path != unpacked {
            let _ = match path.is_dir() {
                true => std::fs::remove_dir_all(&path),
                false => std::fs::remove_file(&path),
            };
        }
    }
    Ok(app)
}

/// Puts the new version where this one is. This one runs on until it quits.
fn put_in_place(cx: &mut App) -> Result<()> {
    let ready = Snipeek::update(cx, |snipeek| snipeek.updates.ready.take());
    let Some(ready) = ready else { return Ok(()) };
    let put = || -> Result<()> {
        let here = system::running_app().context("this is no app")?;
        let identifier = system::info("CFBundleIdentifier").context("the app has no identifier")?;
        // It may have been here for days.
        system::check(&ready.app, &identifier, &ready.version.to_string())?;
        system::replace(&here, &ready.app)
    };
    let done = put();
    if done.is_err() {
        Snipeek::update(cx, |snipeek| snipeek.updates.ready = Some(ready));
    }
    done
}

/// Why this app cannot be replaced where it is, and what to do about it.
pub fn hindrance() -> &'static str {
    let is_installed = system::running_app().is_some_and(|app| app.starts_with("/Applications"));
    match is_installed {
        true => tr(
            "当前账户无法更新 Snipeek，请使用管理员账户",
            "Only an administrator of this Mac can update Snipeek",
        ),
        false => tr(
            "将 Snipeek 移到「应用程序」文件夹后即可更新",
            "Move Snipeek to the Applications folder to get updates",
        ),
    }
}

/// Whether something would be lost or cut short if Snipeek quit now.
pub fn is_in_use(cx: &App) -> bool {
    let snipeek = Snipeek::get(cx);
    let is_recording = snipeek
        .recorder
        .is_some_and(|window| window.read(cx).is_ok());
    let mut windows = cx.windows().into_iter();
    !snipeek.overlays.is_empty()
        || snipeek.countdown.is_some()
        || is_recording
        || windows.any(|window| window.downcast::<LongCapture>().is_some())
}

/// Puts the new version in place and opens it.
pub fn update_now(cx: &mut App) {
    if is_in_use(cx) {
        notice::show(
            tr(
                "请完成截图或录屏后再更新",
                "Finish your capture or recording first",
            ),
            cx,
        );
        return;
    }
    let done = put_in_place(cx).and_then(|()| {
        let here = system::running_app().context("this is no app")?;
        system::open_after_quitting(&here, &["SNIPEEK_HOME"])
    });
    match done {
        Ok(()) => cx.quit(),
        Err(error) => output::failed(tr("未能更新", "Couldn’t update"), &error, cx),
    }
}

/// Says once that a new version is ready, as soon as that is in nobody's way.
pub fn announce(cx: &mut App) {
    cx.spawn(async move |cx| {
        while cx.update(|cx| is_in_use(cx)) {
            let pause = Duration::from_secs(5);
            cx.background_executor().timer(pause).await;
        }
        cx.update(|cx| {
            let Some(ready) = &Snipeek::get(cx).updates.ready else {
                return;
            };
            let version = &ready.version;
            let text = tr(
                format!("Snipeek {version} 已下载，退出后更新"),
                format!("Snipeek {version} will be installed when you quit"),
            );
            notice::offer(text, tr("更新", "Update now"), update_now, cx);
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `scripts/sign.swift` makes, and the public half of the key it was made with.
    const KEY: &str = include_str!("../tests/update/key");
    const FILE: &[u8] = include_bytes!("../tests/update/newest");

    #[test]
    fn only_what_was_signed_is_read() {
        let key = bytes(KEY.trim()).unwrap();
        let release = Release::read(FILE, &key).unwrap();
        assert_eq!(release.version, Version::new(9, 8, 7));
        assert_eq!(release.system, "15.0");
        assert_eq!(release.package, "Snipeek-9.8.7.zip");
        assert_eq!(release.size, 5);
        let refused = |file: &[u8]| Release::read(file, &key).unwrap_err().to_string();
        let changed = String::from_utf8(FILE.to_vec()).unwrap();
        let changed = changed.replace("9.8.7", "9.8.8");
        assert_eq!(refused(changed.as_bytes()), "the signature is wrong");
        assert_eq!(refused(b""), "there is no signature");
        assert_eq!(
            refused(b"<html>\n<p>Sign in</p>"),
            "the signature is not one"
        );
        let mut other = key;
        other[3] ^= 1;
        assert!(Release::read(FILE, &other).is_err());
    }

    #[test]
    fn a_version_for_a_later_system_is_left_out() {
        let release = |system: &str| Release {
            version: Version::new(1, 0, 0),
            system: system.into(),
            package: "Snipeek.zip".into(),
            size: 1,
            digest: String::new(),
        };
        assert!(release("15.0").runs_on((15, 0)));
        assert!(release("15.4").runs_on((26, 0)));
        assert!(release("15").runs_on((15, 7)));
        assert!(!release("15.4").runs_on((15, 3)));
        assert!(!release("26.0").runs_on((15, 7)));
    }

    #[test]
    fn it_is_time_to_look_once_a_day() {
        let mut updates = Updates::new();
        assert!(updates.is_due());
        let now = SystemTime::now();
        updates.looked = Some(now - HOUR);
        assert!(!updates.is_due());
        updates.looked = Some(now - DAY);
        assert!(updates.is_due());
        updates.looked = Some(now + HOUR);
        assert!(updates.is_due());
    }

    #[test]
    fn bytes_are_read_from_as_many_digits() {
        assert_eq!(bytes("00ff1A"), Some([0, 255, 26]));
        for wrong in ["", "00ff", "00ff1a00", "00ff1g", "00ff1é"] {
            assert_eq!(bytes::<3>(wrong), None, "{wrong}");
        }
    }
}
