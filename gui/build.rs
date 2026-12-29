// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2026 Jonathan D.A. Jewell
//
//! Says how to build the frontend when it is missing, instead of leaving the
//! reader with `include_str!`'s "couldn't read file".

fn main() {
    println!("cargo:rerun-if-changed=dist/index.html");
    if !std::path::Path::new("dist/index.html").exists() {
        println!("cargo:warning=gui/dist/index.html is missing: run gui/frontend/build.sh first");
        std::process::exit(1);
    }
}
