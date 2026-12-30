//! Effects as pure functions of time: settings and seconds in, colors out.

use std::f64::consts::TAU;

use crate::config::{Config, Mode, Rgb};

pub const LED_COUNT: usize = 20;
/// LEDs per row, estimated from watching test patterns on the microphone.
const LED_COLUMNS: usize = 4;
pub type Frame = [Rgb; LED_COUNT];

/// How many random targets the flicker effect visits per period.
const FLICKER_STEPS: f64 = 10.0;

/// Share of the rainbow visible at once in the wave modes.
const WAVE_SPAN: f64 = 0.6;
const GREEN_HUE: f64 = 1.0 / 3.0;

/// Computes the colors `t` seconds into the animation. `level` is the microphone
/// level from 0.0 to 1.0, used by the VU meter.
pub fn frame_at(config: &Config, t: f64, level: f64) -> Frame {
    let high = f64::from(config.brightness) / 100.0;
    let low = (f64::from(config.min) / 100.0).min(high);
    let phase = (t / config.period).fract();
    let swell = (1.0 - (phase * TAU).cos()) / 2.0;

    // Position of each zone between `low` (0.0) and `high` (1.0).
    let (top, bottom) = match config.mode {
        Mode::Default | Mode::Off => return [Rgb::default(); LED_COUNT],
        Mode::Cycle => return [Rgb::from_hue(phase).scaled(high); LED_COUNT],
        Mode::SurgingWaves => {
            return by_row(|height| {
                let distance = if config.reverse { 1.0 - height } else { height };
                Rgb::from_hue(distance * WAVE_SPAN - phase).scaled(high)
            });
        }
        Mode::MirrorWave => {
            return by_row(|height| {
                let from_center = (2.0 * height - 1.0).abs();
                let distance = if config.reverse {
                    1.0 - from_center
                } else {
                    from_center
                };
                Rgb::from_hue(distance * WAVE_SPAN - phase).scaled(high)
            });
        }
        Mode::VuMeter => {
            let rows = LED_COUNT.div_ceil(LED_COLUMNS) as f64;
            return by_row(|height| {
                // Rows light up one after another; the topmost lit one is dimmed.
                let lit = level * rows - height * (rows - 1.0);
                Rgb::from_hue(GREEN_HUE * (1.0 - height)).scaled(high * lit.clamp(0.0, 1.0))
            });
        }
        Mode::Static => (1.0, 1.0),
        Mode::Blinking if phase < 0.5 => (1.0, 1.0),
        Mode::Blinking => (0.0, 0.0),
        Mode::Gradual => (swell, swell),
        Mode::Wave => (swell, 1.0 - swell),
        Mode::Scanner => (swell.powi(3), (1.0 - swell).powi(3)),
        Mode::Flicker => {
            let x = t / config.period * FLICKER_STEPS;
            (noise(x, 0), noise(x, 1))
        }
    };

    let color = |x: f64| config.color.scaled(low + (high - low) * x);
    // LEDs are numbered from the bottom left, row by row.
    let mut frame = [color(bottom); LED_COUNT];
    frame[LED_COUNT / 2..].fill(color(top));
    frame
}

/// Colors each row by its height, from 0.0 (bottom) to 1.0 (top).
fn by_row(color: impl Fn(f64) -> Rgb) -> Frame {
    let last_row = (LED_COUNT - 1) / LED_COLUMNS;
    std::array::from_fn(|led| color((led / LED_COLUMNS) as f64 / last_row as f64))
}

/// Smooth pseudo-random value in 0.0..=1.0.
fn noise(x: f64, channel: u64) -> f64 {
    let step = x.floor();
    let mix = x - step;
    let at = |i: u64| (hash(i.wrapping_mul(2) + channel) >> 11) as f64 / (1u64 << 53) as f64;
    at(step as u64) * (1.0 - mix) + at(step as u64 + 1) * mix
}

