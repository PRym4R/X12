use std::{env, path::PathBuf, process::Command};

fn backend(name: &str, packages: &[&str]) {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let source = format!("src/{name}.c");
    println!("cargo:rerun-if-changed={source}");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs-only-L", "--libs-only-l"])
        .args(packages)
        .output()
        .expect("native backends require pkg-config");
    assert!(
        flags.status.success(),
        "{name} requires development packages for {}",
        packages.join(", ")
    );
    let mut cc = Command::new("cc");
    let flags = String::from_utf8(flags.stdout).unwrap();
    let mut libs = Vec::new();
    for flag in flags.split_whitespace() {
        if let Some(dir) = flag.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={dir}");
        } else if let Some(lib) = flag.strip_prefix("-l") {
            libs.push(lib);
        } else {
            cc.arg(flag);
        }
    }
    let object = out.join(format!("{name}.o"));
    assert!(cc
        .args(["-Wall", "-Wextra", "-Werror", "-fPIC", "-c"])
        .arg(source)
        .arg("-o")
        .arg(&object)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("ar")
        .arg("crs")
        .arg(out.join(format!("lib{name}_output.a")))
        .arg(object)
        .status()
        .unwrap()
        .success());
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static={name}_output");
    for lib in libs {
        println!("cargo:rustc-link-lib={lib}");
    }
}

fn main() {
    if cfg!(feature = "kms") {
        backend("kms", &["libdrm"]);
    }
    if cfg!(feature = "egl") {
        println!("cargo:rerun-if-changed=src/egl_formats.h");
        println!("cargo:rerun-if-changed=src/egl.h");
        backend("compositor", &["libdrm", "egl", "glesv2", "gbm"]);
        backend("egl", &["libdrm", "egl", "glesv2", "gbm"]);
    }
}
