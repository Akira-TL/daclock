use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../../assets/daclock.rc");
    println!("cargo:rerun-if-changed=../../assets/daclock.ico");
    println!("cargo:rerun-if-changed=../../assets/daclock.manifest");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let assets_dir = manifest_dir.join("../../assets");
    let rc_path = assets_dir.join("daclock.rc");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let res_path = out_dir.join("daclock.res");

    let rc_tool = env::var("RC").unwrap_or_else(|_| {
        if Command::new("llvm-rc").arg("/?").output().is_ok() {
            "llvm-rc".to_string()
        } else {
            "rc".to_string()
        }
    });

    let status = Command::new(&rc_tool)
        .current_dir(&assets_dir)
        .arg("/FO")
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .expect("failed to execute Windows resource compiler");
    assert!(status.success(), "{rc_tool} failed with status {status}");

    println!("cargo:rustc-link-arg-bin=daclock={}", res_path.display());
}
