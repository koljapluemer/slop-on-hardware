// Embeds data/board.tsv (the makerspace's real board, gitignored; make it with
// tools/export.py) or, when it is missing, the made-up data/example.tsv.
use std::path::Path;

fn main() {
    let real = Path::new("data/board.tsv");
    let src = if real.exists() { real } else { Path::new("data/example.tsv") };
    println!("cargo:rerun-if-changed=data/board.tsv");
    println!("cargo:rerun-if-changed=data/example.tsv");
    if src != real {
        println!("cargo:warning=data/board.tsv missing: building with the example board");
    }
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("board.tsv");
    std::fs::copy(src, out).unwrap();
}
