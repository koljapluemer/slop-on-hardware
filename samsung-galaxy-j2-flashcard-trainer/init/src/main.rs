//! fcinit — PID 1 for the SM-J200H: boots the system, then runs the flashcard app.
//!
//! Brings up /proc, /sys, /dev, then hands the screen and input over to `app`.
//! Everything not needed for the first frame runs on other threads: the app
//! (fonts, decks, SD card) is built while the framebuffer comes up, and the USB
//! port is turned into a CDC-ACM serial gadget with a busybox shell on it.
//!
//! Boot stage (below R|G|B test stripes), visible only briefly:
//!   blue = framebuffer ok. USB gadget results are only logged (dmesg).
//!
//! Also usable as a helper from the shell: `/init reboot [download|recovery]`,
//! `/init poweroff`.

// musl's malloc is slow: font parsing at boot takes half the time with dlmalloc.
#[global_allocator]
static ALLOC: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

mod app;
mod charger;
mod arabic;
mod deck;
mod fsrs;
mod gfx;
mod input;
mod md;
mod power;
mod store;

use gfx::{Fb, Rgb};
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

const BUSYBOX: &str = "/bin/busybox";
const TTY: &str = "/dev/ttyGS0";
const GADGET: &str = "/sys/class/android_usb/android0";

const BLUE: Rgb = Rgb(0, 0, 200);

pub(crate) fn log(msg: &str) {
    if let Ok(mut f) = OpenOptions::new().write(true).open("/dev/kmsg") {
        let _ = f.write_all(format!("<3>fcinit: {msg}\n").as_bytes());
    }
}

fn cstr(s: impl AsRef<[u8]>) -> CString {
    CString::new(s.as_ref()).expect("nul in string")
}

pub(crate) fn mount(src: &str, target: &str, fstype: &str, data: Option<&str>) -> io::Result<()> {
    let _ = fs::create_dir_all(target);
    let (s, t, f) = (cstr(src), cstr(target), cstr(fstype));
    let d = data.map(cstr);
    let dp = d.as_ref().map_or(std::ptr::null(), |d| d.as_ptr() as *const libc::c_void);
    if unsafe { libc::mount(s.as_ptr(), t.as_ptr(), f.as_ptr(), 0, dp) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Create /dev nodes for everything in /sys/class (needed if no devtmpfs).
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
            if unsafe { libc::mknod(c.as_ptr(), kind | 0o600, libc::makedev(maj, min)) } == 0 {
                made += 1;
            }
        }
    }
    made
}

fn stage(fb: &mut Option<Fb>, c: Rgb, what: &str) {
    log(&format!("stage: {what}"));
    if let Some(fb) = fb {
        fb.stage(c);
    }
}

// ---- USB serial -------------------------------------------------------------
fn usb_acm() -> io::Result<()> {
    let g = Path::new(GADGET);
    let funcs: Vec<String> = fs::read_dir(g)?
        .flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_prefix("f_")).map(str::to_owned))
        .collect();
    log(&format!("gadget functions available: {funcs:?}"));
    let w = |f: &str, v: &str| {
        fs::write(g.join(f), v).map_err(|e| io::Error::new(e.kind(), format!("{f}: {e}")))
    };
    w("enable", "0")?;
    w("idVendor", "04e8")?;
    w("idProduct", "6860")?;
    let _ = w("iManufacturer", "expensive-flashcard");
    let _ = w("iProduct", "fcinit");
    let _ = w("iSerial", "fcinit0");
    if g.join("f_acm/instances").exists() {
        let _ = w("f_acm/instances", "1");
    }
    w("functions", "acm")?;
    w("enable", "1")?;
    Ok(())
}

fn spawn_shell() -> io::Result<i32> {
    let tty = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(TTY)?;
    let child = unsafe {
        Command::new(BUSYBOX)
            .arg("sh")
            .env_clear()
            .env("PATH", "/bin:/sbin")
            .env("HOME", "/")
            .env("TERM", "linux")
            .env("PS1", "fc:\\w# ")
            .current_dir("/")
            .stdin(tty.try_clone()?)
            .stdout(tty.try_clone()?)
            .stderr(tty)
            .pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY as _, 0);
                Ok(())
            })
            .spawn()?
    };
    Ok(child.id() as i32)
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

