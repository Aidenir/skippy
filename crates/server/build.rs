//! Tells the server which of the programs in a release it is.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo::rustc-env=SKIPPER_TARGET={target}");
}
