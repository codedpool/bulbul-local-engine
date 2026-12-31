// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

use std::{env, fs, path::PathBuf};

fn main() {
    // The pinned -sys crate still defaults to the older v2.0.4 binaries.
    println!("cargo:rerun-if-env-changed=SHERPA_ONNX_LIB_DIR");
    println!("cargo:rerun-if-changed=Cargo.toml");
    let rev = include_str!("Cargo.toml").split("rev = \"").nth(1).unwrap().split('"').next().unwrap();
    println!("cargo:rustc-env=SHERPA_REV={rev}");
    if env::var("PROFILE").unwrap() == "release" {
        let path = PathBuf::from(env::var_os("SHERPA_ONNX_LIB_DIR")
            .expect("Run scripts/build_sherpa.sh and set SHERPA_ONNX_LIB_DIR first"))
            .join("bulbul-revision");
        println!("cargo:rerun-if-changed={}", path.display());
        let built = fs::read_to_string(path).expect("Missing native sherpa-onnx revision");
        assert_eq!(built.trim(), rev, "Rebuild the native sherpa-onnx libraries");
    }
}
