//! Software-rendered spinning brain: feasibility benchmark for the ZTE Amazing X5 (MT6752).
//!
//!   brainbench <brain.bin> [--target putamen] [--threads 8] [--front 1|-1]
//!              [--ppm out.ppm --angle 30]      one frame to a file (host check)
//!              [--bench 120] [--fb]            spin N frames, time them, optionally show on fb0 (double-buffered)
//!
//! Look matches theadoc's brain-atlas viewer: cortex + cerebellum as a fresnel glass shell
//! (additive, no depth write), anchors in solid colours, the target in orange.
use std::time::Instant;

const W: usize = 480;
const H: usize = 854;
const DISTANCE: f32 = 360.0;
const MIN_ACROSS_DEG: f32 = 36.0;
const ELEVATION_DEG: f32 = 12.0;
/// Spin speed, time-based so it doesn't depend on the frame rate: one turn in ~25 s.
const SPIN_RAD_PER_S: f32 = 0.25;

// ---------- atlas ----------
struct Region { id: String, kind: u8, tris: Vec<u32> }
struct Atlas { pos: Vec<[f32; 3]>, nrm: Vec<[f32; 3]>, regions: Vec<Region>, centre: [f32; 3] }

fn load(path: &str) -> Atlas {
    let b = std::fs::read(path).expect("read atlas");
    assert_eq!(&b[..4], b"BRX1");
    let u32at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let nv = u32at(4) as usize;
    let nr = u32at(8) as usize;
    let mut o = 12;
    let mut pos = Vec::with_capacity(nv);
    for _ in 0..nv {
        let f = |k: usize| f32::from_le_bytes(b[o + 4 * k..o + 4 * k + 4].try_into().unwrap());
        pos.push([f(0), f(1), f(2)]);
        o += 12;
    }
    let mut regions = Vec::with_capacity(nr);
    for _ in 0..nr {
        let n = b[o] as usize;
        let id = String::from_utf8_lossy(&b[o + 1..o + 1 + n]).into_owned();
        o += 1 + n;
        let n = b[o] as usize;
        o += 1 + n; // label, unused here
        let kind = b[o];
        let nt = u32at(o + 1) as usize;
        o += 5;
        let tris = (0..nt * 3).map(|k| u32at(o + 4 * k)).collect();
        o += nt * 12;
        regions.push(Region { id, kind, tris });
    }
    let mut nrm = vec![[0f32; 3]; nv];
    for r in &regions {
        for t in r.tris.chunks_exact(3) {
            let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
            let n = cross(sub(b, a), sub(c, a));
            for &i in t { for k in 0..3 { nrm[i as usize][k] += n[k]; } }
        }
    }
    for n in &mut nrm { *n = norm(*n); }
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &pos { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
    let centre = [(lo[0] + hi[0]) / 2., (lo[1] + hi[1]) / 2., (lo[2] + hi[2]) / 2.];
    Atlas { pos, nrm, regions, centre }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn norm(a: [f32; 3]) -> [f32; 3] { let l = dot(a, a).sqrt().max(1e-12); [a[0] / l, a[1] / l, a[2] / l] }

// ---------- colour (three.js: sRGB in, linear lighting, sRGB out) ----------
fn srgb2lin(c: f32) -> f32 { if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } }
fn lin2srgb(c: f32) -> f32 { if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1. / 2.4) - 0.055 } }
fn hex(h: u32) -> [f32; 3] { [srgb2lin(((h >> 16) & 255) as f32 / 255.), srgb2lin(((h >> 8) & 255) as f32 / 255.), srgb2lin((h & 255) as f32 / 255.)] }

