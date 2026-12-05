//! Software-rendered brain atlas (theadoc brain-atlas look) for the ZTE Amazing X5 (480×854, 8× A53).
//!
//! - `Atlas::load` reads the packed `BRX2` file from `scripts/pack-atlas.py`.
//! - `Scene::question` picks what is drawn for one question, with the web viewer's rules
//!   (`viewer.mjs` `show()`): the target opaque, anchors translucent, cortex/cerebellum as a fresnel
//!   glass shell; the view's `fade` regions and, for one-hemisphere views, the other side hidden.
//! - `Camera::orbit` starts at the region's best view and spins about the superior axis.
//! - `Renderer` rasterizes on all cores into a 0x00RRGGBB buffer; `Fb` shows it double-buffered.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

pub const W: usize = 480;
pub const H: usize = 854;
pub const DISTANCE: f32 = 360.0;
const MIN_ACROSS_DEG: f32 = 36.0;
/// One-hemisphere and top/bottom views keep at most this elevation while spinning.
const MAX_ELEVATION_DEG: f32 = 55.0;

// ---------------------------------------------------------------- atlas
pub const KIND_OTHER: u8 = 0;
pub const KIND_SHELL: u8 = 1;
pub const KIND_ANCHOR: u8 = 2;
pub const SIDE_LEFT: u8 = 1;
pub const SIDE_RIGHT: u8 = 2;

pub struct View { pub dir: [f32; 3], pub up: [f32; 3], pub hemi: u8, pub fade: Vec<u16> }
pub struct Part { pub side: u8, pub tris: Vec<u32> }
pub struct Region {
    pub id: String,
    pub label: String,
    pub category: String,
    pub kind: u8,
    /// Position in the curriculum (introduction order).
    pub order: u16,
    pub parts: Vec<Part>,
    /// Composites only: indices of their member regions.
    pub members: Vec<u16>,
    pub view: View,
}
pub struct Atlas { pub pos: Vec<[f32; 3]>, pub nrm: Vec<[f32; 3]>, pub regions: Vec<Region>, pub centre: [f32; 3] }

struct Rd<'a> { b: &'a [u8], o: usize }
impl Rd<'_> {
    fn u8(&mut self) -> u8 { self.o += 1; self.b[self.o - 1] }
    fn u16(&mut self) -> u16 { self.o += 2; u16::from_le_bytes(self.b[self.o - 2..self.o].try_into().unwrap()) }
    fn u32(&mut self) -> u32 { self.o += 4; u32::from_le_bytes(self.b[self.o - 4..self.o].try_into().unwrap()) }
    fn f32(&mut self) -> f32 { f32::from_bits(self.u32()) }
    fn str(&mut self) -> String { let n = self.u8() as usize; self.o += n; String::from_utf8_lossy(&self.b[self.o - n..self.o]).into_owned() }
}

impl Atlas {
    pub fn load(path: &str) -> std::io::Result<Atlas> {
        let b = std::fs::read(path)?;
        if &b[..4] != b"BRX2" {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "not a BRX2 atlas"));
        }
        let mut r = Rd { b: &b, o: 4 };
        let (nv, nr) = (r.u32() as usize, r.u32() as usize);
        let pos: Vec<[f32; 3]> = (0..nv).map(|_| [r.f32(), r.f32(), r.f32()]).collect();
        let mut regions = Vec::with_capacity(nr);
        for _ in 0..nr {
            let (id, label, category) = (r.str(), r.str(), r.str());
            let (kind, order) = (r.u8(), r.u16());
            let parts = (0..r.u8()).map(|_| {
                let side = r.u8();
                let n = r.u32() as usize * 3;
                Part { side, tris: (0..n).map(|_| r.u32()).collect() }
            }).collect();
            let members = (0..r.u8()).map(|_| r.u16()).collect();
            let dir = [r.f32(), r.f32(), r.f32()];
            let up = [r.f32(), r.f32(), r.f32()];
            let hemi = r.u8();
            let fade = (0..r.u8()).map(|_| r.u16()).collect();
            regions.push(Region { id, label, category, kind, order, parts, members, view: View { dir, up, hemi, fade } });
        }
        let mut nrm = vec![[0f32; 3]; nv];
        for reg in &regions {
            for p in &reg.parts {
                for t in p.tris.chunks_exact(3) {
                    let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
                    let n = cross(sub(b, a), sub(c, a));
                    for &i in t { for k in 0..3 { nrm[i as usize][k] += n[k]; } }
                }
            }
        }
        for n in &mut nrm { *n = norm(*n); }
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &pos { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
        let centre = [(lo[0] + hi[0]) / 2., (lo[1] + hi[1]) / 2., (lo[2] + hi[2]) / 2.];
        Ok(Atlas { pos, nrm, regions, centre })
    }

    pub fn find(&self, id: &str) -> Option<usize> { self.regions.iter().position(|r| r.id == id) }

    /// Leaf regions with geometry behind a region (composites expand to their members).
    pub fn leaves(&self, i: usize) -> Vec<usize> {
        let r = &self.regions[i];
        if r.members.is_empty() { vec![i] } else { r.members.iter().map(|&m| m as usize).collect() }
    }

    /// Regions that would make an unfair distractor for `i`: itself, its members, its composites.
    pub fn related(&self, i: usize, j: usize) -> bool {
        i == j || self.regions[i].members.contains(&(j as u16)) || self.regions[j].members.contains(&(i as u16))
    }
}

