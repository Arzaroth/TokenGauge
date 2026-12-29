use std::{env, path::PathBuf, process::Command};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => panic!("unsupported macOS architecture: {other}"),
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Match the bundle's deployment target, including the Intel slice built
    // on Apple Silicon. Use the same selected toolchain for Swift and ld.
    let swift = Command::new("xcrun")
        .args(["--find", "swiftc"])
        .output()
        .unwrap();
    assert!(swift.status.success(), "xcrun could not locate swiftc");
    let swift = PathBuf::from(String::from_utf8(swift.stdout).unwrap().trim());
    let libs = swift.parent().unwrap().join("../lib/swift/macosx");
    let mut compiler = Command::new("xcrun");
    compiler.args(["--sdk", "macosx", "swiftc"]);
    compiler.args([
        "-target",
        &format!("{arch}-apple-macosx11.0"),
        "-parse-as-library",
        "-emit-library",
        "-static",
        "-module-name",
        "TokenGaugeTray",
    ]);
    if env::var("PROFILE").unwrap() == "release" {
        compiler.arg("-O");
    }
    for source in ["mac/Tray.swift", "mac/Panel.swift"] {
        println!("cargo:rerun-if-changed={source}");
        compiler.arg(source);
    }
    let status = compiler
        .arg("-o")
        .arg(out.join("libTray.a"))
        .status()
        .unwrap();
    assert!(status.success(), "could not build the macOS menu bar");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-search=native={}", libs.display());
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
    println!("cargo:rustc-link-lib=static=Tray");
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}
