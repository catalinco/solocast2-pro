# solocast-led

Lighting and volume control for the **HyperX SoloCast 2 Pro** microphone on Linux:
a small GTK4 window, a command line, and an optional background service.

Unofficial; not affiliated with or endorsed by HyperX or HP. Only the
SoloCast 2 Pro (`03f0:01c8`) is supported.

## Install

Needs Rust 1.89+, GTK 4.10+ and libadwaita 1.4+. The Audio tab and the VU meter
also use `amixer` (alsa-utils) and PipeWire's `pw-dump` and `pw-record`.

```bash
# Arch:           sudo pacman -S --needed rust gtk4 libadwaita alsa-utils pipewire
# Debian/Ubuntu:  sudo apt install libadwaita-1-dev alsa-utils pipewire-bin, plus Rust from rustup.rs
./install.sh
```

Everything goes into your home folder except one udev rule, which lets the
logged-in user control the light without root. `./install.sh --uninstall`
removes it all again.

To run from the source folder instead, install only the rule:

```bash
sudo install -Dm644 packaging/70-solocast-led.rules -t /etc/udev/rules.d/
sudo udevadm control --reload
sudo udevadm trigger --action=change --subsystem-match=hidraw
cargo run --release -- gui
```

## Use

Open **SoloCast LED** from the app menu, or run `solocast-led gui`:

- **Audio:** microphone gain, mute and live level; headphone volume and mute.
- **Lights:** effect, color, brightness, speed and direction.
  **Save to microphone** stores Off, Solid, Cycle, Surging Waves (up), Mirror Wave or VU
  Meter in the microphone, which then plays it without this app, on any computer.
  All but Off and Solid are stored at full brightness.
- **Settings:** software or hardware control, background service, firmware version.

The monitoring mix, equalizer and voice effects of NGENUITY are not supported.

Changes apply immediately. The microphone returns to its own lighting when nothing controls it,
so the effect lasts while the window is open, or permanently with the service:

```bash
systemctl --user enable --now solocast-led.service
```

The window has a switch for the same thing.

From the command line:

```bash
solocast-led set static --color ff8000 --brightness 60
solocast-led set wave --color 00ff80 --period 1.5
solocast-led set mirror-wave --period 3 --reverse   # center in
solocast-led save            # store the current effect in the microphone
solocast-led set default     # the microphone's own lighting
solocast-led status
solocast-led run             # control the light until Ctrl+C, no service needed
```

Modes: `default`, `off`, `static`, `blinking`, `gradual`, `wave`, `flicker`,
`scanner`, `cycle`, `surging-waves`, `mirror-wave`, `vu-meter`. The VU meter listens to
the microphone while it is active; audio is only measured, never stored. Settings live in `~/.config/solocast-led/config.toml`.

For a build without the window or GTK: `cargo build --release --no-default-features`.

## Troubleshooting

**The app says it controls the microphone, but the light stays dark.** NGENUITY can
leave the brightness at zero. This app resets it when it takes control; if the light
is still dark, unplug the microphone for a few seconds. A virtual machine that is using the microphone also
blocks this app until it releases it.

## Protocol

Documented at the top of [`src/device.rs`](src/device.rs). Effects use
live-picture commands only; the microphone's memory is written only when you save.

## Credits

Modes and effects are based on [Linuity](https://github.com/gabrielvictorweb/Linuity)
by Gabriel Victor (MIT). The protocol was worked out with the help of the
QuadCast 2 S support in [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB) and
[QuadcastRGB](https://github.com/Ors1mer/QuadcastRGB).

## License

[MIT](LICENSE)
