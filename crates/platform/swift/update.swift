// What it takes to put a new version of the app in place of this one.

import CryptoKit
import Foundation

public typealias Progress = @convention(c) (UnsafeMutableRawPointer, Int64) -> Void
public typealias Failure = @convention(c) (UnsafeMutableRawPointer, UnsafePointer<CChar>) -> Void

/// Downloads a file of at most `most` bytes to a path and returns when it is there. What nobody
/// asked for is left for later while the connection is to be spared.
@_cdecl("snipeek_fetch")
public func snipeekFetch(
    _ address: UnsafePointer<CChar>, _ path: UnsafePointer<CChar>, _ most: Int64, _ isAsked: Bool,
    _ context: UnsafeMutableRawPointer, _ progress: @escaping Progress, _ failure: Failure
) -> Bool {
    let fail = { (reason: String) in
        reason.withCString { failure(context, $0) }
        return false
    }
    guard let address = URL(string: String(cString: address)) else { return fail("no address") }
    let configuration = URLSessionConfiguration.ephemeral
    configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
    configuration.timeoutIntervalForRequest = 30
    configuration.timeoutIntervalForResource = 1800
    configuration.allowsConstrainedNetworkAccess = isAsked
    let download = Download(to: URL(fileURLWithPath: String(cString: path)), most: most) {
        progress(context, $0)
    }
    let session = URLSession(configuration: configuration, delegate: download, delegateQueue: nil)
    session.downloadTask(with: address).resume()
    download.done.wait()
    session.finishTasksAndInvalidate()
    return download.reason.map(fail) ?? true
}

private final class Download: NSObject, URLSessionDownloadDelegate {
    let done = DispatchSemaphore(value: 0)
    /// Why there is no file. Only read after `done`.
    private(set) var reason: String?
    private let path: URL
    private let most: Int64
    private let progress: (Int64) -> Void

    init(to path: URL, most: Int64, progress: @escaping (Int64) -> Void) {
        (self.path, self.most, self.progress) = (path, most, progress)
    }

    func urlSession(
        _: URLSession, downloadTask task: URLSessionDownloadTask, didWriteData _: Int64,
        totalBytesWritten written: Int64, totalBytesExpectedToWrite _: Int64
    ) {
        if written > most {
            reason = "it is larger than it should be"
            task.cancel()
        } else {
            progress(written)
        }
    }

    func urlSession(
        _: URLSession, downloadTask task: URLSessionDownloadTask, didFinishDownloadingTo file: URL
    ) {
        if let status = (task.response as? HTTPURLResponse)?.statusCode, status != 200 {
            reason = "the server answers \(status)"
            return
        }
        // The file is gone once this returns.
        do {
            try? FileManager.default.removeItem(at: path)
            try FileManager.default.moveItem(at: file, to: path)
        } catch {
            reason = error.localizedDescription
        }
    }

    func urlSession(_: URLSession, task _: URLSessionTask, didCompleteWithError error: Error?) {
        reason = reason ?? error?.localizedDescription
        done.signal()
    }
}

/// Whether a text was signed with the other half of a key, both as Ed25519 has them.
@_cdecl("snipeek_is_signed")
public func snipeekIsSigned(
    _ text: UnsafePointer<UInt8>, _ count: Int, _ signature: UnsafePointer<UInt8>,
    _ key: UnsafePointer<UInt8>
) -> Bool {
    let key = try? Curve25519.Signing.PublicKey(rawRepresentation: Data(bytes: key, count: 32))
    let (text, signature) = (Data(bytes: text, count: count), Data(bytes: signature, count: 64))
    return key?.isValidSignature(signature, for: text) ?? false
}

/// Writes the 32 bytes of the SHA-256 of a file.
@_cdecl("snipeek_digest")
public func snipeekDigest(_ path: UnsafePointer<CChar>, _ digest: UnsafeMutablePointer<UInt8>) -> Bool {
    let path = URL(fileURLWithPath: String(cString: path))
    guard let data = try? Data(contentsOf: path, options: .mappedIfSafe) else { return false }
    for (index, byte) in SHA256.hash(data: data).enumerated() { digest[index] = byte }
    return true
}

/// Puts a copy of one app where another is. That one stays whole if anything goes wrong.
@_cdecl("snipeek_replace")
public func snipeekReplace(
    _ old: UnsafePointer<CChar>, _ new: UnsafePointer<CChar>,
    _ context: UnsafeMutableRawPointer, _ failure: Failure
) -> Bool {
    let (old, new) = (
        URL(fileURLWithPath: String(cString: old)), URL(fileURLWithPath: String(cString: new))
    )
    let files = FileManager.default
    do {
        // A folder on the same disk, from where moving takes no time.
        let folder = try files.url(
            for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: old, create: true)
        defer { try? files.removeItem(at: folder) }
        let copy = folder.appendingPathComponent(old.lastPathComponent)
        try files.copyItem(at: new, to: copy)
        _ = try files.replaceItemAt(old, withItemAt: copy, options: .usingNewMetadataOnly)
        return true
    } catch {
        error.localizedDescription.withCString { failure(context, $0) }
        return false
    }
}
