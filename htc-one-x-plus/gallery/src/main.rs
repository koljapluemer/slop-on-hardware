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

mod camera;
mod caption;
mod gfx;
mod input;
mod photos;
mod store;
mod ui;

use gfx::{Fb, Rgb};
use input::{Ev, Input};
use store::Store;
use ui::App;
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
const POWER_HOLD: Duration = Duration::from_secs(2);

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

fn power_off() -> io::Error {
    camera::cancel();
    unsafe { libc::sync() };

    let userdata = cstr(USERDATA);
    for attempt in 0..10 {
        if unsafe { libc::umount(userdata.as_ptr()) } == 0 {
            log("userdata unmounted for power-off");
            break;
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ENOENT | libc::EINVAL) => break,
            Some(libc::EBUSY) if attempt < 9 => sleep(Duration::from_millis(50)),
            _ => {
                log(&format!("unmount userdata: {error}"));
                if let Err(e) = mount("none", USERDATA, "", libc::MS_REMOUNT | libc::MS_RDONLY | libc::MS_NOATIME, None) {
                    log(&format!("remount userdata read-only: {e}"));
                }
                break;
            }
        }
    }

    log("powering off");
    unsafe { libc::reboot(libc::LINUX_REBOOT_CMD_POWER_OFF) };
    io::Error::last_os_error()
}

struct PowerButton {
    held_at_boot: bool,
    started: Option<Instant>,
}

impl PowerButton {
    fn armed(&self, now: Instant) -> bool {
        self.started.is_some_and(|start| now.duration_since(start) >= POWER_HOLD)
    }

    fn event(&mut self, pressed: bool, now: Instant) -> bool {
        if pressed {
            if !self.held_at_boot {
                self.started.get_or_insert(now);
            }
            return false;
        }
        self.held_at_boot = false;
        let armed = self.armed(now);
        self.started = None;
        armed
    }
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
        let (pid, status) = camera::reap();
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
    let _ = fs::write("/sys/class/firmware/timeout", "20");
    let _ = fs::create_dir_all("/dev/log");
    for name in ["main", "radio", "events", "system"] {
        let _ = std::os::unix::fs::symlink(format!("/dev/log_{name}"), format!("/dev/log/{name}"));
    }
    match mount("/dev/mmcblk0p14", USERDATA, "ext4", libc::MS_NOATIME, None) {
        Ok(()) => log("userdata mounted"),
        Err(e) => log(&format!("mount userdata: {e}")),
    }
    for c in 0..4 {
        let _ = fs::write(format!("/sys/devices/system/cpu/cpu{c}/cpufreq/scaling_governor"), "ondemand");
    }
    let _ = fs::write("/sys/class/backlight/tegra-pwm-bl/brightness", "120");
    let _ = Command::new("/bin/busybox").args(["--install", "-s", "/bin"]).status();

    let mut children = vec![
        Child { name: "htcbatt", argv: &["/system/bin/htcbatt"], pid: None, starts: 0 },
        Child { name: "servicemanager", argv: &["/system/bin/servicemanager"], pid: None, starts: 0 },
    ];
    let debug = Path::new("/sbin/adbd").exists();
    if debug {
        children.push(Child { name: "adbd", argv: &["/sbin/adbd"], pid: None, starts: 0 });
    } else {
        let _ = fs::write(HTC_SWITCH, "0");
    }
    *CHILDREN.lock().unwrap() = children;
    CHILDREN.lock().unwrap().iter_mut().for_each(spawn);
    if debug {
        std::thread::spawn(|| {
            sleep(Duration::from_millis(500));
            let r = match usb_adb() {
                Ok(()) => "adb switch ok".to_string(),
                Err(e) => format!("adb switch failed: {e}"),
            };
            log(&format!("usb gadget: {r}"));
        });
    }
    std::thread::spawn(supervise);
}

// ---- app loop -------------------------------------------------------------
fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn run(mut fb: Fb) -> ! {
    let mut app = App::new(Store::open(format!("{USERDATA}/gallery")), unix_now() as u64 ^ 0x9e37_79b9_7f4a_7c15);
    let mut input = Input::open();
    let mut power = PowerButton { held_at_boot: input.power_pressed(), started: None };
    let mut release_prompt = false;
    loop {
        let evs = input.poll(app.input_timeout_ms());
        let (now, unix) = (Instant::now(), unix_now());
        for e in evs {
            if !matches!(e, Ev::Move(..)) {
                log(&format!("{e:?}"));
            }
            if let Ev::Power(pressed) = e {
                if power.event(pressed, now) {
                    app.power_message("Shutting down…");
                    fb.blit(&app.cv);
                    let error = power_off();
                    log(&format!("power-off failed: {error}"));
                    app.power_message("Could not turn off");
                    fb.blit(&app.cv);
                    loop {
                        sleep(Duration::from_secs(60));
                    }
                }
                continue;
            }
            if power.armed(now) {
                continue;
            }
            app.event(e, now, unix);
            if app.dirty {
                app.render(unix, now);
                fb.blit_with_viewfinder(&app.cv, app.viewfinder());
            }
        }
        if power.armed(now) {
            if !release_prompt {
                app.power_message("Release Power to turn off");
                fb.blit(&app.cv);
                release_prompt = true;
            }
            continue;
        }
        app.tick(now);
        let redraw = app.dirty;
        let preview_changed = app.preview_changed();
        if redraw {
            app.render(unix, now);
        }
        if redraw || preview_changed {
            fb.blit_with_viewfinder(&app.cv, app.viewfinder());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_off_requires_a_fresh_two_second_hold_and_release() {
        let time = Instant::now();
        let mut power = PowerButton { held_at_boot: true, started: None };
        assert!(!power.event(true, time));
        assert!(!power.event(false, time + Duration::from_secs(5)));

        assert!(!power.event(true, time));
        assert!(!power.event(false, time + Duration::from_millis(1999)));
        assert!(!power.armed(time + Duration::from_secs(3)));

        assert!(!power.event(true, time));
        assert!(power.armed(time + POWER_HOLD));
        assert!(power.event(false, time + POWER_HOLD));
        assert!(!power.event(false, time + POWER_HOLD));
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
            run(fb)
        }
        Err(e) => {
            log(&format!("framebuffer: {e}"));
            loop {
                sleep(Duration::from_secs(3600));
            }
        }
    }
}