const LUT_N: usize = 4096;
struct Lut([u8; LUT_N]);
impl Lut {
    fn new() -> Self { let mut t = [0u8; LUT_N]; for (i, v) in t.iter_mut().enumerate() { *v = (lin2srgb(i as f32 / (LUT_N - 1) as f32) * 255. + 0.5) as u8; } Lut(t) }
    #[inline] fn get(&self, x: f32) -> u32 { self.0[((x * (LUT_N - 1) as f32) as i32).clamp(0, LUT_N as i32 - 1) as usize] as u32 }
}

#[derive(Clone, Copy)]
struct Mat { base: [f32; 3], emis: [f32; 3] }

// ---------- scene for one question ----------
/// Flat triangle lists: opaque ones carry a material index; the shell is all glass.
struct Scene { opaque: Vec<u32>, mat_of: Vec<u8>, mats: Vec<Mat>, shell: Vec<u32>, used: Vec<u32> }

fn scene_for(atlas: &Atlas, target: &str) -> Scene {
    let anchor_col = |id: &str| if id.contains("ventricle") || id == "aqueduct-of-midbrain" { 0x4f9fe0 } else if id == "corpus-callosum" { 0xe9e2cf } else { 0xa08f84 };
    let t = atlas.regions.iter().find(|r| r.id == target).unwrap_or_else(|| panic!("no region {target}"));
    // composites were expanded at pack time: leave the target's triangles out of everything else
    let target_tris: std::collections::HashSet<[u32; 3]> = t.tris.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
    let mut s = Scene { opaque: vec![], mat_of: vec![], mats: vec![], shell: vec![], used: vec![] };
    let add = |s: &mut Scene, tris: &[u32], mat: Mat| {
        s.mats.push(mat);
        let m = (s.mats.len() - 1) as u8;
        for c in tris.chunks_exact(3) { s.opaque.extend_from_slice(c); s.mat_of.push(m); }
    };
    for r in &atlas.regions {
        if r.id == target { continue; }
        let own: Vec<u32> = r.tris.chunks_exact(3).filter(|c| !target_tris.contains(&[c[0], c[1], c[2]])).flatten().copied().collect();
        match r.kind {
            1 => s.shell.extend(own),
            2 => add(&mut s, &own, Mat { base: hex(anchor_col(&r.id)), emis: [0.; 3] }),
            _ => {}
        }
    }
    add(&mut s, &t.tris, Mat { base: hex(0xff8a3d), emis: hex(0x5a2200) });
    let mut used: Vec<u32> = s.opaque.iter().chain(&s.shell).copied().collect();
    used.sort_unstable();
    used.dedup();
    s.used = used;
    s
}

// ---------- per-frame vertex data (SoA) ----------
struct Verts { sx: Vec<i32>, sy: Vec<i32>, z: Vec<f32>, light: Vec<f32>, glass: Vec<f32> }

struct Camera { eye: [f32; 3], r: [f32; 3], u: [f32; 3], f: [f32; 3], fpx: f32 }

fn camera(centre: [f32; 3], angle: f32) -> Camera {
    let el = ELEVATION_DEG.to_radians();
    // start looking at the left hemisphere (−x), spin about the superior axis (z)
    let d = [-angle.cos() * el.cos(), -angle.sin() * el.cos(), el.sin()];
    let eye = [centre[0] + d[0] * DISTANCE, centre[1] + d[1] * DISTANCE, centre[2] + d[2] * DISTANCE];
    let f = norm(sub(centre, eye));
    let r = norm(cross(f, [0., 0., 1.]));
    let u = cross(r, f);
    let aspect = W as f32 / H as f32;
    let vfov = (30f32.to_radians()).max(2. * ((MIN_ACROSS_DEG / 2.).to_radians().tan() / aspect).atan());
    Camera { eye, r, u, f, fpx: (H as f32 / 2.) / (vfov / 2.).tan() }
}

