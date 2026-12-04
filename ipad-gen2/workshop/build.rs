// Embeds data/board.tsv (the makerspace's real board, gitignored; make it with
// tools/export.py) or, when it is missing, the made-up data/example.tsv.
// data/wall.rgb (the wall photo, gitignored, also from export.py) goes with the
// real board only; without it the wall is drawn.
use std::path::Path;

fn main() {
    let real = Path::new("data/board.tsv");
    let photo = Path::new("data/wall.rgb");
    let src = if real.exists() { real } else { Path::new("data/example.tsv") };
    println!("cargo:rerun-if-changed=data/board.tsv");
    println!("cargo:rerun-if-changed=data/example.tsv");
    println!("cargo:rerun-if-changed=data/wall.rgb");
    if src != real {
        println!("cargo:warning=data/board.tsv missing: building with the example board");
    }
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).to_path_buf();
    std::fs::copy(src, out.join("board.tsv")).unwrap();
    if src == real && photo.exists() {
        std::fs::copy(photo, out.join("wall.rgb")).unwrap();
    } else {
        std::fs::write(out.join("wall.rgb"), b"").unwrap();
    }
}
