//! Cascadia's K93 buttons, backlight and power supply.
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::process::Command;

const BATTERY: &str = "/sys/class/power_supply/battery";
const BACKLIGHT: &str = "/sys/class/backlight/apple-pmu-wled";
const EVIOCGSW: u32 = 0x8004_451b;
pub const EVIOCGRAB: u32 = 0x4004_4590;

#[derive(Default, PartialEq, Eq)]
pub struct Battery {
    pub percent: Option<u8>,
    pub status: ChargeStatus,
}

#[derive(Default, PartialEq, Eq)]
pub enum ChargeStatus {
    Charging,
    Discharging,
    Full,
    NotCharging,
    #[default]
    Unknown,
}

impl Battery {
    pub fn read() -> Self {
        let data = fs::read_to_string(format!("{BATTERY}/uevent")).unwrap_or_default();
        Self::parse(&data)
    }

    fn parse(data: &str) -> Self {
        let mut battery = Self::default();
        for line in data.lines() {
            match line.split_once('=') {
                Some(("POWER_SUPPLY_PRESENT", "0")) => return Self::default(),
                Some(("POWER_SUPPLY_CAPACITY", value)) => {
                    battery.percent = value.parse::<u8>().ok().filter(|&n| n <= 100);
                }
                Some(("POWER_SUPPLY_STATUS", value)) => {
                    battery.status = match value {
                        "Charging" => ChargeStatus::Charging,
                        "Discharging" => ChargeStatus::Discharging,
                        "Full" => ChargeStatus::Full,
                        "Not charging" => ChargeStatus::NotCharging,
                        _ => ChargeStatus::Unknown,
                    };
                }
                _ => {}
            }
        }
        battery
    }
}

pub fn buttons() -> io::Result<File> {
    for entry in fs::read_dir("/sys/class/input")? {
        let entry = entry?;
        let name = entry.file_name();
        if name.to_string_lossy().starts_with("event")
            && fs::read_to_string(entry.path().join("device/name"))
                .is_ok_and(|s| s.trim() == "gpio-keys")
        {
            let file = File::open(std::path::Path::new("/dev/input").join(name))?;
            if unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGRAB as _, 1) } < 0 {
                return Err(io::Error::last_os_error());
            }
            return Ok(file);
        }
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "gpio-keys"))
}

pub fn brightness_mode(buttons: &File) -> bool {
    let mut switches = 0u32;
    unsafe { libc::ioctl(buttons.as_raw_fd(), EVIOCGSW as _, &mut switches) };
    switches & (1 << 14) != 0
}

pub fn adjust(up: bool, brightness: bool) -> io::Result<()> {
    if brightness {
        let read = |name| -> io::Result<i32> {
            fs::read_to_string(format!("{BACKLIGHT}/{name}"))?
                .trim()
                .parse()
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
        };
        let max = read("max_brightness")?.max(1);
        let level = (read("brightness")? + if up { 64 } else { -64 }).clamp(64.min(max), max);
        return fs::write(format!("{BACKLIGHT}/brightness"), format!("{level}\n"));
    }
    let status = Command::new("/usr/bin/amixer")
        .args([
            "-q",
            "-c",
            "iPad2",
            "sset",
            "Master",
            if up { "4+" } else { "4-" },
        ])
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("amixer exited with {status}")))
    }
}

/// Backlight off (FB_BLANK_POWERDOWN) or back on, as p105-keys does for Hold.
pub fn screen(on: bool) -> io::Result<()> {
    fs::write(format!("{BACKLIGHT}/bl_power"), if on { "0\n" } else { "4\n" })
}

/// BusyBox poweroff asks Cascadia stage2 to stop processes, sync and call
/// the kernel's PMU power-off handler.
pub fn poweroff() -> io::Result<()> {
    let status = Command::new("/sbin/poweroff").status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("poweroff exited with {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_reports_charge_independently_of_capacity() {
        let charging = Battery::parse("POWER_SUPPLY_STATUS=Charging\nPOWER_SUPPLY_CAPACITY=46\n");
        assert_eq!(charging.percent, Some(46));
        assert!(charging.status == ChargeStatus::Charging);
        let plugged =
            Battery::parse("POWER_SUPPLY_STATUS=Not charging\nPOWER_SUPPLY_CAPACITY=255\n");
        assert_eq!(plugged.percent, None);
        assert!(plugged.status == ChargeStatus::NotCharging);
        let missing = Battery::parse("POWER_SUPPLY_PRESENT=0\nPOWER_SUPPLY_CAPACITY=0\n");
        assert_eq!(missing.percent, None);
        assert!(missing.status == ChargeStatus::Unknown);
    }
}