pub fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
pub fn dot(a: [f32; 3], b: [f32; 3]) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
pub fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
pub fn norm(a: [f32; 3]) -> [f32; 3] { let l = dot(a, a).sqrt().max(1e-12); [a[0] / l, a[1] / l, a[2] / l] }

// ---------------------------------------------------------------- colour
// three.js: sRGB colours in, lighting in linear space, sRGB out.
fn srgb2lin(c: f32) -> f32 { if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } }
fn lin2srgb(c: f32) -> f32 { if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1. / 2.4) - 0.055 } }
fn hex(h: u32) -> [f32; 3] { [srgb2lin(((h >> 16) & 255) as f32 / 255.), srgb2lin(((h >> 8) & 255) as f32 / 255.), srgb2lin((h & 255) as f32 / 255.)] }

const LUT_N: usize = 4096;
struct Lut([u8; LUT_N]);
impl Lut {
    fn new() -> Self { let mut t = [0u8; LUT_N]; for (i, v) in t.iter_mut().enumerate() { *v = (lin2srgb(i as f32 / (LUT_N - 1) as f32) * 255. + 0.5) as u8; } Lut(t) }
    #[inline] fn get(&self, x: f32) -> u32 { self.0[((x * (LUT_N - 1) as f32) as i32).clamp(0, LUT_N as i32 - 1) as usize] as u32 }
    #[inline] fn shade(&self, m: &Mat, l: f32) -> u32 {
        (self.get(m.base[0] * l + m.emis[0]) << 16) | (self.get(m.base[1] * l + m.emis[1]) << 8) | self.get(m.base[2] * l + m.emis[2])
    }
}

#[derive(Clone, Copy)]
pub struct Mat { base: [f32; 3], emis: [f32; 3] }
impl Mat {
    pub fn new(color: u32, emissive: u32) -> Mat { Mat { base: hex(color), emis: hex(emissive) } }
}
/// Colours of `viewer.mjs`.
pub const TARGET: (u32, u32) = (0xff8a3d, 0x5a2200);
pub const CORRECT: (u32, u32) = (0x3fbf6a, 0x0d3a1c);
const ANCHOR_ALPHA: u32 = 115; // opacity 0.45, in 1/256
fn anchor_color(id: &str) -> u32 {
    if id.contains("ventricle") || id == "aqueduct-of-midbrain" { 0x4f9fe0 } else if id == "corpus-callosum" { 0xe9e2cf } else { 0xa08f84 }
}

// ---------------------------------------------------------------- scene
/// Flat triangle lists for one question: opaque target (with materials), translucent anchors
/// (with materials), and the glass shell.
pub struct Scene {
    opaque: Vec<u32>, opaque_mat: Vec<u8>,
    anchor: Vec<u32>, anchor_mat: Vec<u8>,
    shell: Vec<u32>,
    mats: Vec<Mat>,
    used: Vec<u32>,
    target_mat: u8,
}

