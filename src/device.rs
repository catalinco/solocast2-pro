//! SoloCast 2 Pro lighting protocol over Linux hidraw.
//!
//! A picture is two 64-byte output reports: `44 01 <packet count>` followed by
//! `44 02 <packet index> 00` and 20 RGB triplets. The microphone answers each
//! with report `FF`, echoing the command in bytes 14-15 and a status in byte 16
//! (0 = accepted). It returns to its own lighting when pictures stop arriving.
//!
//! These commands only change the live picture; nothing is saved to the device.
//!
//! `42 02 01 00 <effect> <delay> 00 <direction> <color mode> <RGB...>` stores the
//! effect the microphone plays by itself, which survives unplugging. `42 03 01`
//! reads it back in report `43 03`. `40 01 00 00 <0-255>` dims all lighting until
//! the microphone is unplugged. These were recorded from NGENUITY.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::config::{Config, Mode, Rgb, speed_of};
use crate::effects::Frame;

const HID_ID: &str = "000003F0:000001C8";
const LIGHTING_INTERFACE: &str = "/input0";
const REPORT_SIZE: usize = 64;
const BEGIN: [u8; 2] = [0x44, 0x01];
const COLORS: [u8; 2] = [0x44, 0x02];
const BRIGHTNESS: [u8; 2] = [0x40, 0x01];
const STORE_EFFECT: [u8; 2] = [0x42, 0x02];
const READ_EFFECT: [u8; 2] = [0x42, 0x03];
const STORED_EFFECT: [u8; 2] = [0x43, 0x03];
/// Delay values NGENUITY sends for speeds 100 and 0.
const DELAY_FASTEST: u8 = 8;
const DELAY_SLOWEST: u8 = 108;
const ACK: u8 = 0xFF;
const ACK_TIMEOUT: Duration = Duration::from_secs(1);

type Report = [u8; REPORT_SIZE];

pub struct Mic {
    file: File,
}

impl Mic {
    pub fn open() -> io::Result<Self> {
        let path = find(Path::new("/sys/class/hidraw"))?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "SoloCast 2 Pro is not connected")
        })?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|e| {
                io::Error::new(e.kind(), format!("cannot open {}: {e}", path.display()))
            })?;
        Ok(Self { file })
    }

    pub fn show(&mut self, frame: &Frame) -> io::Result<()> {
        self.send(&begin_report())?;
        self.send(&color_report(frame))
    }

    /// Undoes dimming left behind by other software, which would hide every picture.
    pub fn undim(&mut self) -> io::Result<()> {
        self.send(&report(&[&BRIGHTNESS, &[0, 0, 255]]))
    }

    /// Stores the effect in the microphone's memory, replacing the previous one.
    pub fn store(&mut self, config: &Config) -> io::Result<()> {
        let command = store_report(config).map_err(io::Error::other)?;
        self.undim()?;
        self.send(&command)?;
        self.send(&report(&[&READ_EFFECT, &[1]]))?;
        let stored = self.wait_for(|reply| reply.starts_with(&STORED_EFFECT).then(|| reply[2]))?;
        if stored != command[4] {
            return Err(io::Error::other("the microphone did not keep the effect"));
        }
        Ok(())
    }

    fn send(&mut self, report: &Report) -> io::Result<()> {
        self.file.write_all(report)?;
        match self.wait_for(|reply| ack_status(reply, [report[0], report[1]]))? {
            0 => Ok(()),
            status => Err(io::Error::other(format!(
                "the microphone rejected a command (status {status})"
            ))),
        }
    }

    /// Reads reports until `pick` accepts one. The microphone also sends unrelated
    /// reports on its own; those are skipped.
    fn wait_for<T>(&mut self, pick: impl Fn(&[u8]) -> Option<T>) -> io::Result<T> {
        let deadline = Instant::now() + ACK_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || !self.wait_readable(left)? {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the microphone did not answer",
                ));
            }
            let mut reply = [0; REPORT_SIZE];
            let len = self.file.read(&mut reply)?;
            if let Some(value) = pick(&reply[..len]) {
                return Ok(value);
            }
        }
    }

    fn wait_readable(&self, timeout: Duration) -> io::Result<bool> {
        let timeout = Timespec::try_from(timeout).map_err(io::Error::other)?;
        let mut fds = [PollFd::new(&self.file, PollFlags::IN)];
        match poll(&mut fds, Some(&timeout)) {
            Ok(ready) => Ok(ready > 0),
            // Interrupted by a signal: let the caller re-check its deadline.
            Err(rustix::io::Errno::INTR) => Ok(true),
            Err(e) => Err(e.into()),
        }
    }
}

fn report(parts: &[&[u8]]) -> Report {
    let mut report = [0; REPORT_SIZE];
    let bytes = parts.iter().copied().flatten();
    for (slot, byte) in report.iter_mut().zip(bytes) {
        *slot = *byte;
    }
    report
}

