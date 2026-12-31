//! Translating text with the system, on this Mac only.

use std::ffi::{CStr, CString, c_char, c_int, c_void};

use async_channel::{Receiver, Sender};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Translated(String),
    /// The language must be downloaded in System Settings first.
    NotInstalled(String),
    NotSupported(String),
    Failed(String),
    /// It is in the wanted language already.
    Same,
}

/// What comes back while many texts are translated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The main languages, from which and to which.
    Languages(String, String),
    /// What became of the text with this index.
    Text(usize, Outcome),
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
    fn snipeek_translate_all(
        texts: *const *const c_char,
        count: c_int,
        target: *const c_char,
        reads: *const c_char,
        in_view: bool,
        context: *mut c_void,
        answer: extern "C" fn(*mut c_void, c_int, c_int, *const c_char),
    );
}

/// Translates many texts, each from its own language. The answers come one by one in any order, and
/// the channel closes after the last. Without a `target`, everything is translated to what the user
/// `reads`, or to another language when it is next to all in that.
pub fn translate_all(texts: &[String], target: Option<&str>, reads: &str) -> Receiver<Answer> {
    ask_all(texts, target, reads, false)
}

/// See [`translate_in_view`].
#[doc(hidden)]
pub fn translate_all_in_view(
    texts: &[String],
    target: Option<&str>,
    reads: &str,
) -> Receiver<Answer> {
    ask_all(texts, target, reads, true)
}

fn ask_all(texts: &[String], target: Option<&str>, reads: &str, in_view: bool) -> Receiver<Answer> {
    let plain = |text: &str| CString::new(text.replace('\0', "")).expect("no zero bytes are left");
    let texts: Vec<CString> = texts.iter().map(|text| plain(text)).collect();
    let pointers: Vec<*const c_char> = texts.iter().map(|text| text.as_ptr()).collect();
    let (target, reads) = (plain(target.unwrap_or_default()), plain(reads));
    let (sender, receiver) = async_channel::unbounded::<Answer>();
    let context = Box::into_raw(Box::new(sender)).cast();
    // SAFETY: The texts are copied before the call returns. The sender is only borrowed by the
    // answers until the last one, which comes exactly once and takes it back.
    unsafe {
        snipeek_translate_all(
            pointers.as_ptr(),
            pointers.len() as c_int,
            target.as_ptr(),
            reads.as_ptr(),
            in_view,
            context,
            answered_one,
        );
    }
    receiver
}

extern "C" fn answered_one(context: *mut c_void, index: c_int, status: c_int, text: *const c_char) {
    let sender = context.cast::<Sender<Answer>>();
    if index == -1 {
        // SAFETY: This is the last answer, and nothing uses the sender after it.
        drop(unsafe { Box::from_raw(sender) });
        return;
    }
    // SAFETY: `context` is the sender `ask_all` gave away, which lives until the last answer, and
    // `text` a string that lives as long as this call.
    let (sender, text) = unsafe { (&*sender, CStr::from_ptr(text).to_string_lossy()) };
    let answer = match usize::try_from(index) {
        Ok(index) => Answer::Text(index, outcome(status, text.into_owned())),
        Err(_) => {
            let (from, to) = text.split_once('>').unwrap_or((&text, ""));
            Answer::Languages(from.into(), to.into())
        }
    };
    let _ = sender.try_send(answer);
}

fn outcome(status: c_int, text: String) -> Outcome {
    match status {
        0 => Outcome::Translated(text),
        1 => Outcome::NotInstalled(text),
        2 => Outcome::NotSupported(text),
        4 => Outcome::Same,
        _ => Outcome::Failed(text),
    }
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
    let _ = sender.try_send(outcome(status, text.into_owned()));
}
