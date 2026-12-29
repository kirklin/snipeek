//! Builds the Swift part and links it in.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    const SOURCE: &str = "swift/translate.swift";
    println!("cargo:rerun-if-changed={SOURCE}");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        _ => "x86_64",
    };
    let oldest = std::env::var("MACOSX_DEPLOYMENT_TARGET").expect(".cargo/config.toml sets it");
    let library = out.join("libsnipeek_translate.a");
    let status = Command::new("xcrun")
        .args([
            "swiftc",
            "-O",
            "-parse-as-library",
            "-emit-library",
            "-static",
        ])
        .args([
            "-module-name",
            "SnipeekTranslate",
            "-target",
            &format!("{arch}-apple-macosx{oldest}"),
        ])
        .arg("-o")
        .arg(&library)
        .arg(SOURCE)
        .status()
        .expect("swiftc runs, which needs Xcode or its command line tools");
    assert!(status.success(), "the Swift part does not compile");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=snipeek_translate");
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
    let sdk = Command::new("xcrun")
        .args(["--show-sdk-path"])
        .output()
        .expect("xcrun runs")
        .stdout;
    let sdk = String::from_utf8(sdk).expect("a path");
    println!(
        "cargo:rustc-link-search=native={}/usr/lib/swift",
        sdk.trim()
    );
    for framework in ["Translation", "NaturalLanguage", "SwiftUI", "AppKit"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
