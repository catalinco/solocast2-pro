//! User settings, stored as TOML and shared by the CLI, GUI and service.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::{env, fs, io};

use serde::{Deserialize, Serialize};

pub const PERIOD_MIN: f64 = 0.2;
pub const PERIOD_MAX: f64 = 60.0;

/// Seconds per cycle at both ends of the speed scale.
const SLOWEST: f64 = 30.0;
const FASTEST: f64 = 0.5;

/// Speed for a cycle length: 0 is the slowest, 100 the fastest.
pub fn speed_of(period: f64) -> f64 {
    let speed = (SLOWEST / period).ln() / (SLOWEST / FASTEST).ln() * 100.0;
    speed.round().clamp(0.0, 100.0)
}

pub fn period_of(speed: f64) -> f64 {
    let period = SLOWEST * (FASTEST / SLOWEST).powf(speed / 100.0);
    (period * 100.0).round() / 100.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Let the microphone run its own built-in lighting
    Default,
    /// Turn the light off
    Off,
    /// Steady color
    Static,
    /// Hard on/off blinking
    Blinking,
    /// Smooth fade in and out
    Gradual,
    /// Light swaps smoothly between top and bottom
    Wave,
    /// Random candle-like flicker
    Flicker,
    /// Like wave, but with a sharper moving spot
    Scanner,
    /// The whole light moves through the rainbow
    Cycle,
    /// A rainbow travels along the light
    SurgingWaves,
    /// A rainbow travels between the center and both ends
    MirrorWave,
    /// A bar that follows the microphone level
    VuMeter,
}

impl Mode {
    pub const ALL: [Mode; 12] = [
        Mode::Default,
        Mode::Off,
        Mode::Static,
        Mode::Blinking,
        Mode::Gradual,
        Mode::Wave,
        Mode::Flicker,
        Mode::Scanner,
        Mode::Cycle,
        Mode::SurgingWaves,
        Mode::MirrorWave,
        Mode::VuMeter,
    ];

    pub fn is_lit(self) -> bool {
        !matches!(self, Mode::Default | Mode::Off)
    }

    pub fn is_animated(self) -> bool {
        self.is_lit() && !matches!(self, Mode::Static | Mode::VuMeter)
    }

    /// Whether the mode shows the chosen color, rather than its own colors.
    pub fn uses_color(self) -> bool {
        self.is_lit() && !self.is_rainbow() && self != Mode::VuMeter
    }

    pub fn is_rainbow(self) -> bool {
        matches!(self, Mode::Cycle | Mode::SurgingWaves | Mode::MirrorWave)
    }

    /// Names of the normal and the reversed direction, if the mode has one.
    pub fn directions(self) -> Option<[&'static str; 2]> {
        match self {
            Mode::SurgingWaves => Some(["Up", "Down"]),
            Mode::MirrorWave => Some(["Center out", "Center in"]),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Fully saturated color; `hue` wraps around at 1.0.
    pub fn from_hue(hue: f64) -> Self {
        let channel = |offset: f64| {
            let distance = ((hue + offset).rem_euclid(1.0) * 6.0 - 3.0).abs();
            ((distance - 1.0).clamp(0.0, 1.0) * 255.0).round() as u8
        };
        Self::new(channel(0.0), channel(2.0 / 3.0), channel(1.0 / 3.0))
    }

    /// Scales the color by `level`, from 0.0 (black) to 1.0 (unchanged).
    pub fn scaled(self, level: f64) -> Self {
        let scale = |v: u8| (f64::from(v) * level.clamp(0.0, 1.0)).round() as u8;
        Self::new(scale(self.r), scale(self.g), scale(self.b))
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

impl FromStr for Rgb {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let hex = text.strip_prefix('#').unwrap_or(text);
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("'{text}' is not a color like ff0000"));
        }
        let value = u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
        let [_, r, g, b] = value.to_be_bytes();
        Ok(Self::new(r, g, b))
    }
}

impl TryFrom<String> for Rgb {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<Rgb> for String {
    fn from(color: Rgb) -> Self {
        color.to_string()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub mode: Mode,
    /// The last mode other than `default`, to return to from it.
    pub effect: Mode,
    pub color: Rgb,
    /// Peak brightness, 0-100.
    pub brightness: u8,
    /// Lowest brightness of animated modes, 0-100.
    pub min: u8,
    /// Seconds per animation cycle.
    pub period: f64,
    /// Run directional modes the other way.
    pub reverse: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::Static,
            effect: Mode::Static,
            color: Rgb::new(255, 0, 0),
            brightness: 100,
            min: 0,
            period: 2.0,
            reverse: false,
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        let base = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("solocast-led/config.toml")
    }