/// Builds the command that stores the effect, or explains why it cannot be stored.
pub fn store_report(config: &Config) -> Result<Report, &'static str> {
    let high = f64::from(config.brightness) / 100.0;
    let rainbow = [[0, 0, 255], [0, 255, 0], [255, 0, 0]].map(|[r, g, b]| Rgb::new(r, g, b));
    // (effect, direction, color mode, colors). Brightness itself is not stored, so a
    // solid color is dimmed instead; the other effects ignore their colors.
    let (effect, direction, color_mode, colors) = match config.effect {
        // The microphone has no "off" effect; solid black looks the same.
        Mode::Off => (1, 0, 1, &[Rgb::default()][..]),
        Mode::Static => (1, 0, 1, &[config.color.scaled(high)][..]),
        Mode::SurgingWaves if config.reverse => {
            return Err("Only the \"Up\" direction can be saved");
        }
        Mode::SurgingWaves => (3, 2, 3, &rainbow[..]),
        Mode::Cycle => (4, 0, 2, &rainbow[..]),
        Mode::VuMeter => (7, 0, 0, &[][..]),
        Mode::MirrorWave => (8, if config.reverse { 6 } else { 5 }, 3, &[][..]),
        _ => return Err("The microphone cannot play this effect by itself"),
    };
    let delay = DELAY_SLOWEST - (speed_of(config.period) as u8).min(DELAY_SLOWEST - DELAY_FASTEST);
    let colors: Vec<u8> = colors
        .iter()
        .flat_map(|color| [color.r, color.g, color.b])
        .collect();
    let settings = [1, 0, effect, delay, 0, direction, color_mode];
    Ok(report(&[&STORE_EFFECT, &settings, &colors]))
}

fn begin_report() -> Report {
    let mut report = [0; REPORT_SIZE];
    report[..2].copy_from_slice(&BEGIN);
    report[2] = 1;
    report
}

fn color_report(frame: &Frame) -> Report {
    let mut report = [0; REPORT_SIZE];
    report[..2].copy_from_slice(&COLORS);
    for (bytes, color) in report[4..].as_chunks_mut::<3>().0.iter_mut().zip(frame) {
        *bytes = [color.r, color.g, color.b];
    }
    report
}

/// Returns the status if `reply` acknowledges `command`.
fn ack_status(reply: &[u8], command: [u8; 2]) -> Option<u8> {
    (reply.len() > 16 && reply[0] == ACK && reply[14..16] == command).then(|| reply[16])
}

/// Firmware versions of the lighting and audio parts, as "6.1.0.4/4.1.0.3".
pub fn firmware() -> Option<String> {
    firmware_in(Path::new("/sys/bus/usb/devices"))
}

fn firmware_in(devices: &Path) -> Option<String> {
    let version = |product: &str| {
        fs::read_dir(devices).ok()?.flatten().find_map(|entry| {
            let read = |name: &str| fs::read_to_string(entry.path().join(name)).ok();
            let is_match =
                read("idVendor")?.trim() == "03f0" && read("idProduct")?.trim() == product;
            // The USB release number holds one version part per digit.
            let digits: Vec<_> = read("bcdDevice")?
                .trim()
                .chars()
                .map(String::from)
                .collect();
            is_match.then(|| digits.join("."))
        })
    };
    Some(format!("{}/{}", version("01c8")?, version("02c8")?))
}

