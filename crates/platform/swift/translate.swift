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
                    let found = Found()
                    try await InView.run(from: source, to: target) { session in
                        await found.set(try await session.translate(text).targetText)
                    }
                    (status, answer) = (0, await found.text)
                }
            } catch {
                (status, answer) = (3, error.localizedDescription)
            }
        case .supported: (status, answer) = (1, await missing(source, target).minimalIdentifier)
        default: (status, answer) = (2, source.minimalIdentifier)
        }
        answer.withCString { request.reply(request.context, status, $0) }
    }
}

public typealias Answer = @convention(c) (
    UnsafeMutableRawPointer, Int32, Int32, UnsafePointer<CChar>
) -> Void

private struct Batch: @unchecked Sendable {
    let context: UnsafeMutableRawPointer
    let answer: Answer

    func send(_ index: Int, _ status: Int32, _ text: String) {
        text.withCString { answer(context, Int32(index), status, $0) }
    }
}

/// Translates many texts, each from its own language, and answers for each as soon as it is done with
/// its index, a status and a text as above, or with status 4 when it is in the wanted language
/// already. Before that comes index -2 with the main languages, like `en>zh-Hans`, and in the end -1.
///
/// Without a `target`, texts are translated to what the user `reads`, or to another language when
/// next to all of them are in that one.
@_cdecl("snipeek_translate_all")
public func snipeekTranslateAll(
    _ texts: UnsafePointer<UnsafePointer<CChar>>, _ count: Int32,
    _ target: UnsafePointer<CChar>, _ reads: UnsafePointer<CChar>, _ inView: Bool,
    _ context: UnsafeMutableRawPointer, _ answer: @escaping Answer
) {
    let texts = (0..<Int(count)).map { String(cString: texts[$0]) }
    let batch = Batch(context: context, answer: answer)
    let (wanted, reads) = (String(cString: target), String(cString: reads))
    Task.detached {
        let sources = Languages.of(texts)
        let target = Languages.target(wanted, for: reads, texts, sources)
        var groups: [String: [Int]] = [:]
        for (index, source) in sources.enumerated() {
            if let source, source.languageCode != target.languageCode {
                groups[source.minimalIdentifier, default: []].append(index)
            } else {
                batch.send(index, 4, "")
            }
        }
        let size = { (group: [Int]) in group.reduce(0) { $0 + texts[$1].count } }
        // The language with the most text comes first.
        let order = groups.sorted { size($0.value) > size($1.value) }
        let main = order.first?.key ?? target.minimalIdentifier
        batch.send(-2, 0, "\(main)>\(target.minimalIdentifier)")
        for (language, group) in order {
            await translate(
                texts, group, from: Locale.Language(identifier: language), to: target,
                inView: inView, batch)
        }
        batch.send(-1, 0, "")
    }
}

private func translate(
    _ texts: [String], _ group: [Int], from source: Locale.Language, to target: Locale.Language,
    inView: Bool, _ batch: Batch
) async {
    let refuse = { (rest: [Int], status: Int32, reason: String) in
        rest.forEach { batch.send($0, status, reason) }
    }
    switch await availability(from: source, to: target) {
    case .installed: break
    case .supported: return refuse(group, 1, await missing(source, target).minimalIdentifier)
    default: return refuse(group, 2, source.minimalIdentifier)
    }
    let done = Done()
    let work: @Sendable (TranslationSession) async throws -> Void = { session in
        let requests = group.map {
            TranslationSession.Request(sourceText: texts[$0], clientIdentifier: String($0))
        }
        for try await response in session.translate(batch: requests) {
            guard let index = response.clientIdentifier.flatMap(Int.init) else { continue }
            if await done.add(index) { batch.send(index, 0, response.targetText) }
        }
    }
    var reason = ""
    do {
        if #available(macOS 26.0, *), !inView {
            try await work(TranslationSession(installedSource: source, target: target))
        } else {
            try await InView.run(from: source, to: target, work)
        }
    } catch {
        reason = error.localizedDescription
    }
    // Whatever goes wrong, every text gets an answer, and only one.
    refuse(await done.close(of: group), 3, reason)
}

/// Which of two languages has to be downloaded. One that can be translated to from any other is there.
private func missing(_ source: Locale.Language, _ target: Locale.Language) async -> Locale.Language {
    let available = LanguageAvailability()
    for other in await available.supportedLanguages where other.languageCode != target.languageCode {
        if await available.status(from: other, to: target) == .installed { return source }
    }
    return target
}

/// Which texts of a batch have their answer.
private actor Done {
    private var indices: Set<Int> = []
    private var isClosed = false

    func add(_ index: Int) -> Bool { !isClosed && indices.insert(index).inserted }

    func close(of all: [Int]) -> [Int] {
        isClosed = true
        return all.filter { !indices.contains($0) }
    }
}

