//! Translation answers through the main thread, which the usual test runner keeps busy. This one
//! leaves it free.

use std::time::Duration;

use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
use snipeek_platform::translate::{Outcome, translate};

fn main() {
    let task = std::thread::spawn(|| {
        futures::executor::block_on(async {
            let there = translate("The window is open.", "zh-Hans").await;
            let back = translate("窗户开着。", "zh-Hans").await;
            (there, back)
        })
    });
    for _ in 0..200 {
        // SAFETY: The mode is a constant of the system.
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.1, false);
        if task.is_finished() {
            let (there, back) = task.join().expect("the translations finish");
            println!("translation: {there:?}, {back:?}");
            for outcome in [there, back] {
                match outcome {
                    Outcome::Translated(text) => assert!(!text.is_empty()),
                    Outcome::NotInstalled(language) => println!("skipped: no {language} here"),
                    other => panic!("{other:?}"),
                }
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("translation did not answer");
}
