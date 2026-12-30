//! Volume controls and level of the microphone's sound card.
//!
//! Volumes are the microphone's own hardware controls, set through `amixer`.
//! The level is measured from a PipeWire stream; audio is never stored.

use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use std::{fs, thread};

const AUDIO_USB_ID: &str = "03f0:02c8";

/// Hardware volumes in percent. `None` means the control is missing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mixer {
    pub mic_gain: Option<u8>,
    pub mic_on: Option<bool>,
    pub headphone_volume: Option<u8>,
    pub headphones_on: Option<bool>,
    pub headphones_plugged: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    MicGain(u8),
    MicOn(bool),
    HeadphoneVolume(u8),
    HeadphonesOn(bool),
}

impl Mixer {
    pub fn read() -> io::Result<Self> {
        amixer(&["contents"]).map(|text| Self::parse(&text))
    }

    fn parse(text: &str) -> Self {
        let mut mixer = Self::default();
        let (mut name, mut max) = ("", 0);
        for line in text.lines() {
            if line.starts_with("numid=") {
                name = line.split('\'').nth(1).unwrap_or("");
                max = 0;
            } else if let Some(values) = line.trim().strip_prefix(": values=") {
                let value = values.split(',').next().unwrap_or("");
                let switch = Some(value == "on");
                let percent = || match value.parse::<u32>() {
                    Ok(value) if max > 0 => Some(((value.min(max) * 100 + max / 2) / max) as u8),
                    _ => None,
                };
                match name {
                    "Mic Capture Volume" => mixer.mic_gain = percent(),
                    "Mic Capture Switch" => mixer.mic_on = switch,
                    "PCM Playback Volume" => mixer.headphone_volume = percent(),
                    "PCM Playback Switch" => mixer.headphones_on = switch,
                    "Speaker - Output Jack" => mixer.headphones_plugged = switch,
                    _ => {}
                }
            } else if let Some(limit) = line.split(',').find_map(|part| part.strip_prefix("max=")) {
                max = limit.parse().unwrap_or(0);
            }
        }
        mixer
    }
}

pub fn apply(change: Change) -> io::Result<()> {
    let (control, value) = match change {
        Change::MicGain(percent) => ("Mic", format!("{percent}%")),
        Change::MicOn(on) => ("Mic", if on { "cap" } else { "nocap" }.into()),
        Change::HeadphoneVolume(percent) => ("PCM", format!("{percent}%")),
        Change::HeadphonesOn(on) => ("PCM", if on { "unmute" } else { "mute" }.into()),
    };
    amixer(&["sset", control, &value]).map(drop)
}

fn amixer(args: &[&str]) -> io::Result<String> {
    let card = find_card(Path::new("/proc/asound")).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "the microphone's sound card is missing",
        )
    })?;
    output(Command::new("amixer").args(["-c", &card]).args(args))
}

/// Runs a command and returns what it printed.
fn output(command: &mut Command) -> io::Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| io::Error::new(e.kind(), format!("cannot run {program}: {e}")))?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(io::Error::other(format!("{program}: {}", message.trim())));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn find_card(proc_dir: &Path) -> Option<String> {
    fs::read_dir(proc_dir).ok()?.flatten().find_map(|entry| {
        let number = entry.file_name().to_str()?.strip_prefix("card")?.to_owned();
        let id = fs::read_to_string(entry.path().join("usbid")).ok()?;
        (id.trim() == AUDIO_USB_ID).then_some(number)
    })
}

const SAMPLE_RATE: usize = 8000;
/// 20 ms of 16-bit mono.
const CHUNK: usize = SAMPLE_RATE / 50 * 2;
const QUIET_DB: f32 = -50.0;
const LOUD_DB: f32 = -6.0;
/// How far the level may drop per chunk, so peaks stay visible.
const FALL: f32 = 0.03;
const RETRY: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Shared {
    /// Bits of an `f32`.
    level: AtomicU32,
    stop: AtomicBool,
    recorder: Mutex<Option<Child>>,
}

/// Follows the microphone level in the background until dropped.
pub struct LevelMeter(Arc<Shared>);

impl LevelMeter {
    pub fn start() -> Self {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        thread::spawn(move || worker.run());
        Self(shared)
    }

    /// From 0.0 (quiet) to 1.0 (loud).
    pub fn level(&self) -> f32 {
        f32::from_bits(self.0.level.load(Ordering::Relaxed))
    }
}

impl Drop for LevelMeter {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::SeqCst);
        self.0.kill_recorder();
    }
}

impl Shared {
    fn run(&self) {
        let mut reported = false;
        while !self.stop.load(Ordering::SeqCst) {
            if let Err(e) = self.record()
                && !reported
            {
                eprintln!("cannot measure the microphone level: {e}; retrying");
                reported = true;
            }
            self.level.store(0, Ordering::Relaxed);
            thread::sleep(RETRY);
        }
    }

