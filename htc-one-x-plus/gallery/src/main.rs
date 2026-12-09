//! gallery — PID 1 for the HTC One X+: boots the phone, then runs the makerspace gallery.
//!
//! Boot: /proc, /sys, /dev (tmpfs + mknod from sysfs, the kernel has no devtmpfs), Carbon's
//! `system` read-only (htcbatt, adbd's shell, later the camera HAL), the Android properties
//! snapshot, userdata at /mnt/userdata. Children, restarted if they die:
//!   htcbatt  HTC's userspace charging algorithm (static, from Carbon's system)
//!   adbd     Carbon's static adbd on the f_adb gadget: root `adb shell`/push/pull, no keys
//!
//! Also usable from the shell: `/init reboot [recovery|bootloader]`.

// musl's malloc is slow (font parsing takes twice as long on the J2).
#[global_allocator]
static ALLOC: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

mod gfx;
mod input;

use gfx::{Canvas, Fb, Fonts, Rgb, Wt, H, W};
use input::{Ev, Input};
use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

const USERDATA: &str = "/mnt/userdata";
const GADGET: &str = "/sys/class/android_usb/android0";
const PATH: &str = "/sbin:/bin:/system/bin:/system/xbin";

pub(crate) fn log(msg: &str) {
    if let Ok(mut f) = OpenOptions::new().write(true).open("/dev/kmsg") {
        let _ = f.write_all(format!("<3>gallery: {msg}\n").as_bytes());
    }
}

fn cstr(s: impl AsRef<[u8]>) -> CString {
    CString::new(s.as_ref()).expect("nul in string")
}

