// Translation is open to Swift only. This hands it to Rust as a plain C function.
import AppKit
import NaturalLanguage
import SwiftUI
import Translation

public typealias Reply = @convention(c) (UnsafeMutableRawPointer, Int32, UnsafePointer<CChar>) -> Void

private struct Request: @unchecked Sendable {
    let context: UnsafeMutableRawPointer
    let reply: Reply
}

/// Replies once with a status and a text: 0 and the translation, 1 and the language that has to
/// be downloaded first, 2 and the language that is not supported, or 3 and what went wrong.
/// Before macOS 26 it always goes through a view, later only when `inView` asks for it.
@_cdecl("snipeek_translate")
public func snipeekTranslate(
    _ text: UnsafePointer<CChar>, _ target: UnsafePointer<CChar>, _ inView: Bool,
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
        switch await availability(from: source, to: target) {
        case .installed:
            do {
                if #available(macOS 26.0, *), !inView {
                    let session = TranslationSession(installedSource: source, target: target)
                    (status, answer) = (0, try await session.translate(text).targetText)
                } else {
                    (status, answer) = (0, try await InView.translate(text, from: source, to: target))
                }
            } catch {
                (status, answer) = (3, error.localizedDescription)
            }
        case .supported: (status, answer) = (1, source.minimalIdentifier)
        default: (status, answer) = (2, source.minimalIdentifier)
        }
        answer.withCString { request.reply(request.context, status, $0) }
    }
}

/// Whether the system can translate. For a moment after it was asked for the first time it may say
/// that a language still has to be downloaded when it is there, so that answer is asked for again.
private func availability(
    from source: Locale.Language, to target: Locale.Language
) async -> LanguageAvailability.Status {
    for _ in 0..<4 {
        let status = await LanguageAvailability().status(from: source, to: target)
        if status != .supported { return status }
        try? await Task.sleep(for: .milliseconds(500))
    }
    return .supported
}

private struct NoAnswer: LocalizedError {
    var errorDescription: String? { "the system did not answer" }
}

/// Translates the way macOS 15 knows, where only views are given a session: in a window of one
/// point that nobody sees.
@MainActor
private final class InView {
    private static let patience = Duration.seconds(30)

    private let window: NSPanel
    private var waiting: CheckedContinuation<String, any Error>?
    private var timer: Task<Void, Never>?

    static func translate(
        _ text: String, from source: Locale.Language, to target: Locale.Language
    ) async throws -> String {
        let view = InView()
        defer { view.window.close() }
        return try await withCheckedThrowingContinuation { waiting in
            view.waiting = waiting
            view.start(text, from: source, to: target)
        }
    }

    private init() {
        // Windows need the application, which does nothing when there is one already.
        _ = NSApplication.shared
        window = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 1, height: 1),
            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.alphaValue = 0
        window.hasShadow = false
        window.ignoresMouseEvents = true
        window.hidesOnDeactivate = false
        window.isExcludedFromWindowsMenu = true
        window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
    }

    private func start(
        _ text: String, from source: Locale.Language, to target: Locale.Language
    ) {
        let work = Color.clear.translationTask(source: source, target: target) { session in
            do {
                self.finish(.success(try await session.translate(text).targetText))
            } catch {
                self.finish(.failure(error))
            }
        }
        window.contentView = NSHostingView(rootView: work)
        window.orderFrontRegardless()
        timer = Task {
            try? await Task.sleep(for: Self.patience)
            self.finish(.failure(NoAnswer()))
        }
    }

    /// Answers once. What comes later, such as the end of the patience, does nothing.
    private func finish(_ result: Result<String, any Error>) {
        waiting?.resume(with: result)
        waiting = nil
        timer?.cancel()
    }
}
