//! Translation answers through the main thread, which the usual test runner keeps busy. This one
//! leaves it free.

use std::time::Duration;

use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
use snipeek_platform::translate::{
    Answer, Outcome, translate, translate_all, translate_all_in_view, translate_in_view,
};

fn main() {
    let task = std::thread::spawn(|| {
        futures::executor::block_on(async {
            let there = translate("The window is open.", "zh-Hans").await;
            let back = translate("窗户开着。", "zh-Hans").await;
            // As before macOS 26.
            let in_view = translate_in_view("The door is closed.", "zh-Hans").await;
            many().await;
            [there, back, in_view]
        })
    });
    for _ in 0..200 {
        // SAFETY: The mode is a constant of the system.
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.1, false);
        if task.is_finished() {
            let outcomes = task.join().expect("the translations finish");
            println!("translation: {outcomes:?}");
            for outcome in outcomes {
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

/// A screen has texts in more than one language, and labels too short to tell.
async fn many() {
    let texts = [
        "The window is open and the light is on.",
        "设置",
        "Cancel",
        "42",
        "这一句已经是中文了。",
    ]
    .map(String::from);
    for in_view in [false, true] {
        let answers = match in_view {
            false => translate_all(&texts, None, "zh-Hans"),
            true => translate_all_in_view(&texts, None, "zh-Hans"),
        };
        let mut found = vec![None; texts.len()];
        while let Ok(answer) = answers.recv().await {
            match answer {
                Answer::Languages(from, to) => {
                    assert_eq!((from.as_str(), to.as_str()), ("en", "zh"));
                }
                Answer::Text(index, outcome) => {
                    assert!(found[index].replace(outcome).is_none(), "one answer each");
                }
            }
        }
        println!("many: {found:?}");
        for (index, outcome) in found.into_iter().enumerate() {
            match outcome.expect("every text has an answer") {
                Outcome::Translated(text) => assert!(matches!(index, 0 | 2) && !text.is_empty()),
                Outcome::Same => assert!(matches!(index, 1 | 3 | 4), "{index}"),
                Outcome::NotInstalled(language) => println!("skipped: no {language} here"),
                other => panic!("{other:?}"),
            }
        }
    }
    // A page the user can read already is wanted in another language.
    let own = translate_all(&texts[4..], None, "zh-Hans");
    let languages = Answer::Languages("zh".into(), "en".into());
    assert_eq!(own.recv().await, Ok(languages));
}