    /// Switches the mode, remembering the effect to come back to.
    pub fn with_mode(self, mode: Mode) -> Self {
        let effect = if mode == Mode::Default {
            self.effect
        } else {
            mode
        };
        Self {
            mode,
            effect,
            ..self
        }
    }

    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        let mut config: Self = toml::from_str(text)?;
        config.brightness = config.brightness.min(100);
        config.min = config.min.min(100);
        config.period = if config.period.is_finite() {
            config.period.clamp(PERIOD_MIN, PERIOD_MAX)
        } else {
            Self::default().period
        };
        // Also covers files from before `effect` existed.
        if config.mode != Mode::Default {
            config.effect = config.mode;
        }
        Ok(config)
    }

    /// Loads the settings; a missing file yields the defaults.
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text)
                .map_err(|e| io::Error::other(format!("cannot read {}: {e}", path.display()))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Replaces the file atomically, so readers never see a partial write.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        fs::write(&tmp, toml::to_string(self).map_err(io::Error::other)?)?;
        fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_round_trips_and_rejects_garbage() {
        let color: Rgb = "#FF8000".parse().unwrap();
        assert_eq!(color, Rgb::new(255, 128, 0));
        assert_eq!(color.to_string(), "#ff8000");
        for bad in ["", "red", "#12345", "+12345", "ééé"] {
            assert!(bad.parse::<Rgb>().is_err(), "{bad}");
        }
    }

    #[test]
    fn partial_file_uses_defaults_and_clamps() {
        let config = Config::parse("mode = \"wave\"\nbrightness = 200\nperiod = 0.0\n").unwrap();
        assert_eq!(config.mode, Mode::Wave);
        assert_eq!(config.brightness, 100);
        assert_eq!(config.period, PERIOD_MIN);
        assert_eq!(config.color, Config::default().color);
        assert_eq!(Config::parse("period = nan").unwrap().period, 2.0);
    }

    #[test]
    fn speed_and_period_round_trip() {
        assert_eq!((period_of(0.0), period_of(100.0)), (SLOWEST, FASTEST));
        assert_eq!((speed_of(60.0), speed_of(0.2)), (0.0, 100.0));
        for speed in 0..=100 {
            let speed = f64::from(speed);
            assert_eq!(speed_of(period_of(speed)), speed);
        }
    }

    #[test]
    fn hues_cover_the_rainbow() {
        assert_eq!(Rgb::from_hue(0.0), Rgb::new(255, 0, 0));
        assert_eq!(Rgb::from_hue(1.0 / 3.0), Rgb::new(0, 255, 0));
        assert_eq!(Rgb::from_hue(-1.0 / 3.0), Rgb::new(0, 0, 255));
        assert_eq!(Rgb::from_hue(1.0 / 6.0), Rgb::new(255, 255, 0));
    }

    #[test]
    fn default_mode_remembers_the_effect() {
        let config = Config::parse("mode = \"mirror-wave\"\n").unwrap();
        let config = config.with_mode(Mode::Default);
        assert_eq!(
            (config.mode, config.effect),
            (Mode::Default, Mode::MirrorWave)
        );
        let text = toml::to_string(&config).unwrap();
        assert_eq!(Config::parse(&text).unwrap(), config);
    }

    #[test]
    fn empty_file_is_the_default() {
        assert_eq!(Config::parse("").unwrap(), Config::default());
    }

    #[test]
    fn saves_and_loads() {
        let dir = env::temp_dir().join(format!("solocast-config-{}", std::process::id()));
        let path = dir.join("nested/config.toml");
        assert_eq!(Config::load(&path).unwrap(), Config::default());

        let config = Config {
            mode: Mode::Flicker,
            effect: Mode::Flicker,
            color: Rgb::new(1, 2, 3),
            ..Config::default()
        };
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), config);
        fs::remove_dir_all(dir).unwrap();
    }
}
