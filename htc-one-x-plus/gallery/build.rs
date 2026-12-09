use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=lvgl");
    println!("cargo:rerun-if-env-changed=GALLERY_LVGL_DEPS");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let target = env::var("TARGET").unwrap();
    let status = Command::new("sh")
        .arg("lvgl/build.sh")
        .arg(&out)
        .arg(&target)
        .status()
        .expect("start LVGL build");
    assert!(status.success(), "LVGL build failed");
    println!("cargo:rustc-link-search=native={}", out.join("cmake").display());
    println!("cargo:rustc-link-search=native={}", out.join("cmake/lvgl/lib").display());
    println!("cargo:rustc-link-lib=static=gallery_caption");
    println!("cargo:rustc-link-lib=static=lvgl");
    if !target.contains("musl") {
        println!("cargo:rustc-link-lib=m");
    }
}
