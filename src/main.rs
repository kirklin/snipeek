use snipeek_platform::system_keys;

fn main() {
    // An earlier run ended without giving the keys back that it had from the system.
    let mut arguments = std::env::args().skip(1);
    if arguments.next().as_deref() == Some(system_keys::GIVE_BACK) {
        return system_keys::give_back_named(arguments);
    }
    // Packaging does the slow part of the first recognition of text, so that nobody waits for it.
    if std::env::args().any(|argument| argument == "--prepare") {
        if let Err(error) = snipeek_platform::codes::prepare() {
            eprintln!("finding codes is not ready: {error:#}");
        }
        match snipeek_platform::ocr::prepare() {
            Ok(times) => println!("text recognition is ready after {times:.1?}"),
            Err(error) => eprintln!("text recognition is not ready: {error:#}"),
        }
        return;
    }
    // `--run capture` does at once what the shortcut would.
    let mut arguments = std::env::args().skip(1);
    let command = arguments
        .find(|argument| argument == "--run")
        .and_then(|_| arguments.next())
        .and_then(|id| snipeek_store::Command::from_id(&id));
    let application = gpui_platform::application();
    // Opening the app once more is how people look for a window it does not have.
    application.on_reopen(|cx| snipeek::app::run(snipeek_store::Command::Settings, cx));
    application.run(move |cx| {
        if let Err(error) = snipeek::app::start(cx) {
            eprintln!("Snipeek cannot start: {error:#}");
            cx.quit();
            return;
        }
        if let Some(command) = command {
            snipeek::app::run(command, cx);
        }
    });
}
