//! Benchmark / preview for the brain3d renderer.
//!
//!   brainbench <brain.bin> [--target putamen] [--threads 8] [--ppm out.ppm --angle 30] [--bench N] [--fb]
use brain3d::*;
use std::time::Instant;

/// Spin speed, time-based so it doesn't depend on the frame rate: one turn in ~25 s.
const SPIN_RAD_PER_S: f32 = 0.25;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opt = |k: &str| args.iter().position(|a| a == k).map(|i| args[i + 1].clone());
    let flag = |k: &str| args.iter().any(|a| a == k);
    let threads: usize = opt("--threads").map(|s| s.parse().unwrap()).unwrap_or(8);
    let target = opt("--target").unwrap_or("putamen".into());

    let t0 = Instant::now();
    let atlas = Atlas::load(&args[1]).expect("load atlas");
    let ti = atlas.find(&target).expect("unknown region");
    let scene = Scene::question(&atlas, ti);
    let centre = (W as f32 / 2., H as f32 * 0.5);
    let mut r = Renderer::new(&atlas, threads, centre);
    eprintln!("load {:?}: {} verts, (opaque, anchor, shell) tris {:?}, threads {threads}", t0.elapsed(), atlas.pos.len(), scene.triangles());
    let view = &atlas.regions[ti].view;

    if let Some(out) = opt("--ppm") {
        let angle: f32 = opt("--angle").map(|s| s.parse().unwrap()).unwrap_or(0.);
        let cam = Camera::orbit(&atlas, view, angle.to_radians(), centre.0, centre.1);
        let img = r.render(&atlas, &scene, &cam);
        write_ppm(&out, img).unwrap();
        return;
    }
    let frames: usize = opt("--bench").map(|s| s.parse().unwrap()).unwrap_or(60);
    let mut fb = flag("--fb").then(|| Fb::open().expect("open fb0"));
    if let Some(fb) = &fb { eprintln!("fb {}", fb.describe()); }
    let (mut tt, mut tb, mut tr, mut ts, mut worst) = (0f64, 0f64, 0f64, 0f64, 0f64);
    let spin_start = Instant::now();
    for _ in 0..frames {
        let a = Instant::now();
        let cam = Camera::orbit(&atlas, view, spin_start.elapsed().as_secs_f32() * SPIN_RAD_PER_S, centre.0, centre.1);
        r.render(&atlas, &scene, &cam);
        let c = Instant::now();
        if let Some(fb) = fb.as_mut() { fb.show(&r.color); }
        let d = Instant::now();
        let (t, b, rr) = r.timing;
        tt += t; tb += b; tr += rr; ts += (d - c).as_secs_f64();
        worst = worst.max((d - a).as_secs_f64());
    }
    let f = frames as f64 * 1e-3;
    println!("{frames} frames: transform {:.1} ms, bin {:.1} ms, raster {:.1} ms, show {:.1} ms, total {:.1} ms/frame ({:.1} fps), worst {:.1} ms",
        tt / f, tb / f, tr / f, ts / f, (tt + tb + tr + ts) / f, frames as f64 / (tt + tb + tr + ts), worst * 1e3);
}
