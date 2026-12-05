//! x5init — PID 1 bring-up test for the ZTE Amazing X5 (MT6752), on the stock 3.10 kernel.
//!
//! Mounts /proc, /sys, /dev (tmpfs + mknod from /sys/class: the kernel has no devtmpfs), paints
//! the screen blue as proof of life, turns USB into a CDC-ACM serial gadget with a busybox root
//! shell (same IDs as the J2, 04e8:6860, so its host rule and scripts/fcsh.py work), and runs
//! the app (x5brain) in a loop: `/tmp/app` if present (pushed for development with
//! scripts/x5push.py, then `kill $(pidof app)`), else `/bin/app`.
//!
//! From the shell: `/init reboot [bootloader|recovery]`, `/init poweroff`.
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

fn log(msg: &str) {
    if let Ok(mut f) = OpenOptions::new().write(true).open("/dev/kmsg") {
        let _ = f.write_all(format!("<3>x5init: {msg}\n").as_bytes());
    }
}

fn cstr(s: impl AsRef<[u8]>) -> CString {
    CString::new(s.as_ref()).expect("nul in string")
}

fn mount(src: &str, target: &str, fstype: &str, data: Option<&str>) -> io::Result<()> {
    let _ = fs::create_dir_all(target);
    let (s, t, f) = (cstr(src), cstr(target), cstr(fstype));
    let d = data.map(cstr);
    let dp = d.as_ref().map_or(std::ptr::null(), |d| d.as_ptr() as *const libc::c_void);
    if unsafe { libc::mount(s.as_ptr(), t.as_ptr(), f.as_ptr(), 0, dp) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Create /dev nodes for everything in /sys/class and /sys/block (no devtmpfs on this kernel).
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

/// Fill the visible framebuffer with one colour and pan to it.
fn paint(rgb: (u8, u8, u8)) -> io::Result<()> {
    let path = ["/dev/graphics/fb0", "/dev/fb0"].into_iter().find(|p| Path::new(p).exists())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no fb0"))?;
    let f = OpenOptions::new().read(true).write(true).open(path)?;
    use std::os::fd::AsRawFd;
    let fd = f.as_raw_fd();
    let mut var = [0u32; 40];
    if unsafe { libc::ioctl(fd, 0x4600, var.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let (w, h, vw) = (var[0] as usize, var[1] as usize, var[2] as usize);
    log(&format!("fb {}x{} virt {}x{} bpp {} r{} g{} b{} a{}", w, h, vw, var[3], var[6], var[8], var[11], var[14], var[17]));
    let len = vw * 4 * var[3] as usize;
    let mem = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0) };
    if mem == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    let px = ((rgb.0 as u32) << var[8]) | ((rgb.1 as u32) << var[11]) | ((rgb.2 as u32) << var[14]) | (0xff << var[17]);
    let buf = unsafe { std::slice::from_raw_parts_mut(mem as *mut u32, vw * h) };
    buf.fill(px);
    var[4] = 0;
    var[5] = 0;
    unsafe {
        libc::ioctl(fd, 0x4606, var.as_mut_ptr());
        libc::munmap(mem, len);
    }
    Ok(())
}

/// One-shot test boots: clear the "boot-recovery" request in misc (`para`, mmcblk0p10) so that the
/// next reset boots Android again, whose /proc/last_kmsg then shows this boot. Only touches the
/// first 32 bytes, and only if they hold exactly that request.
fn clear_bcb() {
    use std::io::{Read, Seek, SeekFrom};
    let r = (|| -> io::Result<String> {
        let mut f = OpenOptions::new().read(true).write(true).open("/dev/mmcblk0p10")?;
        let mut cmd = [0u8; 32];
        f.read_exact(&mut cmd)?;
        if !cmd.starts_with(b"boot-recovery\0") {
            return Ok(format!("misc holds {:?}, left alone", String::from_utf8_lossy(&cmd).trim_end_matches('\0')));
        }
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&[0u8; 32])?;
        f.sync_all()?;
        Ok("cleared boot-recovery in misc".into())
    })();
    match r {
        Ok(m) => log(&m),
        Err(e) => log(&format!("misc: {e}")),
    }
}

// ---- USB serial -------------------------------------------------------------
fn usb_acm() -> io::Result<()> {
    let g = Path::new(GADGET);
    let w = |f: &str, v: &str| fs::write(g.join(f), v).map_err(|e| io::Error::new(e.kind(), format!("{f}: {e}")));
    w("enable", "0")?;
    w("idVendor", "04e8")?;
    w("idProduct", "6860")?;
    let _ = w("iManufacturer", "expensive-flashcard");
    let _ = w("iProduct", "x5init");
    let _ = w("iSerial", "x5init0");
    if g.join("f_acm/instances").exists() {
        let _ = w("f_acm/instances", "1");
    }
    w("functions", "acm")?;
    w("enable", "1")?;
    Ok(())
}

fn spawn_shell() -> io::Result<i32> {
    let tty = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY).open(TTY)?;
    let child = unsafe {
        Command::new(BUSYBOX)
            .arg("sh")
            .env_clear()
            .env("PATH", "/bin:/sbin")
            .env("HOME", "/")
            .env("TERM", "linux")
            .env("PS1", "fc:\\w# ") // same prompt as the J2, which scripts/fcsh.py strips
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

fn spawn_app() -> Option<i32> {
    let bin = ["/tmp/app", "/bin/app"].into_iter().find(|p| Path::new(p).exists())?;
    match Command::new(bin).arg("/brain.bin").spawn() {
        Ok(ch) => {
            log(&format!("{bin} pid {}", ch.id()));
            Some(ch.id() as i32)
        }
        Err(e) => {
            log(&format!("{bin}: {e}"));
            None
        }
    }
}

fn reboot(arg: &str) -> ! {
    unsafe { libc::sync() };
    let a = cstr(arg);
    unsafe {
        libc::syscall(libc::SYS_reboot, libc::LINUX_REBOOT_MAGIC1, libc::LINUX_REBOOT_MAGIC2,
                      libc::LINUX_REBOOT_CMD_RESTART2, a.as_ptr());
    }
    eprintln!("reboot failed: {}", io::Error::last_os_error());
    std::process::exit(1)
}

fn poweroff() -> ! {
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
        _ => {}
    }
    if std::process::id() != 1 {
        eprintln!("x5init: not PID 1; only `reboot [bootloader|recovery]` / `poweroff` work here");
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
    // MTK watchdog kicker, as the stock init.mt6752.rc does ("# watch dog kicker"). Without it the
    // hardware watchdog armed by the bootloader resets the phone ~20 s after boot (seen as a 24.5 s
    // boot loop). Format: "<mode> <kick interval s> <timeout s>".
    let wdk = fs::write("/proc/wdk", "0 20 30"); // logged once /dev/kmsg exists
    let _ = mount("tmpfs", "/dev", "tmpfs", Some("mode=0755"));
    let n = populate_dev();
    log(&format!("created {n} device nodes; /proc/wdk: {wdk:?}"));
    clear_bcb();
    let _ = mount("tmpfs", "/tmp", "tmpfs", None);
    let _ = fs::create_dir_all("/dev/pts");
    let _ = mount("devpts", "/dev/pts", "devpts", None);
    log("x5init up");

    // Like the J2: keep every input device open for the lifetime of init.
    let _inputs: Vec<File> = (0..16).filter_map(|i| File::open(format!("/dev/input/event{i}")).ok()).collect();

    log("stage: framebuffer");
    let _ = fs::write("/sys/class/leds/lcd-backlight/brightness", "160");
    match paint((0, 0, 200)) {
        Ok(()) => log("stage: blue"),
        Err(e) => log(&format!("framebuffer: {e}")),
    }

    log("stage: usb");
    match usb_acm() {
        Ok(()) => log("usb gadget configured"),
        Err(e) => log(&format!("usb gadget failed: {e}")),
    }
    let _ = Command::new(BUSYBOX).args(["--install", "-s", "/bin"]).status();

    log("stage: app");
    let mut app = spawn_app();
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
            if Some(pid) == app {
                log(&format!("app exited ({status:#x}), restarting in 2 s"));
                sleep(Duration::from_secs(2));
                app = spawn_app();
            }
            continue;
        }
        sleep(Duration::from_millis(500));
    }
}
