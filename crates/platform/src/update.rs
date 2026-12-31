//! What it takes to put a new version of the app in place of this one.

use std::ffi::{CStr, CString, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use objc2_foundation::{NSBundle, NSFileManager, NSProcessInfo, NSString};

unsafe extern "C" {
    fn snipeek_fetch(
        address: *const c_char,
        path: *const c_char,
        most: i64,
        is_asked: bool,
        context: *mut c_void,
        progress: extern "C" fn(*mut c_void, i64),
        failure: extern "C" fn(*mut c_void, *const c_char),
    ) -> bool;
    fn snipeek_is_signed(
        text: *const u8,
        count: isize,
        signature: *const u8,
        key: *const u8,
    ) -> bool;
    fn snipeek_digest(path: *const c_char, digest: *mut u8) -> bool;
    fn snipeek_replace(
        old: *const c_char,
        new: *const c_char,
        context: *mut c_void,
        failure: extern "C" fn(*mut c_void, *const c_char),
    ) -> bool;
}

/// What the calls get back while they run.
struct Heard<'a> {
    progress: &'a (dyn Fn(u64) + Sync),
    reason: String,
}

extern "C" fn progressed(context: *mut c_void, bytes: i64) {
    // SAFETY: `context` is the `Heard` of a call that has not returned, which only reads this field
    // until its end.
    let progress = unsafe { (*context.cast::<Heard>()).progress };
    progress(bytes.unsigned_abs());
}

extern "C" fn failed(context: *mut c_void, reason: *const c_char) {
    // SAFETY: As above, and it is the last thing the call does.
    unsafe {
        (*context.cast::<Heard>()).reason = CStr::from_ptr(reason).to_string_lossy().into_owned();
    }
}

fn plain(path: &Path) -> Result<CString> {
    Ok(CString::new(path.as_os_str().as_bytes())?)
}

/// Downloads a file of at most `most` bytes, and tells how many are there. It takes as long as it
/// takes: call it off the main thread. What nobody asked for waits while the connection is to be
/// spared.
pub fn fetch(
    address: &str,
    to: &Path,
    most: u64,
    is_asked: bool,
    progress: impl Fn(u64) + Sync,
) -> Result<()> {
    let (address, path) = (CString::new(address)?, plain(to)?);
    let mut heard = Heard {
        progress: &progress,
        reason: String::new(),
    };
    // SAFETY: Everything outlives the call, which does not return before the last progress.
    let is_there = unsafe {
        snipeek_fetch(
            address.as_ptr(),
            path.as_ptr(),
            most.min(i64::MAX as u64) as i64,
            is_asked,
            (&raw mut heard).cast(),
            progressed,
            failed,
        )
    };
    ensure!(is_there, "{} from {address:?}", heard.reason);
    Ok(())
}

/// Whether a text was signed with the other half of an Ed25519 key.
pub fn is_signed(text: &[u8], signature: &[u8; 64], key: &[u8; 32]) -> bool {
    // SAFETY: The lengths are those of what the pointers lead to.
    unsafe {
        snipeek_is_signed(
            text.as_ptr(),
            text.len() as isize,
            signature.as_ptr(),
            key.as_ptr(),
        )
    }
}

/// The SHA-256 of a file.
pub fn digest(path: &Path) -> Result<[u8; 32]> {
    let mut digest = [0; 32];
    // SAFETY: It writes the 32 bytes of a digest.
    let is_read = unsafe { snipeek_digest(plain(path)?.as_ptr(), digest.as_mut_ptr()) };
    ensure!(is_read, "{} cannot be read", path.display());
    Ok(digest)
}

fn run(command: &mut Command) -> Result<String> {
    let output = command.stdin(Stdio::null()).output()?;
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr);
        bail!("{:?} fails: {}", command.get_program(), reason.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Unpacks a zip file with an app in it into a folder.
pub fn unpack(package: &Path, folder: &Path) -> Result<PathBuf> {
    run(Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .args([package, folder]))?;
    let entries = std::fs::read_dir(folder)?.filter_map(|entry| Some(entry.ok()?.path()));
    let mut apps = entries.filter(|path| path.extension().is_some_and(|end| end == "app"));
    apps.next().context("there is no app in the package")
}

/// Makes sure that an app is whole and the one it should be.
pub fn check(app: &Path, identifier: &str, version: &str) -> Result<()> {
    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(format!("-R=identifier \"{identifier}\""))
        .arg(app))?;
    let found = run(Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw"])
        .arg(app.join("Contents/Info.plist")))?;
    ensure!(found == version, "it is version {found}, not {version}");
    Ok(())
}

/// What the running app says about itself, or nothing for a bare executable.
pub fn info(name: &str) -> Option<String> {
    let value = NSBundle::mainBundle().objectForInfoDictionaryKey(&NSString::from_str(name))?;
    Some(value.downcast::<NSString>().ok()?.to_string())
}

/// The app that is running, or nothing for a bare executable.
pub fn running_app() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let app = executable.ancestors().nth(3)?;
    let is_app = app.extension().is_some_and(|end| end == "app");
    is_app.then(|| app.to_owned())
}

/// Whether an app can be replaced where it is. It cannot on a disk image, or where the system runs a
/// copy of an app that was just downloaded.
pub fn can_replace(app: &Path) -> bool {
    let files = NSFileManager::defaultManager();
    let is_writable = |path: &Path| {
        let path = NSString::from_str(&path.to_string_lossy());
        files.isWritableFileAtPath(&path)
    };
    is_writable(app) && app.parent().is_some_and(is_writable)
}

/// Puts a copy of `new` where `old` is. That stays whole if anything goes wrong.
pub fn replace(old: &Path, new: &Path) -> Result<()> {
    let (from, to) = (plain(new)?, plain(old)?);
    let mut heard = Heard {
        progress: &|_| {},
        reason: String::new(),
    };
    // SAFETY: Everything outlives the call.
    let is_done =
        unsafe { snipeek_replace(to.as_ptr(), from.as_ptr(), (&raw mut heard).cast(), failed) };
    ensure!(
        is_done,
        "{} stays as it is: {}",
        old.display(),
        heard.reason
    );
    Ok(())
}

/// Opens an app as soon as this one has quit. The named variables are handed on if they are set.
pub fn open_after_quitting(app: &Path, variables: &[&str]) -> Result<()> {
    // `open` right away would only bring the running app forward.
    const WAIT: &str = r#"while kill -0 "$0" 2>/dev/null; do sleep 0.1; done; exec open "$@""#;
    let mut command = Command::new("/bin/sh");
    command.args(["-c", WAIT, &std::process::id().to_string()]);
    for name in variables {
        if let Ok(value) = std::env::var(name) {
            command.args(["--env", &format!("{name}={value}")]);
        }
    }
    command
        .arg(app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

/// The version of macOS, such as 26 and 1.
pub fn system_version() -> (u32, u32) {
    let version = NSProcessInfo::processInfo().operatingSystemVersion();
    (version.majorVersion as u32, version.minorVersion as u32)
}
