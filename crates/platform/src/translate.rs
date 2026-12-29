//! Translating text with the system, on this Mac only.

use std::ffi::{CStr, CString, c_char, c_int, c_void};

use async_channel::Sender;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Translated(String),
    /// The language must be downloaded in System Settings first.
    NotInstalled(String),
    NotSupported(String),
    Failed(String),
}

type Reply = extern "C" fn(*mut c_void, c_int, *const c_char);

unsafe extern "C" {
    fn snipeek_translate(
        text: *const c_char,
        target: *const c_char,
        in_view: bool,
        context: *mut c_void,
        reply: Reply,
    );
}

/// Translates a text to `target`, a language tag like `zh-Hans`, or to English when it is in
/// that language already.
pub async fn translate(text: &str, target: &str) -> Outcome {
    ask(text, target, false).await
}

/// Translates the way that is the only one before macOS 26, on any system, to try it out.
#[doc(hidden)]
pub async fn translate_in_view(text: &str, target: &str) -> Outcome {
    ask(text, target, true).await
}

async fn ask(text: &str, target: &str, in_view: bool) -> Outcome {
    let text = CString::new(text.replace('\0', "")).expect("no zero bytes are left");
    let Ok(target) = CString::new(target) else {
        return Outcome::NotSupported(target.into());
    };
    let (sender, receiver) = async_channel::bounded::<Outcome>(1);
    let context = Box::into_raw(Box::new(sender)).cast();
    // SAFETY: The texts are copied before the call returns, and the reply, which comes exactly
    // once, takes the sender back.
    unsafe { snipeek_translate(text.as_ptr(), target.as_ptr(), in_view, context, answered) };
    receiver
        .recv()
        .await
        .unwrap_or_else(|_| Outcome::Failed(String::new()))
}

extern "C" fn answered(context: *mut c_void, status: c_int, text: *const c_char) {
    // SAFETY: `context` is the sender `translate` gave away and `text` a string that lives as
    // long as this call.
    let (sender, text) = unsafe {
        (
            Box::from_raw(context.cast::<Sender<Outcome>>()),
            CStr::from_ptr(text).to_string_lossy(),
        )
    };
    let outcome = match status {
        0 => Outcome::Translated(text.into_owned()),
        1 => Outcome::NotInstalled(text.into_owned()),
        2 => Outcome::NotSupported(text.into_owned()),
        _ => Outcome::Failed(text.into_owned()),
    };
    let _ = sender.try_send(outcome);
}
