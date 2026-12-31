//! The keys of the system's own screenshots, which belong to this app while it runs.
//!
//! macOS has no public way to turn them off. The one used here is looked up when it is needed, so
//! that a system without it only lacks this feature. It lasts until the next login and leaves the
//! settings of the user as they are.

use std::ffi::{CStr, c_char, c_void};
use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use objc2_core_graphics::CGEventFlags;
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSUserDefaults};

use crate::hotkeys;

/// The numbers the system has for its screenshots: the screen and a part of it, as a file and on
/// the clipboard, the Touch Bar in both ways, and the bar with all of them.
const SCREENSHOTS: [i32; 7] = [28, 29, 30, 31, 181, 182, 184];

/// What the program is started with to give keys back that an earlier run of it had.
pub const GIVE_BACK: &str = "--give-keys-back";

static LEFT_ALONE: AtomicBool = AtomicBool::new(false);

/// Makes everything here do nothing, for trials that must not change how the Mac works.
pub fn leave_alone() {
    LEFT_ALONE.store(true, Ordering::Relaxed);
}

struct System {
    is_on: unsafe extern "C" fn(i32) -> bool,
    turn: unsafe extern "C" fn(i32, bool) -> i32,
    keys: unsafe extern "C" fn(i32, *mut u16, *mut u16, *mut u32) -> i32,
}

impl System {
    fn new() -> Option<Self> {
        unsafe extern "C" {
            fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
        }
        /// Every library that is loaded.
        const ANY: *mut c_void = -2isize as *mut c_void;
        let find = |name: &CStr| {
            // SAFETY: The name ends with a zero.
            let found = unsafe { dlsym(ANY, name.as_ptr()) };
            (!found.is_null()).then_some(found)
        };
        let is_on = find(c"CGSIsSymbolicHotKeyEnabled")?;
        let turn = find(c"CGSSetSymbolicHotKeyEnabled")?;
        let keys = find(c"CGSGetSymbolicHotKeyValue")?;
        // SAFETY: These are functions with these arguments.
        unsafe {
            Some(Self {
                is_on: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(i32) -> bool>(is_on),
                turn: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(i32, bool) -> i32>(
                    turn,
                ),
                keys: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(i32, *mut u16, *mut u16, *mut u32) -> i32,
                >(keys),
            })
        }
    }

    fn is_on(&self, id: i32) -> bool {
        // SAFETY: It takes any number.
        unsafe { (self.is_on)(id) }
    }

    fn turn(&self, id: i32, on: bool) -> Result<()> {
        // SAFETY: It takes any number.
        let failed = unsafe { (self.turn)(id, on) };
        anyhow::ensure!(failed == 0, "the system keeps shortcut {id}: {failed}");
        Ok(())
    }

    /// The keys of one of the system's shortcuts, written like ours.
    fn keys(&self, id: i32) -> Option<String> {
        let (mut letter, mut code, mut held) = (0, 0, 0);
        // SAFETY: The pointers are valid.
        let failed = unsafe { (self.keys)(id, &mut letter, &mut code, &mut held) };
        let held = CGEventFlags(u64::from(held));
        (failed == 0).then(|| hotkeys::name(code, held))?
    }
}

/// Whether the user has a shortcut turned on in the settings of the system, whatever is made of
/// it now. Only what was ever changed is written there.
fn is_wanted(id: i32) -> bool {
    let entry = || {
        let domain = NSString::from_str("com.apple.symbolichotkeys");
        let all = NSUserDefaults::standardUserDefaults().persistentDomainForName(&domain)?;
        let all = all.objectForKey(&NSString::from_str("AppleSymbolicHotKeys"))?;
        let all = all.downcast::<NSDictionary>().ok()?;
        let entry = all.objectForKey(&NSString::from_str(&id.to_string()))?;
        let entry = entry.downcast::<NSDictionary>().ok()?;
        let on = entry.objectForKey(&NSString::from_str("enabled"))?;
        Some(on.downcast::<NSNumber>().ok()?.as_bool())
    };
    entry().unwrap_or(true)
}

/// Whether this version of macOS lets its keys be taken.
pub fn can_be_taken() -> bool {
    LEFT_ALONE.load(Ordering::Relaxed) || System::new().is_some()
}

