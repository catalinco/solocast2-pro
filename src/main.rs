use std::error::Error;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use solocast_led::config::{Config, Mode, PERIOD_MAX, PERIOD_MIN, Rgb};
use solocast_led::device::Mic;
use solocast_led::engine::{self, SharedState};

/// Lighting control for the HyperX SoloCast 2 Pro microphone
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Change the lighting; options you leave out keep their saved value
    Set(SetArgs),
    /// Store the current effect in the microphone, which then plays it without this app
    Save,
    /// Show the saved settings
    Status,
    /// Control the microphone until stopped (used by the background service)
    Run,
    /// Open the window
    #[cfg(feature = "gui")]
    Gui,
}

#[derive(Args)]
struct SetArgs {
    mode: Mode,
    /// Color as hex, e.g. ff0000
    #[arg(short, long)]
    color: Option<Rgb>,
    /// Peak brightness, 0-100
    #[arg(short, long, value_parser = clap::value_parser!(u8).range(0..=100))]
    brightness: Option<u8>,
    /// Lowest brightness of animated modes, 0-100
    #[arg(short, long, value_parser = clap::value_parser!(u8).range(0..=100))]
    min: Option<u8>,
    /// Seconds per animation cycle, 0.2-60
    #[arg(short, long, value_parser = parse_period)]
    period: Option<f64>,
    /// Reverse the direction of surging-waves (down) and mirror-wave (center in)
    #[arg(short, long, num_args = 0..=1, default_missing_value = "true")]
    reverse: Option<bool>,
}

fn parse_period(text: &str) -> Result<f64, String> {
    match text.parse::<f64>() {
        Ok(value) if (PERIOD_MIN..=PERIOD_MAX).contains(&value) => Ok(value),
        _ => Err(format!("must be between {PERIOD_MIN} and {PERIOD_MAX}")),
    }
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<(), Box<dyn Error>> {
    let path = Config::path();
    match command {
        Command::Set(args) => {
            let old = Config::load(&path)?;
            Config {
                color: args.color.unwrap_or(old.color),
                brightness: args.brightness.unwrap_or(old.brightness),
                min: args.min.unwrap_or(old.min),
                period: args.period.unwrap_or(old.period),
                reverse: args.reverse.unwrap_or(old.reverse),
                ..old
            }
            .with_mode(args.mode)
            .save(&path)?;
            if !engine::is_active() {
                eprintln!(
                    "Saved, but nothing is controlling the microphone yet. \
                     Start the service, or use 'solocast-led run'."
                );
            }
        }
        Command::Save => {
            Mic::open()?.store(&Config::load(&path)?)?;
            println!("Saved. The microphone shows it whenever nothing controls the light.");
        }
        Command::Status => {
            print!("{}", toml::to_string(&Config::load(&path)?)?);
            let active = if engine::is_active() { "yes" } else { "no" };
            println!("# running: {active}");
        }
        Command::Run => engine::run(&path, &SharedState::default()),
        #[cfg(feature = "gui")]
        Command::Gui => {
            solocast_led::gui::run();
        }
    }
    Ok(())
}