fn transform(atlas: &Atlas, used: &[u32], cam: &Camera, v: &mut Verts, threads: usize) {
    let chunk = used.len().div_ceil(threads).max(1);
    let key = norm([0.6, 1.0, 1.5]); // camera-space key light, as in the viewer
    // SAFETY: `used` holds distinct indices, so threads write disjoint elements
    let ptrs = (v.sx.as_mut_ptr() as usize, v.sy.as_mut_ptr() as usize, v.z.as_mut_ptr() as usize,
        v.light.as_mut_ptr() as usize, v.glass.as_mut_ptr() as usize);
    std::thread::scope(|s| {
        for part in used.chunks(chunk) {
            s.spawn(move || {
                let (sx, sy, z, light, glass) = (ptrs.0 as *mut i32, ptrs.1 as *mut i32, ptrs.2 as *mut f32, ptrs.3 as *mut f32, ptrs.4 as *mut f32);
                let half = (W as f32 / 2. * 16., H as f32 / 2. * 16.);
                let fpx16 = cam.fpx * 16.;
                for &i in part {
                    let i = i as usize;
                    let p = sub(atlas.pos[i], cam.eye);
                    let (x, y, zz) = (dot(p, cam.r), dot(p, cam.u), dot(p, cam.f));
                    let iz = 1. / zz;
                    let nw = atlas.nrm[i];
                    let nc = [dot(nw, cam.r), dot(nw, cam.u), -dot(nw, cam.f)]; // +z towards the viewer
                    let sky_ground = 0.0423 + (1.0 - 0.0423) * (0.5 + 0.5 * nc[1]); // ground #3a3d44 ≈ 0.042 linear
                    // view direction towards the eye, camera space (+z to viewer)
                    let il = 1. / (x * x + y * y + zz * zz).sqrt();
                    let ndv = (-nc[0] * x - nc[1] * y + nc[2] * zz) * il;
                    let f = (1. - ndv.abs()).max(0.);
                    let fr = f * f * (0.8 + 0.2 * f); // ≈ f^2.2
                    unsafe {
                        // 4 sub-pixel bits
                        *sx.add(i) = (half.0 + x * iz * fpx16) as i32;
                        *sy.add(i) = (half.1 - y * iz * fpx16) as i32;
                        *z.add(i) = zz;
                        *light.add(i) = (1.6 * sky_ground + 1.7 * dot(nc, key).max(0.)) * std::f32::consts::FRAC_1_PI;
                        *glass.add(i) = 0.17 * (0.05 + 1.1 * fr);
                    }
                }
            });
        }
    });
}

// ---------- binning ----------
/// One pass over all triangles: drop back faces and off-screen ones, and list the rest per
/// screen band. `out` has `bands` lists per producer thread: out[p * bands + band].
fn bin(tris: &[u32], v: &Verts, front: i32, threads: usize, bands: usize, rows: usize, out: &mut [Vec<u32>]) {
    let nt = tris.len() / 3;
    let chunk = nt.div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (p, lists) in out.chunks_mut(bands).enumerate() {
            s.spawn(move || {
                for l in lists.iter_mut() { l.clear(); }
                let end = ((p + 1) * chunk).min(nt);
                for ti in p * chunk..end {
                    let (a, b, c) = (tris[ti * 3] as usize, tris[ti * 3 + 1] as usize, tris[ti * 3 + 2] as usize);
                    let area = (v.sx[b] - v.sx[a]) * (v.sy[c] - v.sy[a]) - (v.sy[b] - v.sy[a]) * (v.sx[c] - v.sx[a]);
                    if area * front <= 0 { continue; }
                    let miny = v.sy[a].min(v.sy[b]).min(v.sy[c]) >> 4;
                    let maxy = (v.sy[a].max(v.sy[b]).max(v.sy[c]) + 15) >> 4;
                    if maxy < 0 || miny >= H as i32 { continue; }
                    let (b0, b1) = (miny.max(0) as usize / rows, (maxy.min(H as i32 - 1) as usize / rows).min(bands - 1));
                    for band in b0..=b1 { lists[band].push(ti as u32); }
                }
            });
        }
    });
}