pub(crate) fn mount(src: &str, target: &str, fstype: &str, flags: libc::c_ulong, data: Option<&str>) -> io::Result<()> {
    let _ = fs::create_dir_all(target);
    let (s, t, f) = (cstr(src), cstr(target), cstr(fstype));
    let d = data.map(cstr);
    let dp = d.as_ref().map_or(std::ptr::null(), |d| d.as_ptr() as *const libc::c_void);
    if unsafe { libc::mount(s.as_ptr(), t.as_ptr(), f.as_ptr(), flags, dp) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Create /dev nodes for everything in /sys/class (the kernel has no devtmpfs).
fn populate_dev() -> usize {
    let mut made = 0;
    let Ok(classes) = fs::read_dir("/sys/class") else { return 0 };
    for class in classes.flatten() {
        let is_block = class.file_name() == "block";
        let Ok(devs) = fs::read_dir(class.path()) else { continue };
        for dev in devs.flatten() {
            let p = dev.path();
            let Ok(mm) = fs::read_to_string(p.join("dev")) else { continue };
            let Some((maj, min)) = mm.trim().split_once(':') else { continue };
            let (Ok(maj), Ok(min)) = (maj.parse::<u32>(), min.parse::<u32>()) else { continue };
            let name = fs::read_to_string(p.join("uevent"))
                .ok()
                .and_then(|u| u.lines().find_map(|l| l.strip_prefix("DEVNAME=").map(str::to_owned)))
                .unwrap_or_else(|| dev.file_name().to_string_lossy().into_owned());
            let path = Path::new("/dev").join(&name);
            if path.exists() {
                continue;
            }
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let kind = if is_block { libc::S_IFBLK } else { libc::S_IFCHR };
            let c = cstr(path.as_os_str().as_bytes());
            if unsafe { libc::mknod(c.as_ptr(), kind | 0o666, libc::makedev(maj, min)) } == 0 {
                made += 1;
            }
        }
    }
    made
}

pub(crate) fn reboot(arg: &str) -> ! {
    unsafe { libc::sync() };
    let a = cstr(arg);
    unsafe {
        libc::syscall(libc::SYS_reboot, libc::LINUX_REBOOT_MAGIC1, libc::LINUX_REBOOT_MAGIC2,
                      libc::LINUX_REBOOT_CMD_RESTART2, a.as_ptr());
    }
    eprintln!("reboot failed: {}", io::Error::last_os_error());
    std::process::exit(1)
}

// ---- children -----------------------------------------------------------------
struct Child {
    name: &'static str,
    argv: &'static [&'static str],
    pid: Option<i32>,
    starts: u32,
}

static CHILDREN: Mutex<Vec<Child>> = Mutex::new(Vec::new());

fn spawn(c: &mut Child) {
    let r = Command::new(c.argv[0])
        .args(&c.argv[1..])
        .env_clear()
        .env("PATH", PATH)
        .env("LD_LIBRARY_PATH", "/system/lib")
        .env("ANDROID_ROOT", "/system")
        .env("ANDROID_DATA", "/data")
        .env("HOME", "/data")
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    c.starts += 1;
    match r {
        Ok(ch) => {
            c.pid = Some(ch.id() as i32);
            log(&format!("{} started (pid {}, start {})", c.name, ch.id(), c.starts));
        }
        Err(e) => log(&format!("{}: {e}", c.name)),
    }
}

/// Reap every orphan (we are init) and restart children that died, at most every 5 s.
fn supervise() {
    let mut last_try = Instant::now();
    loop {
        let mut status = 0;
        let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
        let mut kids = CHILDREN.lock().unwrap();
        if pid > 0 {
            if let Some(c) = kids.iter_mut().find(|c| c.pid == Some(pid)) {
                log(&format!("{} (pid {pid}) exited, status {status:#x}", c.name));
                c.pid = None;
            }
            continue;
        }
        if last_try.elapsed() > Duration::from_secs(5) {
            last_try = Instant::now();
            kids.iter_mut().filter(|c| c.pid.is_none()).for_each(spawn);
        }
        drop(kids);
        sleep(Duration::from_millis(250));
    }
}

/// HTC's kernel switches gadget functions through a bitmask (Carbon's init.enrc2b.usb.rc:
/// 3 = mass_storage + adb); writing android0/functions has no effect there.
const HTC_SWITCH: &str = "/sys/devices/platform/android_usb/usb_function_switch";

fn usb_adb() -> io::Result<()> {
    if Path::new(HTC_SWITCH).exists() {
        return fs::write(HTC_SWITCH, "3").map_err(|e| io::Error::new(e.kind(), format!("usb_function_switch: {e}")));
    }
    let g = Path::new(GADGET);
    let w = |f: &str, v: &str| fs::write(g.join(f), v).map_err(|e| io::Error::new(e.kind(), format!("{f}: {e}")));
    w("enable", "0")?;
    w("idVendor", "18d1")?;
    w("idProduct", "4ee7")?;
    w("functions", "adb")?;
    w("enable", "1")
}

static USB_RESULT: Mutex<String> = Mutex::new(String::new());

// ---- boot -------------------------------------------------------------------
fn boot() {
    for (src, dst, fs_) in [("proc", "/proc", "proc"), ("sysfs", "/sys", "sysfs")] {
        if let Err(e) = mount(src, dst, fs_, 0, None) {
            log(&format!("mount {dst}: {e}"));
        }
    }
    let _ = mount("tmpfs", "/dev", "tmpfs", 0, Some("mode=0755"));
    let n = populate_dev();
    // adbd's interactive shell needs a pty
    let _ = mount("devpts", "/dev/pts", "devpts", 0, Some("mode=0620,ptmxmode=0666"));
    let _ = mount("tmpfs", "/data", "tmpfs", 0, Some("mode=0771"));
    let _ = mount("tmpfs", "/tmp", "tmpfs", 0, None);
    let _ = fs::create_dir_all("/data/local/tmp");
    log(&format!("gallery up, created {n} device nodes"));

    if let Err(e) = mount("/dev/mmcblk0p12", "/system", "ext4", libc::MS_RDONLY, None) {
        log(&format!("mount /system: {e}"));
    }
    // Android properties: a read-only snapshot of Carbon's property area (ro.secure=0 etc.)
    match fs::copy("/etc/properties.bin", "/dev/__properties__") {
        Ok(_) => {
            let _ = fs::set_permissions("/dev/__properties__", std::os::unix::fs::PermissionsExt::from_mode(0o444));
        }
        Err(e) => log(&format!("properties snapshot: {e}")),
    }
    let _ = fs::create_dir_all("/lib");
    let _ = std::os::unix::fs::symlink("/system/etc/firmware", "/lib/firmware");
    match mount("/dev/mmcblk0p14", USERDATA, "ext4", libc::MS_NOATIME, None) {
        Ok(()) => log("userdata mounted"),
        Err(e) => log(&format!("mount userdata: {e}")),
    }
    for c in 0..4 {
        let _ = fs::write(format!("/sys/devices/system/cpu/cpu{c}/cpufreq/scaling_governor"), "ondemand");
    }
    let _ = fs::write("/sys/class/backlight/tegra-pwm-bl/brightness", "120");
    let _ = Command::new("/bin/busybox").args(["--install", "-s", "/bin"]).status();

    *CHILDREN.lock().unwrap() = vec![
        Child { name: "htcbatt", argv: &["/system/bin/htcbatt"], pid: None, starts: 0 },
        Child { name: "adbd", argv: &["/sbin/adbd"], pid: None, starts: 0 },
    ];
    CHILDREN.lock().unwrap().iter_mut().for_each(spawn);
    std::thread::spawn(|| {
        sleep(Duration::from_millis(500));
        let r = match usb_adb() {
            Ok(()) => "adb switch ok".to_string(),
            Err(e) => format!("adb switch failed: {e}"),
        };
        log(&format!("usb gadget: {r}"));
        *USB_RESULT.lock().unwrap() = r;
    });
    std::thread::spawn(supervise);
}

// ---- step 1: calibration screen ---------------------------------------------
fn read(path: &str) -> String {
    fs::read_to_string(path).map(|s| s.trim().to_string()).unwrap_or_else(|_| "?".into())
}

fn status_lines() -> Vec<String> {
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let ud = cstr(USERDATA);
    let free = if unsafe { libc::statvfs(ud.as_ptr(), &mut st) } == 0 {
        format!("{:.1} GiB free", st.f_bavail as f64 * st.f_frsize as f64 / (1u64 << 30) as f64)
    } else {
        "not mounted".into()
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let kids: Vec<String> = CHILDREN.lock().unwrap().iter()
        .map(|c| format!("{} {}", c.name, c.pid.map_or("down".into(), |p| format!("pid {p}"))))
        .collect();
    vec![
        format!("uptime {} s, unix time {now}", read("/proc/uptime").split('.').next().unwrap_or("?")),
        format!("userdata: {free}"),
        kids.join(", "),
        format!("battery {} %, {}, usb {}",
            read("/sys/class/power_supply/battery/capacity"),
            read("/sys/class/power_supply/battery/status"),
            read("/sys/class/power_supply/usb/online")),
        format!("usb gadget: {} ({}), {}", read(&format!("{GADGET}/functions")), read(&format!("{GADGET}/state")),
            USB_RESULT.lock().unwrap()),
    ]
}

fn calibration(mut fb: Fb) -> ! {
    let mut fonts = Fonts::load();
    let mut cv = Canvas::new();
    let mut input = Input::open();
    let mut trail: Vec<(i32, i32)> = Vec::new();
    let mut last = String::from("touch the screen or the key bar");
    let mut last_draw = Instant::now() - Duration::from_secs(10);
    let white = Rgb(240, 240, 240);
    loop {
        let evs = input.poll(250);
        for e in &evs {
            let raw = input.touch.raw;
            if let Ev::Move(x, y) = *e {
                trail.push((x, y));
                continue;
            }
            match *e {
                Ev::Down(x, y) => {
                    trail.clear();
                    trail.push((x, y));
                    last = format!("down at {x},{y} (raw {},{})", raw.0, raw.1);
                }
                Ev::Move(..) => unreachable!(),
                Ev::Up(x, y) => last = format!("up at {x},{y} (raw {},{}), {} points", raw.0, raw.1, trail.len()),
                Ev::Key(k) => last = format!("KEY {k:?} (raw x {})", raw.0),
            }
            log(&last);
        }
        if evs.is_empty() && last_draw.elapsed() < Duration::from_secs(1) {
            continue;
        }
        last_draw = Instant::now();
        cv.clear(Rgb(20, 22, 28));
        // colour order check: the three bars must read red, green, blue
        for (i, (c, name)) in [(Rgb(255, 0, 0), "red"), (Rgb(0, 255, 0), "green"), (Rgb(0, 0, 255), "blue")].iter().enumerate() {
            cv.rect(i as i32 * W / 3, 0, W / 3, 90, *c);
            fonts.draw_c(&mut cv, (i as i32 * W / 3 + W / 6) as f32, 60.0, name, Wt::Bold, 34.0, Rgb(0, 0, 0));
        }
        fonts.draw(&mut cv, 30.0, 160.0, "HTC gallery — step 1", Wt::Bold, 44.0, white);
        for (i, l) in status_lines().iter().enumerate() {
            fonts.draw(&mut cv, 30.0, 220.0 + i as f32 * 40.0, l, Wt::Regular, 28.0, white);
        }
        fonts.draw(&mut cv, 30.0, 460.0, &last, Wt::SemiBold, 32.0, Rgb::hex(0xffd166));
        for w in trail.windows(2) {
            let (a, b) = (w[0], w[1]);
            let steps = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) / 3).max(1);
            for s in 0..=steps {
                let t = s as f32 / steps as f32;
                cv.circle(a.0 as f32 + (b.0 - a.0) as f32 * t, a.1 as f32 + (b.1 - a.1) as f32 * t, 5.0, Rgb::hex(0x4cc9f0));
            }
        }
        if let Some(&(x, y)) = trail.last() {
            cv.circle(x as f32, y as f32, 24.0, Rgb::hex(0xf72585));
        }
        fonts.draw_c(&mut cv, W as f32 / 2.0, H as f32 - 30.0, "back · home · recents below →", Wt::Regular, 26.0, Rgb(150, 150, 160));
        fb.blit(&cv);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("reboot") {
        reboot(args.get(2).map_or("", String::as_str));
    }
    if std::process::id() != 1 {
        eprintln!("gallery: not PID 1; only `{} reboot [recovery|bootloader]` works here", args[0]);
        std::process::exit(2);
    }
    std::panic::set_hook(Box::new(|info| {
        log(&format!("PANIC: {info}"));
        loop {
            sleep(Duration::from_secs(3600)); // never let PID 1 exit
        }
    }));
    boot();
    match Fb::open() {
        Ok(mut fb) => {
            fb.stage(Rgb(0, 0, 200));
            calibration(fb)
        }
        Err(e) => {
            log(&format!("framebuffer: {e}"));
            loop {
                sleep(Duration::from_secs(3600));
            }
        }
    }
}