/// Finds the device node of the microphone's lighting interface.
fn find(class_dir: &Path) -> io::Result<Option<PathBuf>> {
    for entry in fs::read_dir(class_dir)? {
        let entry = entry?;
        // A device may vanish while listing; that is not an error.
        let Ok(uevent) = fs::read_to_string(entry.path().join("device/uevent")) else {
            continue;
        };
        let field = |name: &str| uevent.lines().find_map(|line| line.strip_prefix(name));
        if field("HID_ID=").is_some_and(|id| id.ends_with(HID_ID))
            && field("HID_PHYS=").is_some_and(|phys| phys.ends_with(LIGHTING_INTERFACE))
        {
            return Ok(Some(Path::new("/dev").join(entry.file_name())));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Rgb;
    use crate::effects::LED_COUNT;

    #[test]
    fn reports_match_the_protocol() {
        let begin = begin_report();
        assert_eq!(begin[..3], [0x44, 0x01, 0x01]);
        assert!(begin[3..].iter().all(|b| *b == 0));

        let mut frame = [Rgb::new(1, 2, 3); LED_COUNT];
        frame[19] = Rgb::new(7, 8, 9);
        let colors = color_report(&frame);
        assert_eq!(colors[..7], [0x44, 0x02, 0, 0, 1, 2, 3]);
        assert_eq!(colors[58..], [1, 2, 3, 7, 8, 9]);
    }

    #[test]
    fn stores_effects_like_ngenuity() {
        let bytes = |mode: Mode, speed: f64, reverse: bool, brightness: u8| {
            let config = Config {
                color: Rgb::new(0, 0x91, 255),
                brightness,
                period: crate::config::period_of(speed),
                reverse,
                ..Config::default()
            };
            store_report(&config.with_mode(mode)).map(|report| {
                assert!(report[18..].iter().all(|b| *b == 0));
                let hex: Vec<_> = report[..18].iter().map(|b| format!("{b:02x}")).collect();
                hex.join(" ")
            })
        };
        // Everything below except the dimmed color was recorded from NGENUITY.
        for (mode, speed, reverse, expected) in [
            (
                Mode::Static,
                50.0,
                false,
                "01 3a 00 00 01 00 91 ff 00 00 00 00 00 00",
            ),
            (
                Mode::SurgingWaves,
                50.0,
                false,
                "03 3a 00 02 03 00 00 ff 00 ff 00 ff 00 00",
            ),
            (
                Mode::Cycle,
                50.0,
                false,
                "04 3a 00 00 02 00 00 ff 00 ff 00 ff 00 00",
            ),
            (
                Mode::VuMeter,
                50.0,
                false,
                "07 3a 00 00 00 00 00 00 00 00 00 00 00 00",
            ),
            (
                Mode::MirrorWave,
                88.0,
                false,
                "08 14 00 05 03 00 00 00 00 00 00 00 00 00",
            ),
            (
                Mode::MirrorWave,
                0.0,
                true,
                "08 6c 00 06 03 00 00 00 00 00 00 00 00 00",
            ),
            (
                Mode::MirrorWave,
                100.0,
                true,
                "08 08 00 06 03 00 00 00 00 00 00 00 00 00",
            ),
        ] {
            let expected = format!("42 02 01 00 {expected}");
            assert_eq!(bytes(mode, speed, reverse, 100).as_ref(), Ok(&expected));
        }
        let dimmed = bytes(Mode::Static, 50.0, false, 20).unwrap();
        assert_eq!(dimmed[27..35], *"00 1d 33");
        assert!(bytes(Mode::SurgingWaves, 50.0, true, 100).is_err());
        assert!(bytes(Mode::Flicker, 50.0, false, 100).is_err());
        let off = bytes(Mode::Off, 50.0, false, 100).unwrap();
        assert_eq!(off, "42 02 01 00 01 3a 00 00 01 00 00 00 00 00 00 00 00 00");
    }

    #[test]
    fn recognizes_only_matching_acks() {
        let mut reply = [0; REPORT_SIZE];
        reply[0] = 0xFF;
        reply[14..17].copy_from_slice(&[0x44, 0x01, 0x01]);
        assert_eq!(ack_status(&reply, BEGIN), Some(1));
        assert_eq!(ack_status(&reply, COLORS), None);
        assert_eq!(ack_status(&reply[..16], BEGIN), None);
        reply[0] = 0x45;
        assert_eq!(ack_status(&reply, BEGIN), None);
    }

    #[test]
    fn reads_the_firmware_versions() {
        let dir = std::env::temp_dir().join(format!("solocast-usb-{}", std::process::id()));
        let add = |name: &str, product: &str, release: &str| {
            let device = dir.join(name);
            fs::create_dir_all(&device).unwrap();
            fs::write(device.join("idVendor"), "03f0\n").unwrap();
            fs::write(device.join("idProduct"), format!("{product}\n")).unwrap();
            fs::write(device.join("bcdDevice"), format!("{release}\n")).unwrap();
        };
        fs::create_dir_all(dir.join("3-1:1.0")).unwrap();
        add("3-1", "02c8", "4103");
        assert_eq!(firmware_in(&dir), None);
        add("3-2", "01c8", "6104");
        assert_eq!(firmware_in(&dir).as_deref(), Some("6.1.0.4/4.1.0.3"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn finds_the_lighting_interface() {
        let dir = std::env::temp_dir().join(format!("solocast-sysfs-{}", std::process::id()));
        let add = |name: &str, id: &str, phys: &str| {
            let device = dir.join(name).join("device");
            fs::create_dir_all(&device).unwrap();
            let text = format!("HID_ID=0003:{id}\nHID_NAME=x\nHID_PHYS=usb-1/{phys}\n");
            fs::write(device.join("uevent"), text).unwrap();
        };
        add("hidraw0", "000003F0:000002C8", "input0");
        add("hidraw1", HID_ID, "input1");
        assert_eq!(find(&dir).unwrap(), None);
        add("hidraw2", HID_ID, "input0");
        assert_eq!(find(&dir).unwrap(), Some(PathBuf::from("/dev/hidraw2")));
        fs::remove_dir_all(dir).unwrap();
    }
}