// ---------- rasterizer ----------
/// Calls `px(index, z, a)` for every pixel centre inside triangle `ti` within rows y0..y1,
/// with z and the vertex attribute interpolated. Fill rule: an edge owns its pixels iff
/// dy>0 || (dy==0 && dx>0), antisymmetric, so shared edges are drawn exactly once.
#[inline(always)]
fn tri<F: FnMut(usize, f32, f32)>(v: &Verts, t: &[u32], y0: i32, y1: i32, attr: &[f32], mut px: F) {
    let (mut a, mut b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
    let area = (v.sx[b] - v.sx[a]) * (v.sy[c] - v.sy[a]) - (v.sy[b] - v.sy[a]) * (v.sx[c] - v.sx[a]);
    // make the winding positive so all three edge weights are >= 0 inside
    if area < 0 { std::mem::swap(&mut a, &mut b); }
    let (ax, ay, bx, by, cx, cy) = (v.sx[a], v.sy[a], v.sx[b], v.sy[b], v.sx[c], v.sy[c]);
    let area = area.abs();
    let minx = ((ax.min(bx).min(cx)) >> 4).max(0);
    let maxx = ((ax.max(bx).max(cx) + 15) >> 4).min(W as i32 - 1);
    let ry0 = ((ay.min(by).min(cy)) >> 4).max(y0);
    let ry1 = ((ay.max(by).max(cy) + 15) >> 4).min(y1 - 1);
    if minx > maxx || ry0 > ry1 { return; }
    let edge = |x0: i32, y0: i32, x1: i32, y1: i32| -> (i32, i32, i32) {
        let (dx, dy) = (x1 - x0, y1 - y0);
        (dx, dy, if dy > 0 || (dy == 0 && dx > 0) { 0 } else { -1 })
    };
    let (e0dx, e0dy, b0) = edge(bx, by, cx, cy); // weight of a
    let (e1dx, e1dy, b1) = edge(cx, cy, ax, ay); // weight of b
    let (e2dx, e2dy, b2) = edge(ax, ay, bx, by); // weight of c
    let px0 = minx * 16 + 8;
    let py0 = ry0 * 16 + 8;
    let mut w0r = e0dx * (py0 - by) - e0dy * (px0 - bx) + b0;
    let mut w1r = e1dx * (py0 - cy) - e1dy * (px0 - cx) + b1;
    let mut w2r = e2dx * (py0 - ay) - e2dy * (px0 - ax) + b2;
    let inv = 1.0 / area as f32;
    let (za, zb, zc) = (v.z[a], v.z[b], v.z[c]);
    let (aa, ab, ac) = (attr[a], attr[b], attr[c]);
    for y in ry0..=ry1 {
        let (mut w0, mut w1, mut w2) = (w0r, w1r, w2r);
        let row = y as usize * W;
        for x in minx..=maxx {
            if w0 | w1 | w2 >= 0 {
                let (f0, f1) = ((w0 - b0) as f32 * inv, (w1 - b1) as f32 * inv);
                let f2 = 1. - f0 - f1;
                px(row + x as usize, f0 * za + f1 * zb + f2 * zc, f0 * aa + f1 * ab + f2 * ac);
            }
            w0 -= e0dy * 16; w1 -= e1dy * 16; w2 -= e2dy * 16;
        }
        w0r += e0dx * 16; w1r += e1dx * 16; w2r += e2dx * 16;
    }
}

struct Frame { color: Vec<u32>, z: Vec<f32>, acc: Vec<f32>, bg: Vec<u32>, ob: Vec<Vec<u32>>, sb: Vec<Vec<u32>>, alpha: Vec<u32> }

const ALPHA_N: usize = 1024;
const ALPHA_MAX: f32 = 6.;

impl Frame {
    fn new(threads: usize) -> Frame {
        let bands = threads * 2;
        // 1 − exp(−Σa) in 1/256 steps: N layers of alpha a_k over dst ≈ that
        let alpha = (0..ALPHA_N).map(|i| ((1. - (-(i as f32) * ALPHA_MAX / ALPHA_N as f32).exp()) * 256.) as u32).collect();
        Frame { color: vec![0; W * H], z: vec![0.; W * H], acc: vec![0.; W * H], bg: background(),
            ob: vec![Vec::new(); threads * bands], sb: vec![Vec::new(); threads * bands], alpha }
    }
}

fn background() -> Vec<u32> {
    // radial-gradient(circle at 50% 40%, #20242c, #15171c 70%) — 70% of the farthest-corner distance
    let (cx, cy) = (W as f32 * 0.5, H as f32 * 0.4);
    let rmax = ((W as f32 / 2.).powi(2) + (H as f32 * 0.6).powi(2)).sqrt() * 0.7;
    let (a, b) = ([0x20, 0x24, 0x2c], [0x15, 0x17, 0x1c]);
    (0..W * H).map(|i| {
        let (x, y) = ((i % W) as f32, (i / W) as f32);
        let t = (((x - cx).powi(2) + (y - cy).powi(2)).sqrt() / rmax).min(1.);
        let ch = |k: usize| (a[k] as f32 + (b[k] as f32 - a[k] as f32) * t) as u32;
        (ch(0) << 16) | (ch(1) << 8) | ch(2)
    }).collect()
}

/// Returns (binning, raster) seconds.
fn render(scene: &Scene, v: &Verts, fr: &mut Frame, lut: &Lut, threads: usize, front: i32) -> (f64, f64) {
    let bands = threads * 2;
    let rows = H.div_ceil(bands);
    let t0 = Instant::now();
    bin(&scene.opaque, v, front, threads, bands, rows, &mut fr.ob);
    bin(&scene.shell, v, front, threads, bands, rows, &mut fr.sb);
    let t1 = Instant::now();
    let glass = hex(0xc9d2de); // ShaderMaterial writes the *linear* value straight to the canvas
    let gl = [(glass[0] * 255.) as u32, (glass[1] * 255.) as u32, (glass[2] * 255.) as u32];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let color_ptr = fr.color.as_mut_ptr() as usize;
    let z_ptr = fr.z.as_mut_ptr() as usize;
    let acc_ptr = fr.acc.as_mut_ptr() as usize;
    let (bg, ob, sb, alpha) = (&fr.bg, &fr.ob, &fr.sb, &fr.alpha);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                // bands handed out dynamically: the brain is not spread evenly over the screen
                let band = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if band >= bands { break; }
                let (y0, y1) = ((band * rows) as i32, ((band + 1) * rows).min(H) as i32);
                let (lo, hi) = (y0 as usize * W, y1 as usize * W);
                // SAFETY: bands are disjoint row ranges
                let color = unsafe { std::slice::from_raw_parts_mut((color_ptr as *mut u32).add(lo), hi - lo) };
                let zb = unsafe { std::slice::from_raw_parts_mut((z_ptr as *mut f32).add(lo), hi - lo) };
                let acc = unsafe { std::slice::from_raw_parts_mut((acc_ptr as *mut f32).add(lo), hi - lo) };
                color.copy_from_slice(&bg[lo..hi]);
                zb.fill(f32::MAX);
                acc.fill(0.);
                for p in 0..threads {
                    for &ti in &ob[p * bands + band] {
                        let ti = ti as usize;
                        let m = scene.mats[scene.mat_of[ti] as usize];
                        tri(v, &scene.opaque[ti * 3..ti * 3 + 3], y0, y1, &v.light, |i, z, l| {
                            let i = i - lo;
                            if z < zb[i] {
                                zb[i] = z;
                                color[i] = (lut.get(m.base[0] * l + m.emis[0]) << 16) | (lut.get(m.base[1] * l + m.emis[1]) << 8) | lut.get(m.base[2] * l + m.emis[2]);
                            }
                        });
                    }
                }
                for p in 0..threads {
                    for &ti in &sb[p * bands + band] {
                        let ti = ti as usize;
                        tri(v, &scene.shell[ti * 3..ti * 3 + 3], y0, y1, &v.glass, |i, z, a| {
                            let i = i - lo;
                            if z < zb[i] { acc[i] += a; }
                        });
                    }
                }
                for i in 0..color.len() {
                    let s = acc[i];
                    if s > 0. {
                        let a = alpha[((s * (ALPHA_N as f32 / ALPHA_MAX)) as usize).min(ALPHA_N - 1)];
                        let c = color[i];
                        let mix = |d: u32, g: u32| (d * (256 - a) + g * a) >> 8;
                        color[i] = (mix(c >> 16 & 255, gl[0]) << 16) | (mix(c >> 8 & 255, gl[1]) << 8) | mix(c & 255, gl[2]);
                    }
                }
            });
        }
    });
    (t1.duration_since(t0).as_secs_f64(), t1.elapsed().as_secs_f64())
}

