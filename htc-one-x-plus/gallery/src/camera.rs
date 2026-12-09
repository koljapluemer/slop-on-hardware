//! Run the Carbon camera helper without blocking the gallery's input loop.

use crate::photos::{self, Image};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const JPEG: &str = "/tmp/gallery-shot.jpg";
const LOG: &str = "/tmp/gallery-camera.log";
const PREVIEW: &str = "/tmp/gallery-view.ppm";
const PREVIEW_TMP: &str = "/tmp/gallery-view.ppm.tmp";
const CAMERA_ID: &str = "0";
const ROTATION: u16 = 90;

pub struct Draft {
    pub jpeg: Vec<u8>,
    pub image: Image,
    pub taken_at: i64,
    pub rotation: u16,
}

struct Shot {
    pid: i32,
    deadline: Instant,
    shutter: Option<ChildStdin>,
    done: Option<Sender<Result<(), String>>>,
}

static SHOT: Mutex<Option<Shot>> = Mutex::new(None);

pub fn start() -> io::Result<Receiver<Result<Draft, String>>> {
    let mut slot = SHOT.lock().unwrap();
    if slot.is_some() {
        return Err(io::Error::other("camera still shutting down"));
    }
    let _ = fs::remove_file(JPEG);
    let _ = fs::remove_file(PREVIEW);
    let _ = fs::remove_file(PREVIEW_TMP);
    let output = File::create(LOG)?;
    let mut child = Command::new("/bin/camshot")
        .args([JPEG, "gralloc", CAMERA_ID, "/system/lib/hw/camera.tegra.so", PREVIEW])
        .env_clear()
        .env("LD_LIBRARY_PATH", "/system/lib")
        .env("LD_PRELOAD", "/bin/libsensorshim.so")
        .env("ANDROID_ROOT", "/system")
        .env("ANDROID_DATA", "/data")
        .stdin(Stdio::piped())
        .stdout(output.try_clone()?)
        .stderr(output)
        .spawn()?;
    let (done, status) = mpsc::channel();
    *slot = Some(Shot {
        pid: child.id() as i32,
        deadline: Instant::now() + Duration::from_secs(20),
        shutter: child.stdin.take(),
        done: Some(done),
    });
    let (result, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let captured = wait_for_shot(status).and_then(|()| {
            let taken_at = fs::metadata(JPEG).map_err(|e| e.to_string())?.mtime();
            let jpeg = fs::read(JPEG).map_err(|e| e.to_string())?;
            let image = photos::decode(&jpeg, ROTATION)?;
            Ok(Draft { jpeg, image, taken_at, rotation: ROTATION })
        });
        let _ = fs::remove_file(JPEG);
        let _ = fs::remove_file(PREVIEW);
        let _ = fs::remove_file(PREVIEW_TMP);
        let _ = result.send(captured);
    });
    Ok(rx)
}

pub fn shutter() -> io::Result<()> {
    let mut slot = SHOT.lock().unwrap();
    let shot = slot.as_mut().ok_or_else(|| io::Error::other("camera has stopped"))?;
    let mut input = shot.shutter.take().ok_or_else(|| io::Error::other("shutter unavailable"))?;
    shot.deadline = Instant::now() + Duration::from_secs(30);
    input.write_all(b"s")
}

pub fn cancel() {
    if let Some(shot) = SHOT.lock().unwrap().as_mut() {
        shot.shutter.take(); // EOF wakes the helper so it can release the HAL.
        shot.deadline = shot.deadline.min(Instant::now() + Duration::from_secs(7));
    }
}

pub fn preview(last_inode: &mut Option<u64>) -> Option<Image> {
    let frame = File::open(PREVIEW).ok()?;
    let inode = frame.metadata().ok()?.ino();
    if *last_inode == Some(inode) {
        return None;
    }
    let mut data = Vec::new();
    frame.take(320 * 320 * 3 + 64).read_to_end(&mut data).ok()?;
    let image = decode_preview(&data)?;
    *last_inode = Some(inode);
    if let Some(shot) = SHOT.lock().unwrap().as_mut().filter(|s| s.shutter.is_some()) {
        shot.deadline = Instant::now() + Duration::from_secs(10);
    }
    Some(image)
}

fn decode_preview(data: &[u8]) -> Option<Image> {
    let mut parts = data.splitn(4, |&b| b == b'\n');
    if parts.next()? != b"P6" {
        return None;
    }
    let mut dimensions = std::str::from_utf8(parts.next()?).ok()?.split_ascii_whitespace();
    let w: usize = dimensions.next()?.parse().ok()?;
    let h: usize = dimensions.next()?.parse().ok()?;
    if !(1..=320).contains(&w) || !(1..=320).contains(&h) || parts.next()? != b"255" {
        return None;
    }
    let rgb = parts.next()?;
    (rgb.len() == w * h * 3).then(|| photos::fit(rgb, w, h, 3, ROTATION))
}

/// PID 1 reaps all children here, including orphans adopted from adb.
pub fn reap() -> (i32, i32) {
    let mut slot = SHOT.lock().unwrap();
    let mut status = 0;
    let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
    if let Some(shot) = slot.as_mut() {
        if pid == shot.pid {
            if let Some(done) = shot.done.take() {
                let result = if status == 0 { Ok(()) } else { Err(format!("camshot exited with status {status:#x}")) };
                let _ = done.send(result);
            }
            *slot = None;
        } else if Instant::now() >= shot.deadline {
            if let Some(done) = shot.done.take() {
                unsafe { libc::kill(shot.pid, libc::SIGKILL) };
                let _ = done.send(Err("camera timed out".into()));
            }
        }
    }
    (pid, status)
}

fn wait_for_shot(status: Receiver<Result<(), String>>) -> Result<(), String> {
    loop {
        match status.recv_timeout(Duration::from_millis(100)) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Disconnected) => return Err("camera status unavailable".into()),
            Err(RecvTimeoutError::Timeout) => load_firmware(),
        }
    }
}

/// This kernel makes camera firmware requests through sysfs instead of reading the files.
fn load_firmware() {
    let Ok(requests) = fs::read_dir("/sys/class/firmware") else { return };
    for request in requests.flatten() {
        let path = request.path();
        let Ok(event) = fs::read_to_string(path.join("uevent")) else { continue };
        let Some(name) = event.lines().find_map(|line| line.strip_prefix("FIRMWARE=")) else { continue };
        let loading = path.join("loading");
        let load = || -> io::Result<()> {
            let mut firmware = File::open(format!("/system/etc/firmware/{name}"))?;
            fs::write(&loading, "1")?;
            io::copy(&mut firmware, &mut File::create(path.join("data"))?)?;
            fs::write(&loading, "0")
        };
        if let Err(e) = load() {
            crate::log(&format!("firmware {name}: {e}"));
            let _ = fs::write(&loading, "-1");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::Rgb;

    #[test]
    fn preview_uses_the_same_portrait_rotation_as_the_still() {
        let frame = b"P6\n2 1\n255\n\xff\0\0\0\0\xff";
        let image = decode_preview(frame).unwrap();
        assert_eq!((image.w, image.h), (1, 2));
        assert_eq!(image.px, [Rgb(255, 0, 0), Rgb(0, 0, 255)]);
        assert!(decode_preview(&frame[..frame.len() - 1]).is_none());
    }
}