impl Scene {
    /// What `viewer.mjs` shows for a dual-choice question on region `target` (in its best view).
    pub fn question(atlas: &Atlas, target: usize) -> Scene {
        let highlight = atlas.leaves(target);
        let view = &atlas.regions[target].view;
        let fade: Vec<usize> = if view.hemi == 0 { view.fade.iter().map(|&f| f as usize).collect() } else { vec![] };
        let mut s = Scene { opaque: vec![], opaque_mat: vec![], anchor: vec![], anchor_mat: vec![], shell: vec![], mats: vec![], used: vec![], target_mat: 0 };
        s.mats.push(Mat::new(TARGET.0, TARGET.1));
        for (i, r) in atlas.regions.iter().enumerate() {
            let hl = highlight.contains(&i);
            for p in &r.parts {
                let side_hidden = (view.hemi == SIDE_LEFT && p.side == SIDE_RIGHT) || (view.hemi == SIDE_RIGHT && p.side == SIDE_LEFT);
                if side_hidden && !hl { continue; }
                if hl {
                    s.opaque.extend_from_slice(&p.tris);
                    s.opaque_mat.extend(std::iter::repeat(0).take(p.tris.len() / 3));
                } else if r.kind == KIND_ANCHOR {
                    s.mats.push(Mat::new(anchor_color(&r.id), 0));
                    let m = (s.mats.len() - 1) as u8;
                    s.anchor.extend_from_slice(&p.tris);
                    s.anchor_mat.extend(std::iter::repeat(m).take(p.tris.len() / 3));
                } else if r.kind == KIND_SHELL && !fade.contains(&i) {
                    s.shell.extend_from_slice(&p.tris);
                }
            }
        }
        let mut used: Vec<u32> = s.opaque.iter().chain(&s.anchor).chain(&s.shell).copied().collect();
        used.sort_unstable();
        used.dedup();
        s.used = used;
        s
    }

    /// Recolour the target (e.g. green once answered correctly).
    pub fn set_target_color(&mut self, color: (u32, u32)) {
        self.mats[self.target_mat as usize] = Mat::new(color.0, color.1);
    }

    pub fn triangles(&self) -> (usize, usize, usize) { (self.opaque.len() / 3, self.anchor.len() / 3, self.shell.len() / 3) }
}

// ---------------------------------------------------------------- camera
pub struct Camera { eye: [f32; 3], r: [f32; 3], u: [f32; 3], f: [f32; 3], fpx: f32, cx: f32, cy: f32 }

impl Camera {
    /// Looks at the brain from the view's direction, turned by `spin` radians about the superior
    /// axis; the brain's centre lands at screen point (cx, cy). Steep (top/bottom) views are
    /// tilted to MAX_ELEVATION so the spin stays an orbit rather than a rotation of the picture.
    pub fn orbit(atlas: &Atlas, view: &View, spin: f32, cx: f32, cy: f32) -> Camera {
        let d0 = norm(view.dir);
        let max_el = MAX_ELEVATION_DEG.to_radians();
        let el = d0[2].clamp(-1., 1.).asin().clamp(-max_el, max_el);
        let az = if d0[0].abs() + d0[1].abs() < 1e-3 { -std::f32::consts::FRAC_PI_2 } else { d0[1].atan2(d0[0]) } + spin;
        let d = [el.cos() * az.cos(), el.cos() * az.sin(), el.sin()];
        let c = atlas.centre;
        let eye = [c[0] + d[0] * DISTANCE, c[1] + d[1] * DISTANCE, c[2] + d[2] * DISTANCE];
        let f = norm(sub(c, eye));
        let r = norm(cross(f, [0., 0., 1.]));
        let u = cross(r, f);
        let fpx = (W as f32 / 2.) / (MIN_ACROSS_DEG / 2.).to_radians().tan();
        Camera { eye, r, u, f, fpx, cx, cy }
    }
}

// ---------------------------------------------------------------- renderer
struct Verts { sx: Vec<i32>, sy: Vec<i32>, z: Vec<f32>, light: Vec<f32>, glass: Vec<f32> }