// ---------- framebuffer ----------
/// Double-buffered: draw into the page that is not on screen, then pan to it.
struct Fb { mem: *mut u8, stride: usize, roff: u32, goff: u32, boff: u32, fd: i32, var: [u32; 40], pages: usize, page: usize }
impl Fb {
    fn open() -> Fb {
        unsafe {
            // /dev/graphics/fb0 under Android's ueventd, /dev/fb0 under our own init
            let mut fd = libc::open(c"/dev/graphics/fb0".as_ptr(), libc::O_RDWR);
            if fd < 0 { fd = libc::open(c"/dev/fb0".as_ptr(), libc::O_RDWR); }
            assert!(fd >= 0, "open fb0");
            let mut var = [0u32; 40];
            assert!(libc::ioctl(fd, 0x4600, var.as_mut_ptr()) == 0, "FBIOGET_VSCREENINFO");
            let pages = (var[3] / var[1]).max(1) as usize;
            eprintln!("fb: {}x{} virt {}x{} ({} pages) bpp {} r{} g{} b{} a{}", var[0], var[1], var[2], var[3], pages, var[6], var[8], var[11], var[14], var[17]);
            let stride = var[2] as usize * 4;
            let len = stride * var[3] as usize;
            let mem = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0);
            assert!(mem != libc::MAP_FAILED, "mmap fb0");
            Fb { mem: mem as *mut u8, stride, roff: var[8], goff: var[11], boff: var[14], fd, var, pages, page: 0 }
        }
    }
    fn show(&mut self, img: &[u32]) {
        let yres = self.var[1] as usize;
        let next = if self.pages > 1 { (self.page + 1) % self.pages } else { 0 };
        let base = next * yres;
        for y in 0..H.min(yres) {
            let row = unsafe { std::slice::from_raw_parts_mut(self.mem.add((base + y) * self.stride) as *mut u32, W) };
            for x in 0..W {
                let c = img[y * W + x];
                row[x] = ((c >> 16 & 255) << self.roff) | ((c >> 8 & 255) << self.goff) | ((c & 255) << self.boff) | (0xff << self.var[17]);
            }
        }
        self.var[4] = 0;
        self.var[5] = base as u32;
        unsafe { libc::ioctl(self.fd, 0x4606, self.var.as_mut_ptr()); }
        self.page = next;
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opt = |k: &str| args.iter().position(|a| a == k).map(|i| args[i + 1].clone());
    let flag = |k: &str| args.iter().any(|a| a == k);
    let threads: usize = opt("--threads").map(|s| s.parse().unwrap()).unwrap_or(8);
    let front: i32 = opt("--front").map(|s| s.parse().unwrap()).unwrap_or(-1);
    let target = opt("--target").unwrap_or("putamen".into());

    let t0 = Instant::now();
    let atlas = load(&args[1]);
    let scene = scene_for(&atlas, &target);
    let n = atlas.pos.len();
    let mut v = Verts { sx: vec![0; n], sy: vec![0; n], z: vec![0.; n], light: vec![0.; n], glass: vec![0.; n] };
    let mut fr = Frame::new(threads);
    let lut = Lut::new();
    eprintln!("load {:?}: {} verts ({} drawn), shell {} tris, opaque {} tris, threads {}", t0.elapsed(), n, scene.used.len(), scene.shell.len() / 3,
        scene.opaque.len() / 3, threads);

    if let Some(out) = opt("--ppm") {
        let angle: f32 = opt("--angle").map(|s| s.parse().unwrap()).unwrap_or(0.);
        let cam = camera(atlas.centre, angle.to_radians());
        transform(&atlas, &scene.used, &cam, &mut v, threads);
        render(&scene, &v, &mut fr, &lut, threads, front);
        for (name, tris) in [("opaque", &scene.opaque), ("shell", &scene.shell)] {
            let (mut nf, mut boxpx, mut hit) = (0usize, 0usize, 0usize);
            for t in tris.chunks_exact(3) {
                let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
                let area = (v.sx[b] - v.sx[a]) * (v.sy[c] - v.sy[a]) - (v.sy[b] - v.sy[a]) * (v.sx[c] - v.sx[a]);
                if area * front <= 0 { continue; }
                nf += 1;
                let w = ((v.sx[a].max(v.sx[b]).max(v.sx[c]) + 15) >> 4) - (v.sx[a].min(v.sx[b]).min(v.sx[c]) >> 4) + 1;
                let h = ((v.sy[a].max(v.sy[b]).max(v.sy[c]) + 15) >> 4) - (v.sy[a].min(v.sy[b]).min(v.sy[c]) >> 4) + 1;
                boxpx += (w * h) as usize;
                tri(&v, t, 0, H as i32, &v.glass, |_, _, _| hit += 1);
            }
            eprintln!("{name}: {nf} front of {}, bbox px {boxpx}, covered px {hit}", tris.len() / 3);
        }
        let mut ppm = format!("P6 {W} {H} 255\n").into_bytes();
        for c in &fr.color { ppm.extend([(c >> 16) as u8, (c >> 8) as u8, *c as u8]); }
        std::fs::write(out, ppm).unwrap();
        return;
    }
    let frames: usize = opt("--bench").map(|s| s.parse().unwrap()).unwrap_or(60);
    let mut fb = flag("--fb").then(Fb::open);
    let (mut tt, mut tb, mut tr, mut ts) = (0f64, 0f64, 0f64, 0f64);
    let mut worst = 0f64;
    let spin_start = Instant::now();
    for _ in 0..frames {
        let a = Instant::now();
        let cam = camera(atlas.centre, spin_start.elapsed().as_secs_f32() * SPIN_RAD_PER_S);
        transform(&atlas, &scene.used, &cam, &mut v, threads);
        let b = Instant::now();
        let (bt, rt) = render(&scene, &v, &mut fr, &lut, threads, front);
        tb += bt;
        let c = Instant::now();
        if let Some(fb) = fb.as_mut() { fb.show(&fr.color); }
        let d = Instant::now();
        tt += (b - a).as_secs_f64(); tr += rt; ts += (d - c).as_secs_f64();
        worst = worst.max((d - a).as_secs_f64());
    }
    let f = frames as f64 * 1e-3;
    println!("{frames} frames: transform {:.1} ms, bin {:.1} ms, raster {:.1} ms, show {:.1} ms, total {:.1} ms/frame ({:.1} fps), worst {:.1} ms",
        tt / f, tb / f, tr / f, ts / f, (tt + tb + tr + ts) / f, frames as f64 / (tt + tb + tr + ts), worst * 1e3);
}
