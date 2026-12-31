// 为更新签名。Snipeek 只安装签名正确的新版本。
//
//   swift scripts/sign.swift new
//       生成密钥，第一行是私钥，第二行是公钥
//   swift scripts/sign.swift sign <安装包> <版本> <最低系统> <公钥>
//       在安装包旁边生成 newest，私钥取自环境变量 SNIPEEK_UPDATE_SECRET

import CryptoKit
import Foundation

func fail(_ reason: String) -> Never {
    FileHandle.standardError.write(Data((reason + "\n").utf8))
    exit(1)
}

func hex(_ data: some Sequence<UInt8>) -> String {
    data.map { String(format: "%02x", $0) }.joined()
}

let arguments = Array(CommandLine.arguments.dropFirst())
switch (arguments.first, arguments.count) {
case ("new", 1):
    let key = Curve25519.Signing.PrivateKey()
    print(key.rawRepresentation.base64EncodedString())
    print(hex(key.publicKey.rawRepresentation))
case ("sign", 5):
    let secret = ProcessInfo.processInfo.environment["SNIPEEK_UPDATE_SECRET"] ?? ""
    guard
        let secret = Data(
            base64Encoded: secret.trimmingCharacters(in: .whitespacesAndNewlines)),
        let key = try? Curve25519.Signing.PrivateKey(rawRepresentation: secret)
    else { fail("SNIPEEK_UPDATE_SECRET 中没有私钥") }
    guard hex(key.publicKey.rawRepresentation) == arguments[4] else {
        fail("私钥和 assets/Info.plist 中的公钥不是一对")
    }
    let package = URL(fileURLWithPath: arguments[1])
    guard let data = try? Data(contentsOf: package) else { fail("\(package.path) 无法读取") }
    let release: [String: Any] = [
        "version": arguments[2], "system": arguments[3], "package": package.lastPathComponent,
        "size": data.count, "digest": hex(SHA256.hash(data: data)),
    ]
    let text = try JSONSerialization.data(
        withJSONObject: release, options: [.prettyPrinted, .sortedKeys])
    let signature = try key.signature(for: text)
    let file = package.deletingLastPathComponent().appendingPathComponent("newest")
    try (Data((hex(signature) + "\n").utf8) + text).write(to: file)
    print(file.path)
default:
    fail("用法见 scripts/sign.swift 开头")
}