pub struct Renderer {
    pub threads: usize,
    v: Verts,
    pub color: Vec<u32>,
    z: Vec<f32>,
    acc: Vec<f32>,
    bg: Vec<u32>,
    ob: Vec<Vec<u32>>, ab: Vec<Vec<u32>>, sb: Vec<Vec<u32>>,
    alpha: Vec<u32>,
    lut: Lut,
    /// Seconds spent in the last frame: transform, binning, raster.
    pub timing: (f64, f64, f64),
}

const ALPHA_N: usize = 1024;
const ALPHA_MAX: f32 = 6.;
const GLASS: u32 = 0xc9d2de;
/// Front faces have negative signed area on screen with this frame (y down).
const FRONT: i32 = -1;

impl Renderer {
    /// `bg_centre` is where the stage's radial gradient is brightest.
    pub fn new(atlas: &Atlas, threads: usize, bg_centre: (f32, f32)) -> Renderer {
        let n = atlas.pos.len();
        let bands = threads * 2;
        // 1 − exp(−Σa) in 1/256 steps: N layers of alpha a_k over dst ≈ that
        let alpha = (0..ALPHA_N).map(|i| ((1. - (-(i as f32) * ALPHA_MAX / ALPHA_N as f32).exp()) * 256.) as u32).collect();
        Renderer {
            threads,
            v: Verts { sx: vec![0; n], sy: vec![0; n], z: vec![0.; n], light: vec![0.; n], glass: vec![0.; n] },
            color: vec![0; W * H], z: vec![0.; W * H], acc: vec![0.; W * H], bg: background(bg_centre),
            ob: vec![Vec::new(); threads * bands], ab: vec![Vec::new(); threads * bands], sb: vec![Vec::new(); threads * bands],
            alpha, lut: Lut::new(), timing: (0., 0., 0.),
        }
    }

    pub fn render(&mut self, atlas: &Atlas, scene: &Scene, cam: &Camera) -> &mut [u32] {
        let t0 = Instant::now();
        transform(atlas, &scene.used, cam, &mut self.v, self.threads);
        let t1 = Instant::now();
        let (threads, bands) = (self.threads, self.threads * 2);
        let rows = H.div_ceil(bands);
        bin(&scene.opaque, &self.v, threads, bands, rows, &mut self.ob);
        bin(&scene.anchor, &self.v, threads, bands, rows, &mut self.ab);
        bin(&scene.shell, &self.v, threads, bands, rows, &mut self.sb);
        let t2 = Instant::now();
        let glass = hex(GLASS); // ShaderMaterial writes the *linear* value straight to the canvas
        let gl = [(glass[0] * 255.) as u32, (glass[1] * 255.) as u32, (glass[2] * 255.) as u32];
        let next = AtomicUsize::new(0);
        let color_ptr = self.color.as_mut_ptr() as usize;
        let z_ptr = self.z.as_mut_ptr() as usize;
        let acc_ptr = self.acc.as_mut_ptr() as usize;
        let (v, bg, ob, ab, sb, alpha, lut) = (&self.v, &self.bg, &self.ob, &self.ab, &self.sb, &self.alpha, &self.lut);
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| loop {
                    // bands handed out dynamically: the brain is not spread evenly over the screen
                    let band = next.fetch_add(1, Ordering::Relaxed);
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
                    // 1. target: opaque, depth-written
                    for p in 0..threads {
                        for &ti in &ob[p * bands + band] {
                            let ti = ti as usize;
                            let m = scene.mats[scene.opaque_mat[ti] as usize];
                            tri(v, &scene.opaque[ti * 3..ti * 3 + 3], y0, y1, &v.light, |i, z, l| {
                                let i = i - lo;
                                if z < zb[i] { zb[i] = z; color[i] = lut.shade(&m, l); }
                            });
                        }
                    }
                    // 2. anchors: translucent (0.45), depth-tested, no depth write
                    for p in 0..threads {
                        for &ti in &ab[p * bands + band] {
                            let ti = ti as usize;
                            let m = scene.mats[scene.anchor_mat[ti] as usize];
                            tri(v, &scene.anchor[ti * 3..ti * 3 + 3], y0, y1, &v.light, |i, z, l| {
                                let i = i - lo;
                                if z < zb[i] { color[i] = blend(color[i], lut.shade(&m, l), ANCHOR_ALPHA); }
                            });
                        }
                    }
                    // 3. glass shell: fresnel alpha summed per pixel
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
                            color[i] = blend(color[i], (gl[0] << 16) | (gl[1] << 8) | gl[2], a);
                        }
                    }
                });
            }
        });
        let t3 = Instant::now();
        self.timing = ((t1 - t0).as_secs_f64(), (t2 - t1).as_secs_f64(), (t3 - t2).as_secs_f64());
        &mut self.color
    }
}

