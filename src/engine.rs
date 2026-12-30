//! The loop that keeps the microphone showing the configured effect.
//!
//! Both the service and the GUI run it. A lock file makes sure only one of them
//! talks to the microphone; the other waits and takes over when it is released.

use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};
use std::{env, io};

use crate::audio::LevelMeter;
use crate::config::{Config, Mode};
use crate::device::Mic;
use crate::effects::frame_at;

const FRAME_TIME: Duration = Duration::from_millis(33);
const CONFIG_CHECK: Duration = Duration::from_millis(200);
const RETRY: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Starting,
    /// Another process (service or GUI) is controlling the microphone.
    Standby,
    /// The microphone runs its own lighting.
    Released,
    Running,
    Problem(String),
}

#[derive(Clone, Default)]
pub struct SharedState(Arc<Mutex<State>>);

impl SharedState {
    pub fn get(&self) -> State {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, state: State) {
        let mut current = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if *current != state {
            match &state {
                State::Starting => {}
                State::Standby => eprintln!("another solocast-led is in control; waiting"),
                State::Released => eprintln!("microphone lighting released"),
                State::Running => eprintln!("controlling the microphone"),
                State::Problem(message) => eprintln!("{message}; retrying"),
            }
            *current = state;
        }
    }
}

fn lock_path() -> PathBuf {
    env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|dir| dir.join("solocast-led.lock"))
        .unwrap_or_else(|| Config::path().with_file_name("lock"))
}

/// Takes the control lock, or returns `None` if another process holds it.
fn try_lock(path: &Path) -> io::Result<Option<File>> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Whether a service or GUI is currently in control.
pub fn is_active() -> bool {
    matches!(try_lock(&lock_path()), Ok(None))
}

/// Runs forever. When the process ends, the microphone resumes its own lighting.
pub fn run(config_path: &Path, state: &SharedState) -> ! {
    let _lock = loop {
        match try_lock(&lock_path()) {
            Ok(Some(lock)) => break lock,
            Ok(None) => state.set(State::Standby),
            Err(e) => state.set(State::Problem(format!("cannot create lock file: {e}"))),
        }
        sleep(RETRY);
    };

    let started = Instant::now();
    let mut config = Config::default();
    let mut config_error = None;
    let mut next_check = started;
    let mut mic: Option<Mic> = None;
    let mut meter: Option<LevelMeter> = None;

    loop {
        let now = Instant::now();
        if now >= next_check {
            next_check = now + CONFIG_CHECK;
            // On a broken file keep the last good settings, and report it once.
            match Config::load(config_path) {
                Ok(new) => (config, config_error) = (new, None),
                Err(e) => {
                    let message = e.to_string();
                    if config_error.as_ref() != Some(&message) {
                        eprintln!("keeping the previous settings: {message}");
                        config_error = Some(message);
                    }
                }
            }
        }

        // Listen to the microphone only while the meter needs it.
        if config.mode != Mode::VuMeter {
            meter = None;
        } else if meter.is_none() {
            meter = Some(LevelMeter::start());
        }
        let level = meter.as_ref().map_or(0.0, LevelMeter::level);

        if config.mode == Mode::Default {
            mic = None;
            state.set(State::Released);
            sleep(CONFIG_CHECK);
            continue;
        }

        let result = match &mut mic {
            Some(mic) => mic.show(&frame_at(
                &config,
                started.elapsed().as_secs_f64(),
                level.into(),
            )),
            None => Mic::open().and_then(|mut opened| {
                opened.undim()?;
                mic = Some(opened);
                Ok(())
            }),
        };
        match result {
            Ok(()) if mic.is_some() => {
                state.set(State::Running);
                sleep(FRAME_TIME.saturating_sub(now.elapsed()));
            }
            Ok(()) => {}
            Err(e) => {
                mic = None;
                state.set(State::Problem(e.to_string()));
                sleep(RETRY);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_is_exclusive_and_released_on_drop() {
        let path = env::temp_dir().join(format!("solocast-lock-{}", std::process::id()));
        let first = try_lock(&path).unwrap();
        assert!(first.is_some());
        assert!(try_lock(&path).unwrap().is_none());
        drop(first);
        assert!(try_lock(&path).unwrap().is_some());
        fs::remove_file(path).unwrap();
    }
}