    fn record(&self) -> io::Result<()> {
        let dump = output(&mut Command::new("pw-dump"))?;
        let source = find_source(&dump).ok_or_else(|| io::Error::other("not in PipeWire"))?;
        let mut stdout = {
            let mut recorder = self.recorder.lock().unwrap_or_else(PoisonError::into_inner);
            // Checked under the lock, so `drop` cannot miss a new recorder.
            if self.stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            let mut child = Command::new("pw-record")
                .args(["--raw", "--format", "s16", "--channels", "1"])
                .args(["--rate", &SAMPLE_RATE.to_string(), "--latency", "20ms"])
                // Never measure some other microphone instead.
                .args(["-P", "{ node.dont-fallback=true node.dont-reconnect=true }"])
                .args(["--target", &source, "-"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            let stdout = child.stdout.take();
            *recorder = Some(child);
            stdout.ok_or_else(|| io::Error::other("no output from pw-record"))?
        };
        let mut chunk = [0; CHUNK];
        let mut level = 0.0_f32;
        while stdout.read_exact(&mut chunk).is_ok() {
            level = peak_level(&chunk).max(level - FALL);
            self.level.store(level.to_bits(), Ordering::Relaxed);
        }
        self.kill_recorder();
        Ok(())
    }

    fn kill_recorder(&self) {
        let mut recorder = self.recorder.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(mut child) = recorder.take() {
            // Fails only if it already ended.
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Finds the PipeWire node name of the microphone in `pw-dump` output.
fn find_source(dump: &str) -> Option<String> {
    let objects: serde_json::Value = serde_json::from_str(dump).ok()?;
    objects.as_array()?.iter().find_map(|object| {
        let props = &object["info"]["props"];
        let id = props["alsa.components"].as_str()?.strip_prefix("USB")?;
        (props["media.class"] == "Audio/Source" && id == AUDIO_USB_ID)
            .then(|| props["node.name"].as_str().map(str::to_owned))?
    })
}

/// Maps the loudest sample to 0.0 (quiet) - 1.0 (loud).
fn peak_level(chunk: &[u8]) -> f32 {
    let samples = chunk.as_chunks::<2>().0.iter();
    let peak = samples
        .map(|bytes| i16::from_le_bytes(*bytes).unsigned_abs())
        .max()
        .unwrap_or(0);
    let decibels = 20.0 * (f32::from(peak) / 32768.0).log10();
    ((decibels - QUIET_DB) / (LOUD_DB - QUIET_DB)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_mixer() {
        let text = "\
numid=10,iface=CARD,name='Speaker - Output Jack'
  ; type=BOOLEAN,access=r-------,values=1
  : values=off
numid=8,iface=MIXER,name='PCM Playback Volume'
  ; type=INTEGER,access=rw---R--,values=2,min=0,max=1128,step=0
  : values=808,808
  | dBminmax-min=-70.50dB,max=0.00dB
numid=4,iface=MIXER,name='Mic Capture Switch'
  ; type=BOOLEAN,access=rw------,values=1
  : values=on
numid=5,iface=MIXER,name='Mic Capture Volume'
  ; type=INTEGER,access=rw---R--,values=2,min=0,max=552,step=0
  : values=552,552
";
        let expected = Mixer {
            mic_gain: Some(100),
            mic_on: Some(true),
            headphone_volume: Some(72),
            headphones_on: None,
            headphones_plugged: Some(false),
        };
        assert_eq!(Mixer::parse(text), expected);
        assert_eq!(Mixer::parse("garbage"), Mixer::default());
    }

    #[test]
    fn finds_only_the_microphone_source() {
        let node = |class: &str, id: &str, name: &str| {
            format!(
                r#"{{"info":{{"props":{{"media.class":"{class}","alsa.components":"USB{id}","node.name":"{name}"}}}}}}"#
            )
        };
        let sink = node("Audio/Sink", AUDIO_USB_ID, "sink");
        let other = node("Audio/Source", "03f0:02cc", "headset");
        let mic = node("Audio/Source", AUDIO_USB_ID, "mic");
        let list = |nodes: &[&str]| format!(r#"[{{"id":0}},{}]"#, nodes.join(","));
        assert_eq!(find_source(&list(&[&sink, &other])), None);
        assert_eq!(
            find_source(&list(&[&sink, &other, &mic])),
            Some("mic".into())
        );
        assert_eq!(find_source("not json"), None);
    }

    #[test]
    fn level_follows_the_peak() {
        let chunk = |sample: i16| [[0, 0], sample.to_le_bytes()].concat();
        assert_eq!(peak_level(&chunk(0)), 0.0);
        assert_eq!(peak_level(&chunk(i16::MIN)), 1.0);
        let middle = peak_level(&chunk(-1000));
        assert!(middle > 0.4 && middle < 0.5, "{middle}");
    }
}