/// Whether the system takes a screenshot with any of these keys now.
pub fn are_on(keys: &[&str]) -> bool {
    !LEFT_ALONE.load(Ordering::Relaxed)
        && System::new().is_some_and(|system| {
            let is_among = |id| system.keys(id).is_some_and(|own| keys.contains(&&*own));
            SCREENSHOTS
                .into_iter()
                .any(|id| system.is_on(id) && is_among(id))
        })
}

/// Keys the system does without. It gets them back when this is dropped, or right after this app
/// has ended in whatever way.
pub struct Taken {
    ids: Vec<i32>,
    keeper: Option<Child>,
}

impl Taken {
    /// Takes these keys from the system's screenshots. Other shortcuts of the system stay, as do
    /// screenshots the user has on other keys.
    pub fn new(keys: &[&str]) -> Result<Self> {
        if LEFT_ALONE.load(Ordering::Relaxed) {
            return Ok(Self {
                ids: Vec::new(),
                keeper: None,
            });
        }
        let system = System::new().context("this macOS does not give its keys away")?;
        let is_among = |id: &i32| system.keys(*id).is_some_and(|own| keys.contains(&&*own));
        let ids = SCREENSHOTS.into_iter().filter(is_among);
        // Those that are on are taken whatever the settings say, or they would seem lost for good.
        let ids = ids.filter(|id| is_wanted(*id) || system.is_on(*id));
        let ids: Vec<i32> = ids.collect();
        // Whoever gives them back comes first, or they could be lost in between.
        let keeper = (!ids.is_empty()).then(|| keeper(&ids)).transpose()?;
        let taken = Self { ids, keeper };
        taken.hold()?;
        Ok(taken)
    }

    /// Takes them once more, as the system turns them on again when its settings change.
    pub fn hold(&self) -> Result<()> {
        let Some(system) = System::new().filter(|_| !self.ids.is_empty()) else {
            return Ok(());
        };
        let on = self.ids.iter().filter(|id| system.is_on(**id));
        on.copied().try_for_each(|id| system.turn(id, false))
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        if let Some(mut keeper) = self.keeper.take() {
            // It must not give them back once another run of the app has them.
            let _ = keeper.kill();
            let _ = keeper.wait();
        }
        give_back(&self.ids);
    }
}

/// Turns shortcuts of the system on again, except for those the user has turned off since.
fn give_back(ids: &[i32]) {
    let Some(system) = System::new() else { return };
    for id in ids.iter().filter(|id| is_wanted(**id)) {
        if let Err(error) = system.turn(*id, true) {
            eprintln!("{error:#}");
        }
    }
}

/// Does what the keeper asks for with [`GIVE_BACK`] and the numbers after it.
pub fn give_back_named(ids: impl Iterator<Item = String>) {
    let ids: Vec<i32> = ids.filter_map(|id| id.parse().ok()).collect();
    give_back(&ids);
}

/// Starts a small process that waits for the end of this one, even if it is a crash, and then
/// gives the keys back.
fn keeper(ids: &[i32]) -> io::Result<Child> {
    // Nothing is ever written to it, so there is only the end to read, which comes when the last
    // one who could write is gone. Until then it sleeps.
    const WAIT: &str = r#"read -r _; exec "$0" "$@""#;
    Command::new("/bin/sh")
        .args(["-c", WAIT])
        .arg(std::env::current_exe()?)
        .arg(GIVE_BACK)
        .args(ids.iter().map(i32::to_string))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // What ends this process and all that belongs to it must not end that one.
        .process_group(0)
        .spawn()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_tells_the_keys_of_its_screenshots() {
        let system = System::new().expect("macOS has these functions");
        let keys = SCREENSHOTS.map(|id| system.keys(id));
        println!("{keys:?}");
        assert!(keys.iter().any(Option::is_some));
        assert!(can_be_taken());
        assert!(!are_on(&["ctrl+alt+shift+cmd+F20"]));
    }

    #[test]
    fn keys_of_nothing_are_taken_without_a_keeper() {
        let taken = Taken::new(&["ctrl+alt+shift+cmd+F20"]).unwrap();
        assert!(taken.ids.is_empty() && taken.keeper.is_none());
    }
}
