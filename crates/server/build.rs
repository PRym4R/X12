#[cfg(feature = "kms")]
fn main() {
    use std::{env, path::PathBuf, process::Command};
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=src/kms.c");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs-only-L", "libdrm"])
        .output()
        .expect("kms requires pkg-config");
    assert!(
        flags.status.success(),
        "kms requires libdrm development headers"
    );
    let mut cc = Command::new("cc");
    for flag in String::from_utf8(flags.stdout).unwrap().split_whitespace() {
        if let Some(dir) = flag.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={dir}");
        } else {
            cc.arg(flag);
        }
    }
    let object = out.join("kms.o");
    assert!(cc
        .args([
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fPIC",
            "-c",
            "src/kms.c",
            "-o"
        ])
        .arg(&object)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("ar")
        .arg("crs")
        .arg(out.join("libkms_output.a"))
        .arg(object)
        .status()
        .unwrap()
        .success());
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=kms_output");
    println!("cargo:rustc-link-lib=drm");
}

#[cfg(not(feature = "kms"))]
fn main() {}