/// SplitMix64 finalizer.
fn hash(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(mode: Mode, min: u8, t: f64) -> (u8, u8) {
        let config = Config {
            mode,
            min,
            period: 2.0,
            ..Config::default()
        };
        let frame = frame_at(&config, t, 0.0);
        assert!(frame[..10].iter().all(|c| *c == frame[0]));
        assert!(frame[10..].iter().all(|c| *c == frame[19]));
        (frame[19].r, frame[0].r)
    }

    #[test]
    fn off_and_static() {
        assert_eq!(levels(Mode::Off, 50, 0.3), (0, 0));
        assert_eq!(levels(Mode::Static, 0, 0.3), (255, 255));
    }

    #[test]
    fn blinking_alternates_each_half_period() {
        assert_eq!(levels(Mode::Blinking, 0, 0.1), (255, 255));
        assert_eq!(levels(Mode::Blinking, 0, 1.1), (0, 0));
        assert_eq!(levels(Mode::Blinking, 0, 2.1), (255, 255));
    }

    #[test]
    fn gradual_swells_from_min_to_max() {
        assert_eq!(levels(Mode::Gradual, 20, 0.0), (51, 51));
        assert_eq!(levels(Mode::Gradual, 20, 1.0), (255, 255));
    }

    #[test]
    fn wave_and_scanner_move_between_zones() {
        for mode in [Mode::Wave, Mode::Scanner] {
            assert_eq!(levels(mode, 0, 0.0), (0, 255));
            assert_eq!(levels(mode, 0, 1.0), (255, 0));
        }
        // Halfway is 127.5, which may round either way.
        let (top, bottom) = levels(Mode::Wave, 0, 0.5);
        assert!((127..=128).contains(&top) && (127..=128).contains(&bottom));
        assert_eq!(levels(Mode::Scanner, 0, 0.5), (32, 32));
    }

    #[test]
    fn flicker_varies_within_range() {
        let seen: std::collections::BTreeSet<_> = (0..400)
            .map(|i| levels(Mode::Flicker, 40, f64::from(i) * 0.05))
            .collect();
        assert!(seen.len() > 50);
        assert!(
            seen.iter()
                .all(|(top, bottom)| *top >= 102 && *bottom >= 102)
        );
        assert!(seen.iter().any(|(top, bottom)| top != bottom));
    }

    #[test]
    fn min_never_exceeds_brightness() {
        let config = Config {
            mode: Mode::Gradual,
            brightness: 20,
            min: 90,
            ..Config::default()
        };
        assert_eq!(frame_at(&config, 0.0, 0.0)[0].r, 51);
    }

    fn rows(mode: Mode, reverse: bool, t: f64, level: f64) -> Vec<Rgb> {
        let config = Config {
            mode,
            reverse,
            period: 10.0,
            ..Config::default()
        };
        let frame = frame_at(&config, t, level);
        let rows = frame.chunks(LED_COLUMNS);
        rows.map(|row| {
            assert!(row.iter().all(|c| *c == row[0]));
            row[0]
        })
        .collect()
    }

    #[test]
    fn cycle_colors_everything_alike() {
        assert_eq!(rows(Mode::Cycle, false, 0.0, 0.0), [Rgb::new(255, 0, 0); 5]);
        assert_ne!(rows(Mode::Cycle, false, 3.0, 0.0)[0], Rgb::new(255, 0, 0));
    }

    #[test]
    fn waves_travel_in_the_chosen_direction() {
        // One row is 0.15 of the rainbow, which takes 1.5 s of a 10 s cycle.
        let (before, after) = (
            rows(Mode::SurgingWaves, false, 1.0, 0.0),
            rows(Mode::SurgingWaves, false, 2.5, 0.0),
        );
        assert_eq!(before[..4], after[1..]);
        let mut down = rows(Mode::SurgingWaves, true, 1.0, 0.0);
        down.reverse();
        assert_eq!(down, before);
    }

    #[test]
    fn mirror_wave_is_symmetric_and_starts_at_the_center() {
        let out = rows(Mode::MirrorWave, false, 0.0, 0.0);
        assert_eq!((out[0], out[1]), (out[4], out[3]));
        assert_eq!(out[2], Rgb::new(255, 0, 0));
        assert_eq!(rows(Mode::MirrorWave, false, 6.0, 0.0)[0], out[2]);
        assert_eq!(rows(Mode::MirrorWave, true, 0.0, 0.0)[0], out[2]);
    }

    #[test]
    fn vu_meter_fills_from_the_bottom() {
        let dark = Rgb::default();
        assert_eq!(rows(Mode::VuMeter, false, 0.0, 0.0), [dark; 5]);
        let half = rows(Mode::VuMeter, false, 0.0, 0.4);
        assert_eq!(half[0], Rgb::new(0, 255, 0));
        assert_ne!(half[1], dark);
        assert_eq!(half[3..], [dark; 2]);
        assert_eq!(rows(Mode::VuMeter, false, 0.0, 1.0)[4], Rgb::new(255, 0, 0));
    }
}
