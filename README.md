# SoloCast LED

Control the lighting and volume of the **HyperX SoloCast 2 Pro** microphone on Linux.
Pick an effect, save it to the microphone, and it stays there after you close the app
or plug the microphone into another computer.

| Audio | Lights | Settings |
| --- | --- | --- |
| ![Audio tab](assets/screenshots/audio.png) | ![Lights tab](assets/screenshots/lights.png) | ![Settings tab](assets/screenshots/settings.png) |

Unofficial; not affiliated with or endorsed by HyperX or HP. Only the SoloCast 2 Pro
(USB ID `03f0:01c8`) is supported.

## Features

- **10 lighting effects**, plus off, with color, brightness, speed and direction where
  they apply
- **Save to microphone**, so the lighting stays without the app
- **VU meter** that lights up with your voice
- **Audio controls:** microphone gain, mute and live level; headphone volume and mute
- **Software or hardware control:** let the app drive the light, or let the microphone
  play its stored effect
- **Background service** that keeps any effect running after you close the window
- **Command line** for scripts and shortcuts

### Effects

| Effect | Command-line name | Can be saved to the microphone |
| --- | --- | --- |
| Off | `off` | Yes |
| Solid | `static` | Yes, with color and brightness |
| Cycle | `cycle` | Yes, with speed |
| Surging Waves | `surging-waves` | Yes, with speed; "Up" direction only |
| Mirror Wave | `mirror-wave` | Yes, with speed and direction |
| VU Meter | `vu-meter` | Yes |
| Blinking | `blinking` | No |
| Gradual | `gradual` | No |
| Wave | `wave` | No |
| Flicker | `flicker` | No |
| Scanner | `scanner` | No |

Apart from Off and Solid, effects are always saved at full brightness. Effects that
cannot be saved need the window or the background service.

NGENUITY's monitoring mix, equalizer, noise reduction, compressor and limiter are not
supported.

## Install

### 1. Install the requirements

Arch Linux and derivatives:

```bash
sudo pacman -S --needed git rust gtk4 libadwaita alsa-utils pipewire
```

Debian and Ubuntu, with Rust from [rustup.rs](https://rustup.rs):

```bash
sudo apt install git build-essential libadwaita-1-dev alsa-utils pipewire-bin
```

You need at least Rust 1.89, GTK 4.10 and libadwaita 1.4. The Audio tab and the VU meter
use `amixer` from alsa-utils, and `pw-dump` and `pw-record` from PipeWire.

### 2. Download and run the installer

Run it without `sudo`:

```bash
git clone https://github.com/catalinco/solocast2-pro.git
cd solocast2-pro
./install.sh
```

It builds the app and installs it into your home folder. It asks for your password once,
to add a udev rule that lets you control the light without root.

To update, run `git pull` and then `./install.sh` again. To remove everything except your settings:

```bash
./install.sh --uninstall
```

## Run

Open **SoloCast LED** from your app menu, or start it from a terminal:

```bash
solocast-led gui
```

If the command is not found, add `~/.local/bin` to your `PATH`.

### Keep your lighting after closing the app

There are two ways:

- **Save it to the microphone.** Choose an effect in **Lights** and click **Save**. This
  replaces the effect stored in the microphone. With the control mode set to **Hardware**
  in **Settings**, changes show up only after you save them.
- **Use the background service.** It works with every effect, but only on this computer.
  Turn on **Run in the background** in **Settings**, or run:

  ```bash
  systemctl --user enable --now solocast-led.service
  ```

### Command line

```bash
solocast-led set static --color ff8000 --brightness 60
solocast-led set wave --color 00ff80 --period 1.5     # seconds per cycle
solocast-led set mirror-wave --period 3 --reverse     # center in
solocast-led save          # store the current effect in the microphone
solocast-led set default   # hardware control: the microphone's stored effect
solocast-led status        # show the settings
solocast-led run           # control the light until Ctrl+C, without the service
```

`set` changes the light only while the window, the service or `solocast-led run` is
active. Run `solocast-led set --help` for all options. Settings are stored in
`~/.config/solocast-led/config.toml`.

### Run without installing

The udev rule is still needed once:

```bash
sudo install -Dm644 packaging/70-solocast-led.rules -t /etc/udev/rules.d/
sudo udevadm control --reload
sudo udevadm trigger --action=change --subsystem-match=hidraw
cargo run --release -- gui
```

For a command-line-only build without GTK, use
`cargo build --release --no-default-features`.

## Troubleshooting

- **The light stays dark.** Check that the effect is not Off. NGENUITY can also leave the
  brightness at zero; the app resets it when it takes control. If the light is still dark,
  unplug the microphone for a few seconds.
- **The microphone is not found.** A virtual machine that is using the microphone blocks
  the app. Shut it down or detach the microphone from it.
- **The Save button is grey.** The microphone cannot store that effect or direction; see
  the table above.

## Privacy

The Audio tab and the software VU meter listen to the microphone only while they are in
use. Audio is measured to get its level, and never stored or sent anywhere.

## How it works

The USB protocol is documented at the top of [`src/device.rs`](src/device.rs). Live
effects do not touch the microphone's memory; it is written only when you save.

## Credits

Several effects are based on [Linuity](https://github.com/gabrielvictorweb/Linuity) by
Gabriel Victor (MIT). The protocol was worked out from recordings of NGENUITY and with the
help of the QuadCast 2 S support in
[OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB) and
[QuadcastRGB](https://github.com/Ors1mer/QuadcastRGB).

## License

[MIT](LICENSE)