/// dst·(1−a) + src·a, a in 1/256.
#[inline]
pub fn blend(dst: u32, src: u32, a: u32) -> u32 {
    let ch = |sh: u32| (((dst >> sh & 255) * (256 - a) + (src >> sh & 255) * a) >> 8) << sh;
    ch(16) | ch(8) | ch(0)
}

fn background((cx, cy): (f32, f32)) -> Vec<u32> {
    // radial-gradient(circle at the stage centre, #20242c, #15171c 70%)
    let rmax = ((W as f32 / 2.).powi(2) + (H as f32 * 0.6).powi(2)).sqrt() * 0.7;
    let (a, b) = ([0x20, 0x24, 0x2c], [0x15, 0x17, 0x1c]);
    (0..W * H).map(|i| {
        let (x, y) = ((i % W) as f32, (i / W) as f32);
        let t = (((x - cx).powi(2) + (y - cy).powi(2)).sqrt() / rmax).min(1.);
        let ch = |k: usize| (a[k] as f32 + (b[k] as f32 - a[k] as f32) * t) as u32;
        (ch(0) << 16) | (ch(1) << 8) | ch(2)
    }).collect()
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
                let fpx16 = cam.fpx * 16.;
                let (cx16, cy16) = (cam.cx * 16., cam.cy * 16.);
                for &i in part {
                    let i = i as usize;
                    let p = sub(atlas.pos[i], cam.eye);
                    let (x, y, zz) = (dot(p, cam.r), dot(p, cam.u), dot(p, cam.f));
                    let iz = 1. / zz;
                    let nw = atlas.nrm[i];
                    let nc = [dot(nw, cam.r), dot(nw, cam.u), -dot(nw, cam.f)]; // +z towards the viewer
                    let sky_ground = 0.0423 + (1.0 - 0.0423) * (0.5 + 0.5 * nc[1]); // ground #3a3d44 ≈ 0.042 linear
                    let il = 1. / (x * x + y * y + zz * zz).sqrt();
                    let ndv = (-nc[0] * x - nc[1] * y + nc[2] * zz) * il;
                    let f = (1. - ndv.abs()).max(0.);
                    let fr = f * f * (0.8 + 0.2 * f); // ≈ f^2.2
                    unsafe {
                        // 4 sub-pixel bits
                        *sx.add(i) = (cx16 + x * iz * fpx16) as i32;
                        *sy.add(i) = (cy16 - y * iz * fpx16) as i32;
                        *z.add(i) = zz;
                        *light.add(i) = (1.6 * sky_ground + 1.7 * dot(nc, key).max(0.)) * std::f32::consts::FRAC_1_PI;
                        *glass.add(i) = 0.17 * (0.05 + 1.1 * fr);
                    }
                }
            });
        }
    });
}

