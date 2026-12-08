// The font is built into the binary; FONT picks another .ttf.
fn main() {
    let font = std::env::var("FONT").unwrap_or_else(|_| "assets/Literata-Regular.ttf".into());
    let font = std::path::Path::new(&font);
    let font = std::env::current_dir().unwrap().join(font);
    let font = font.display();
    println!("cargo:rerun-if-env-changed=FONT");
    println!("cargo:rerun-if-changed={font}");
    println!("cargo:rustc-env=NOTES_FONT={font}");
}
