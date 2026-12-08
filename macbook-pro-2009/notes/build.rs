// The font is built into the binary; FONT picks another .ttf.
fn main() {
    let font = std::env::var("FONT")
        .unwrap_or_else(|_| "/usr/share/fonts/truetype/noto/NotoSerif-Regular.ttf".into());
    println!("cargo:rerun-if-env-changed=FONT");
    println!("cargo:rerun-if-changed={font}");
    println!("cargo:rustc-env=NOTES_FONT={font}");
}