/// Drop back faces and off-screen triangles; list the rest per screen band.
/// `out` has `bands` lists per producer thread: out[p * bands + band].
fn bin(tris: &[u32], v: &Verts, threads: usize, bands: usize, rows: usize, out: &mut [Vec<u32>]) {
    let nt = tris.len() / 3;
    let chunk = nt.div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (p, lists) in out.chunks_mut(bands).enumerate() {
            s.spawn(move || {
                for l in lists.iter_mut() { l.clear(); }
                let end = ((p + 1) * chunk).min(nt);
                for ti in (p * chunk).min(end)..end {
                    let (a, b, c) = (tris[ti * 3] as usize, tris[ti * 3 + 1] as usize, tris[ti * 3 + 2] as usize);
                    let area = (v.sx[b] - v.sx[a]) * (v.sy[c] - v.sy[a]) - (v.sy[b] - v.sy[a]) * (v.sx[c] - v.sx[a]);
                    if area * FRONT <= 0 { continue; }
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

/// Calls `px(index, z, a)` for every pixel centre inside the triangle within rows y0..y1, with z
/// and the vertex attribute interpolated. Fill rule: an edge owns its pixels iff
/// dy>0 || (dy==0 && dx>0) — antisymmetric, so shared edges are drawn exactly once.
#[inline(always)]
fn tri<F: FnMut(usize, f32, f32)>(v: &Verts, t: &[u32], y0: i32, y1: i32, attr: &[f32], mut px: F) {
    let (mut a, mut b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
    let area = (v.sx[b] - v.sx[a]) * (v.sy[c] - v.sy[a]) - (v.sy[b] - v.sy[a]) * (v.sx[c] - v.sx[a]);
    if area < 0 { std::mem::swap(&mut a, &mut b); }
    let (ax, ay, bx, by, cx, cy) = (v.sx[a], v.sy[a], v.sx[b], v.sy[b], v.sx[c], v.sy[c]);
    let area = area.abs();
    if area == 0 { return; }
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
    let (px0, py0) = (minx * 16 + 8, ry0 * 16 + 8);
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

// ---------------------------------------------------------------- framebuffer
/// fb0, double-buffered: draw into the page that is not on screen, then pan to it.
pub struct Fb { mem: *mut u8, stride: usize, shift: [u32; 4], fd: i32, var: [u32; 40], pages: usize, page: usize }

impl Fb {
    pub fn open() -> std::io::Result<Fb> {
        unsafe {
            // /dev/graphics/fb0 under Android's ueventd, /dev/fb0 under our own init
            let mut fd = libc::open(c"/dev/fb0".as_ptr(), libc::O_RDWR);
            if fd < 0 { fd = libc::open(c"/dev/graphics/fb0".as_ptr(), libc::O_RDWR); }
            if fd < 0 { return Err(std::io::Error::last_os_error()); }
            let mut var = [0u32; 40];
            if libc::ioctl(fd, 0x4600, var.as_mut_ptr()) != 0 { return Err(std::io::Error::last_os_error()); }
            let pages = (var[3] / var[1].max(1)).max(1) as usize;
            let stride = var[2] as usize * 4;
            let len = stride * var[3] as usize;
            let mem = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0);
            if mem == libc::MAP_FAILED { return Err(std::io::Error::last_os_error()); }
            Ok(Fb { mem: mem as *mut u8, stride, shift: [var[8], var[11], var[14], var[17]], fd, var, pages, page: 0 })
        }
    }

    pub fn describe(&self) -> String {
        format!("{}x{} virt {}x{} ({} pages) bpp {} r{} g{} b{} a{}", self.var[0], self.var[1], self.var[2], self.var[3],
            self.pages, self.var[6], self.shift[0], self.shift[1], self.shift[2], self.shift[3])
    }

    /// Copy a W×H 0x00RRGGBB image into the back page and pan to it.
    pub fn show(&mut self, img: &[u32]) {
        let yres = self.var[1] as usize;
        let next = if self.pages > 1 { (self.page + 1) % self.pages } else { 0 };
        let base = next * yres;
        let [r, g, b, a] = self.shift;
        for y in 0..H.min(yres) {
            let row = unsafe { std::slice::from_raw_parts_mut(self.mem.add((base + y) * self.stride) as *mut u32, W) };
            for (d, &c) in row.iter_mut().zip(&img[y * W..(y + 1) * W]) {
                *d = ((c >> 16 & 255) << r) | ((c >> 8 & 255) << g) | ((c & 255) << b) | (0xff << a);
            }
        }
        self.var[4] = 0;
        self.var[5] = base as u32;
        unsafe { libc::ioctl(self.fd, 0x4606, self.var.as_mut_ptr()); }
        self.page = next;
    }

    /// Unblank (true) or blank (false) the panel.
    pub fn blank(&mut self, off: bool) {
        unsafe { libc::ioctl(self.fd, 0x4611, if off { 4 } else { 0 }); }
    }
}

/// Write a W×H image as binary PPM (host checks).
pub fn write_ppm(path: &str, img: &[u32]) -> std::io::Result<()> {
    let mut ppm = format!("P6 {W} {H} 255\n").into_bytes();
    for c in img { ppm.extend([(c >> 16) as u8, (c >> 8) as u8, *c as u8]); }
    std::fs::write(path, ppm)
}