/// Flush and detach the SD card, then cut power. State files are already
/// fsync'ed after every answer; this just makes sure reviews.log and the FAT
/// metadata are on the card too.
pub(crate) fn poweroff() -> ! {
    unsafe { libc::sync() };
    let sd = cstr("/mnt/sd");
    if unsafe { libc::umount2(sd.as_ptr(), 0) } != 0 {
        log(&format!("umount /mnt/sd: {}", io::Error::last_os_error()));
        // something still has a file open: at least make it read-only
        let (src, fs) = (cstr("/dev/mmcblk1p1"), cstr("vfat"));
        unsafe {
            libc::mount(src.as_ptr(), sd.as_ptr(), fs.as_ptr(), libc::MS_REMOUNT | libc::MS_RDONLY,
                        std::ptr::null());
        }
    }
    log("power off");
    unsafe {
        libc::sync();
        libc::syscall(libc::SYS_reboot, libc::LINUX_REBOOT_MAGIC1, libc::LINUX_REBOOT_MAGIC2,
                      libc::LINUX_REBOOT_CMD_POWER_OFF, std::ptr::null::<libc::c_void>());
    }
    eprintln!("poweroff failed: {}", io::Error::last_os_error());
    std::process::exit(1)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("reboot") => reboot(args.get(2).map_or("", String::as_str)),
        Some("poweroff") => poweroff(),
        Some("bench") => return app::bench(),
        _ => {}
    }
    if std::process::id() != 1 {
        eprintln!("fcinit: not PID 1; only `{} reboot [download|recovery]` / `poweroff` work here", args[0]);
        std::process::exit(2);
    }
    std::panic::set_hook(Box::new(|info| {
        log(&format!("PANIC: {info}"));
        loop {
            sleep(Duration::from_secs(3600)); // never let PID 1 exit
        }
    }));

    for (src, dst, fs) in [("proc", "/proc", "proc"), ("sysfs", "/sys", "sysfs")] {
        if let Err(e) = mount(src, dst, fs, None) {
            log(&format!("mount {dst}: {e}"));
        }
    }
    match mount("devtmpfs", "/dev", "devtmpfs", None) {
        Ok(()) => log("devtmpfs mounted"),
        Err(e) => {
            log(&format!("devtmpfs: {e}; falling back to tmpfs + mknod"));
            let _ = mount("tmpfs", "/dev", "tmpfs", Some("mode=0755"));
        }
    }
    let n = populate_dev();
    let _ = mount("tmpfs", "/tmp", "tmpfs", None);
    let _ = fs::create_dir_all("/mnt/sd");
    log(&format!("fcinit up, created {n} device nodes"));

    let charger = charger::is_charger_boot();
    let app = (!charger).then(app::prepare);

    // Keep every input device open for the lifetime of init. Samsung's touchkey
    // driver (tc300k) hangs in its late_resume handler if nobody has the device
    // open, which wedges the whole early-suspend workqueue.
    let _inputs: Vec<File> = (0..16)
        .filter_map(|i| File::open(format!("/dev/input/event{i}")).ok())
        .collect();
    log(&format!("holding {} input devices open", _inputs.len()));

    let _ = fs::write("/sys/class/backlight/panel/brightness", "160");
    let mut fb = match Fb::open() {
        Ok(fb) => Some(fb),
        Err(e) => {
            log(&format!("framebuffer: {e}"));
            None
        }
    };
    stage(&mut fb, BLUE, "framebuffer ok");

    std::thread::spawn(|| {
        match usb_acm() {
            Ok(()) => log("usb gadget configured"),
            Err(e) => log(&format!("usb gadget failed: {e}")),
        }
        // busybox applet symlinks in /bin
        let _ = Command::new(BUSYBOX).args(["--install", "-s", "/bin"]).status();
        supervise_shell()
    });
    match app {
        Some(app) => app::run(fb, app),
        None => charger::run(fb),
    }
}

/// Keep a busybox shell on the USB serial port and reap all orphans (we are init).
fn supervise_shell() {
    let started = Instant::now();
    let mut shell: Option<i32> = None;
    let mut warned = false;
    loop {
        if shell.is_none() {
            populate_dev();
            if Path::new(TTY).exists() {
                match spawn_shell() {
                    Ok(pid) => {
                        log(&format!("shell pid {pid} on {TTY}"));
                        shell = Some(pid);
                    }
                    Err(e) => log(&format!("spawn shell: {e}")),
                }
            } else if !warned && started.elapsed() > Duration::from_secs(15) {
                warned = true;
                log("no ttyGS0 after 15s");
            }
        }
        let mut status = 0;
        let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
        if pid > 0 {
            if Some(pid) == shell {
                shell = None;
            }
            continue;
        }
        sleep(Duration::from_millis(500));
    }
}
