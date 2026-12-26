// Translation is open to Swift only. This hands it to Rust as a plain C function.
import Foundation
import NaturalLanguage
import Translation

public typealias Reply = @convention(c) (UnsafeMutableRawPointer, Int32, UnsafePointer<CChar>) -> Void

private struct Request: @unchecked Sendable {
    let context: UnsafeMutableRawPointer
    let reply: Reply
}

/// Replies once with a status and a text: 0 and the translation, 1 and the language that has to
/// be downloaded first, 2 and the language that is not supported, or 3 and what went wrong.
@_cdecl("snipeek_translate")
public func snipeekTranslate(
    _ text: UnsafePointer<CChar>, _ target: UnsafePointer<CChar>,
    _ context: UnsafeMutableRawPointer, _ reply: @escaping Reply
) {
    let text = String(cString: text)
    var target = Locale.Language(identifier: String(cString: target))
    let request = Request(context: context, reply: reply)
    let recognizer = NLLanguageRecognizer()
    recognizer.processString(text)
    let source = Locale.Language(identifier: recognizer.dominantLanguage?.rawValue ?? "en")
    if source.languageCode == target.languageCode {
        // Text that is in the reader's language already is wanted in English.
        target = Locale.Language(identifier: source.languageCode == .english ? "zh-Hans" : "en")
    }
    Task { [target] in
        var (status, answer): (Int32, String)
        switch await LanguageAvailability().status(from: source, to: target) {
        case .installed:
            do {
                let session = TranslationSession(installedSource: source, target: target)
                (status, answer) = (0, try await session.translate(text).targetText)
            } catch {
                (status, answer) = (3, error.localizedDescription)
            }
        case .supported: (status, answer) = (1, source.minimalIdentifier)
        default: (status, answer) = (2, source.minimalIdentifier)
        }
        answer.withCString { request.reply(request.context, status, $0) }
    }
}