/// Finds out which languages the texts of a screen are in. A word or two says little about that, so
/// short texts are taken to be in the language of the others that are written alike.
private enum Languages {
    private enum Script { case chinese, japanese, korean, latin, other, none }

    static func of(_ texts: [String]) -> [Locale.Language?] {
        let scripts = texts.map(script)
        let all = { (script: Script) in
            zip(texts, scripts).filter { $0.1 == script }.map(\.0).joined(separator: "\n")
        }
        let latin = guess(all(.latin), least: 0) ?? "en"
        // Japanese that is written without kana looks like Chinese.
        let (han, kana) = (all(.chinese), all(.japanese))
        let isJapanese = kana.count * 2 > han.count
        let chinese = isJapanese ? "ja" : (guess(han, least: 0).flatMap { $0.hasPrefix("zh") ? $0 : nil } ?? "zh-Hans")
        return zip(texts, scripts).map { text, script in
            let tag: String? = switch script {
            case .chinese: chinese
            case .japanese: "ja"
            case .korean: "ko"
            case .latin: text.count < 24 ? latin : guess(text, least: 0.85) ?? latin
            case .other: guess(text, least: 0)
            case .none: nil
            }
            return tag.map { Locale.Language(identifier: $0) }
        }
    }

    static func target(
        _ wanted: String, for reads: String, _ texts: [String], _ sources: [Locale.Language?]
    ) -> Locale.Language {
        if !wanted.isEmpty { return Locale.Language(identifier: wanted) }
        let own = Locale.Language(identifier: reads)
        var (known, foreign) = (0, 0)
        for (text, source) in zip(texts, sources) {
            guard let source else { continue }
            if source.languageCode == own.languageCode {
                known += text.count
            } else {
                foreign += text.count
            }
        }
        if known <= foreign * 8 { return own }
        return Locale.Language(identifier: own.languageCode == .english ? "zh-Hans" : "en")
    }

    private static func guess(_ text: String, least: Double) -> String? {
        let recognizer = NLLanguageRecognizer()
        recognizer.processString(text)
        guard let best = recognizer.languageHypotheses(withMaximum: 1).first, best.value >= least
        else { return nil }
        return best.key.rawValue
    }

    private static func script(_ text: String) -> Script {
        var (han, kana, hangul, latin, other) = (0, 0, 0, 0, 0)
        for letter in text.unicodeScalars where letter.properties.isAlphabetic {
            switch letter.value {
            case 0x3040...0x30FF, 0x31F0...0x31FF, 0xFF66...0xFF9D: kana += 1
            case 0x2E80...0x9FFF, 0xF900...0xFAFF, 0x20000...0x3FFFF: han += 1
            case 0x1100...0x11FF, 0x3130...0x318F, 0xAC00...0xD7AF: hangul += 1
            case ..<0x250, 0x1E00...0x1EFF: latin += 1
            default: other += 1
            }
        }
        // One of these stands for about as much as a few letters.
        let (east, west) = ((han + kana + hangul) * 3, latin + other)
        if east == 0 && west == 0 { return .none }
        if east < west { return latin >= other ? .latin : .other }
        if hangul > han + kana { return .korean }
        return kana * 6 > han ? .japanese : .chinese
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

private actor Found {
    var text = ""
    func set(_ text: String) { self.text = text }
}

private struct NoAnswer: LocalizedError {
    var errorDescription: String? { "the system did not answer" }
}

/// Works with a session the way macOS 15 knows, where only views are given one: in a window of one
/// point that nobody sees.
@MainActor
private final class InView {
    typealias Work = @Sendable (TranslationSession) async throws -> Void

    private static let patience = Duration.seconds(30)

    private let window: NSPanel
    private var waiting: CheckedContinuation<Void, any Error>?
    private var timer: Task<Void, Never>?

    static func run(
        from source: Locale.Language, to target: Locale.Language, _ work: @escaping Work
    ) async throws {
        let view = InView()
        defer { view.window.close() }
        try await withCheckedThrowingContinuation { waiting in
            view.waiting = waiting
            view.start(from: source, to: target, work)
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
        from source: Locale.Language, to target: Locale.Language, _ work: @escaping Work
    ) {
        let task = Color.clear.translationTask(source: source, target: target) { session in
            do {
                try await work(session)
                self.finish(.success(()))
            } catch {
                self.finish(.failure(error))
            }
        }
        window.contentView = NSHostingView(rootView: task)
        window.orderFrontRegardless()
        timer = Task {
            try? await Task.sleep(for: Self.patience)
            self.finish(.failure(NoAnswer()))
        }
    }

    /// Answers once. What comes later, such as the end of the patience, does nothing.
    private func finish(_ result: Result<Void, any Error>) {
        waiting?.resume(with: result)
        waiting = nil
        timer?.cancel()
    }
}
