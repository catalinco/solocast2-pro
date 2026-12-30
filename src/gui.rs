//! GTK4/libadwaita window with Audio, Lights and Settings tabs.
//! Changes are saved, and therefore applied, instantly.

mod audio_page;

use std::cell::{Cell, RefCell};
use std::process::Command;
use std::rc::Rc;
use std::thread;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, glib};

use self::audio_page::AudioPage;
use crate::config::{Config, Mode, Rgb, period_of, speed_of};
use crate::device::{self, Mic};
use crate::engine::{self, SharedState, State};

pub const APP_ID: &str = "io.github.solocast_led";
const SERVICE: &str = "solocast-led.service";
const SAVE_DELAY: Duration = Duration::from_millis(100);
const STATE_REFRESH: Duration = Duration::from_millis(300);

pub fn run() -> glib::ExitCode {
    let state = SharedState::default();
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup({
        let state = state.clone();
        move |_| {
            let state = state.clone();
            thread::spawn(move || engine::run(&Config::path(), &state));
        }
    });
    app.connect_activate(move |app| match app.active_window() {
        Some(window) => window.present(),
        None => Window::open(app, state.clone()),
    });
    app.run_with_args::<&str>(&[])
}

struct Window {
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    lighting: adw::PreferencesGroup,
    store: gtk::Button,
    store_row: adw::ActionRow,
    hardware: adw::ComboRow,
    effect: adw::ComboRow,
    color: gtk::ColorDialogButton,
    color_row: adw::ActionRow,
    brightness: gtk::Scale,
    brightness_row: adw::ActionRow,
    min: gtk::Scale,
    min_row: adw::ActionRow,
    speed: gtk::Scale,
    speed_row: adw::ActionRow,
    direction: adw::ComboRow,
    config: RefCell<Config>,
    /// Set while widgets are updated from the file, to ignore their signals.
    loading: Cell<bool>,
    save_pending: Cell<bool>,
}

fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Default => "Microphone default",
        Mode::Off => "Off",
        Mode::Static => "Solid",
        Mode::Blinking => "Blinking",
        Mode::Gradual => "Gradual",
        Mode::Wave => "Wave",
        Mode::Flicker => "Flicker",
        Mode::Scanner => "Scanner",
        Mode::Cycle => "Cycle",
        Mode::SurgingWaves => "Surging Waves",
        Mode::MirrorWave => "Mirror Wave",
        Mode::VuMeter => "VU Meter",
    }
}

fn percent_row(title: &str) -> (adw::ActionRow, gtk::Scale) {
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
    scale.set_draw_value(true);
    scale.set_value_pos(gtk::PositionType::Left);
    scale.set_width_request(220);
    scale.set_valign(gtk::Align::Center);
    let row = adw::ActionRow::builder().title(title).build();
    row.add_suffix(&scale);
    (row, scale)
}

/// Effects offered in the Lights tab; `Default` is the hardware control mode.
fn effects() -> impl Iterator<Item = Mode> {
    Mode::ALL.into_iter().filter(|mode| *mode != Mode::Default)
}

impl Window {
    fn open(app: &adw::Application, state: SharedState) {
        let labels: Vec<_> = effects().map(mode_label).collect();
        let effect = adw::ComboRow::builder()
            .title("Effect")
            .model(&gtk::StringList::new(&labels))
            .build();

        let dialog = gtk::ColorDialog::builder().with_alpha(false).build();
        let color = gtk::ColorDialogButton::new(Some(dialog));
        color.set_valign(gtk::Align::Center);
        let color_row = adw::ActionRow::builder().title("Color").build();
        color_row.add_suffix(&color);

        let (brightness_row, brightness) = percent_row("Brightness");
        let (min_row, min) = percent_row("Minimum brightness");
        let (speed_row, speed) = percent_row("Speed");
        let direction = adw::ComboRow::builder().title("Direction").build();

        let lighting = adw::PreferencesGroup::new();
        lighting.add(&effect);
        lighting.add(&color_row);
        lighting.add(&brightness_row);
        lighting.add(&min_row);
        lighting.add(&direction);
        lighting.add(&speed_row);
        let lights_page = adw::PreferencesPage::new();
        lights_page.add(&lighting);

        let store = gtk::Button::builder()
            .label("Save")
            .valign(gtk::Align::Center)
            .css_classes(["suggested-action"])
            .build();
        let store_row = adw::ActionRow::builder()
            .title("Save to microphone")
            .build();
        store_row.add_suffix(&store);
        let store_group = adw::PreferencesGroup::new();
        store_group.add(&store_row);
        lights_page.add(&store_group);

        let hardware = adw::ComboRow::builder()
            .title("Control mode")
            .subtitle("Hardware uses the lighting stored in the microphone")
            .model(&gtk::StringList::new(&["Software", "Hardware"]))
            .build();
        let status = adw::ActionRow::builder().title("Status").build();
        let control = adw::PreferencesGroup::new();
        control.add(&hardware);
        control.add(&status);

        let firmware = adw::ActionRow::builder().title("Firmware version").build();
        let sound = adw::ActionRow::builder()
            .title("System sound settings")
            .activatable(true)
            .build();
        sound.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let device = adw::PreferencesGroup::builder()
            .title("SoloCast 2 Pro")
            .build();
        device.add(&firmware);
        device.add(&sound);
        let settings_page = adw::PreferencesPage::new();
        settings_page.add(&control);
        settings_page.add(&device);

        let toasts = adw::ToastOverlay::new();
        let audio = AudioPage::new({
            let toasts = toasts.downgrade();
            move |message| {
                if let Some(toasts) = toasts.upgrade() {
                    show_toast(&toasts, message);
                }
            }
        });

        let tabs = adw::ViewStack::new();
        tabs.add_titled_with_icon(
            &audio.page,
            Some("audio"),
            "Audio",
            "audio-input-microphone-symbolic",
        );
        tabs.add_titled_with_icon(
            &lights_page,
            Some("lights"),
            "Lights",
            "display-brightness-symbolic",
        );
        tabs.add_titled_with_icon(
            &settings_page,
            Some("settings"),
            "Settings",
            "emblem-system-symbolic",
        );
        tabs.set_visible_child_name("lights");
        let switcher = adw::ViewSwitcher::builder()
            .stack(&tabs)
            .policy(adw::ViewSwitcherPolicy::Wide)
            .build();
        let header = adw::HeaderBar::builder().title_widget(&switcher).build();

        toasts.set_child(Some(&tabs));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&toasts));

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("SoloCast LED")
            .icon_name(APP_ID)
            .default_width(480)
            .default_height(520)
            .content(&view)
            .build();

        let this = Rc::new(Self {
            window,
            toasts,
            lighting,
            store,
            store_row,
            hardware,
            effect,
            color,
            color_row,
            brightness,
            brightness_row,
            min,
            min_row,
            speed,
            speed_row,
            direction,
            config: RefCell::default(),
            loading: Cell::new(false),
            save_pending: Cell::new(false),
        });
        this.reload();
        this.connect_changes();
        this.add_service_switch(&control);

        let show_state = move || {
            status.set_subtitle(&describe(&state.get()));
            firmware.set_subtitle(device::firmware().as_deref().unwrap_or("Not connected"));
        };
        let weak = Rc::downgrade(&this);
        sound.connect_activated(move |_| {
            if let Some(this) = weak.upgrade()
                && !open_sound_settings()
            {
                this.toast("No sound settings app was found");
            }
        });
        show_state();
        let window = this.window.downgrade();
        glib::timeout_add_local(STATE_REFRESH, move || {
            if window.upgrade().is_none() {
                return glib::ControlFlow::Break;
            }
            show_state();
            glib::ControlFlow::Continue
        });
        this.window.present();
    }

    fn connect_changes(self: &Rc<Self>) {
        let changed = {
            let this = self.clone();
            move || this.on_change()
        };
        let on = changed.clone();
        self.hardware.connect_selected_notify(move |_| on());
        let on = changed.clone();
        self.effect.connect_selected_notify(move |_| on());
        let on = changed.clone();
        self.direction.connect_selected_notify(move |_| on());
        let on = changed.clone();
        self.color.connect_rgba_notify(move |_| on());
        let on = changed.clone();
        self.brightness.connect_value_changed(move |_| on());
        let on = changed.clone();
        self.min.connect_value_changed(move |_| on());
        self.speed.connect_value_changed(move |_| changed());

        let this = self.clone();
        self.store.connect_clicked(move |_| this.store_effect());

        // Pick up changes made with the command line in the meantime.
        let this = self.clone();
        self.window.connect_is_active_notify(move |window| {
            if window.is_active() && !this.save_pending.get() {
                this.reload();
            }
        });
        // Do not lose a change made right before closing.
        let this = self.clone();
        self.window.connect_close_request(move |_| {
            if this.save_pending.get() {
                this.save();
            }
            glib::Propagation::Proceed
        });
    }

    fn reload(&self) {
        let config = match Config::load(&Config::path()) {
            Ok(config) => config,
            Err(e) => {
                self.toast(&format!("Could not read the settings: {e}"));
                return;
            }
        };
        self.loading.set(true);
        self.hardware
            .set_selected((config.mode == Mode::Default).into());
        let index = effects().position(|mode| mode == config.effect);
        self.effect.set_selected(index.unwrap_or(0) as u32);
        let channel = |v: u8| f32::from(v) / 255.0;
        let Rgb { r, g, b } = config.color;
        self.color
            .set_rgba(&gdk::RGBA::new(channel(r), channel(g), channel(b), 1.0));
        self.brightness.set_value(config.brightness.into());
        self.min.set_value(config.min.into());
        self.speed.set_value(speed_of(config.period));
        self.show_relevant_rows(config.effect);
        self.direction.set_selected(config.reverse.into());
        self.config.replace(config);
        self.show_store_row();
        self.loading.set(false);
    }

    fn selected_effect(&self) -> Mode {
        effects()
            .nth(self.effect.selected() as usize)
            .unwrap_or(Mode::Static)
    }

    fn read_widgets(&self) -> Config {
        let rgba = self.color.rgba();
        let channel = |v: f32| (v * 255.0).round() as u8;
        let old_period = self.config.borrow().period;
        let speed = self.speed.value().round();
        let effect = self.selected_effect();
        Config {
            mode: if self.hardware.selected() == 1 {
                Mode::Default
            } else {
                effect
            },
            effect,
            color: Rgb::new(
                channel(rgba.red()),
                channel(rgba.green()),
                channel(rgba.blue()),
            ),
            brightness: self.brightness.value().round() as u8,
            min: self.min.value().round() as u8,
            // Keep an exact value from the command line unless the slider moved.
            period: if speed == speed_of(old_period) {
                old_period
            } else {
                period_of(speed)
            },
            reverse: self.direction.selected() == 1,
        }
    }

    fn show_relevant_rows(&self, mode: Mode) {
        let hardware = self.hardware.selected() == 1;
        self.lighting.set_description(hardware.then_some(
            "Hardware mode: the microphone plays the effect stored in its memory. \
             Changes here show up after you save them to the microphone.",
        ));

        self.color_row.set_visible(mode.uses_color());
        self.brightness_row.set_visible(mode.is_lit());
        self.min_row
            .set_visible(mode.is_animated() && !mode.is_rainbow());
        self.speed_row.set_visible(mode.is_animated());

        let directions = mode.directions();
        self.direction.set_visible(directions.is_some());
        if let Some(names) = directions {
            // Replacing the names resets the selection.
            let selected = self.direction.selected();
            let loading = self.loading.replace(true);
            self.direction
                .set_model(Some(&gtk::StringList::new(&names)));
            self.direction.set_selected(selected.min(1));
            self.loading.set(loading);
        }
    }

    fn on_change(self: &Rc<Self>) {
        if self.loading.get() {
            return;
        }
        self.show_relevant_rows(self.selected_effect());
        self.show_store_row();
        // Dragging a slider fires many signals; write the file once per delay.
        if !self.save_pending.replace(true) {
            let this = self.clone();
            glib::timeout_add_local_once(SAVE_DELAY, move || this.save());
        }
    }

    /// Stores the shown effect in the microphone, replacing the one it holds.
    fn store_effect(self: &Rc<Self>) {
        let this = self.clone();
        let config = self.read_widgets();
        self.store.set_sensitive(false);
        glib::spawn_future_local(async move {
            let write = move || Mic::open()?.store(&config);
            match gtk::gio::spawn_blocking(write).await {
                Ok(Ok(())) => this.toast("Saved to the microphone"),
                Ok(Err(e)) => this.toast(&format!("Could not save to the microphone: {e}")),
                Err(_) => this.toast("Could not save to the microphone"),
            }
            this.show_store_row();
        });
    }

    fn show_store_row(&self) {
        let config = self.read_widgets();
        let problem = device::store_report(&config).err();
        self.store.set_sensitive(problem.is_none());
        self.store_row
            .set_subtitle(problem.unwrap_or(match config.effect {
                Mode::Off => "Keeps the light off after closing the app and unplugging",
                Mode::Static => "Stays after closing the app and unplugging",
                _ => "Stays after closing the app; always saved at full brightness",
            }));
    }

    fn save(&self) {
        self.save_pending.set(false);
        let config = self.read_widgets();
        if config == *self.config.borrow() {
            return;
        }
        match config.save(&Config::path()) {
            Ok(()) => {
                self.config.replace(config);
            }
            Err(e) => self.toast(&format!("Could not save the settings: {e}")),
        }
    }

    fn toast(&self, message: &str) {
        show_toast(&self.toasts, message);
    }

    /// Adds the background service switch if the service is installed.
    fn add_service_switch(self: &Rc<Self>, group: &adw::PreferencesGroup) {
        if !systemctl(&["cat", SERVICE]) {
            return;
        }
        let row = adw::SwitchRow::builder()
            .title("Run in the background")
            .subtitle("Keep the lighting after closing this window and after a restart")
            .active(systemctl(&["is-enabled", "--quiet", SERVICE]))
            .build();
        group.add(&row);

        let this = self.clone();
        let reverting = Cell::new(false);
        row.connect_active_notify(move |row| {
            if reverting.get() {
                return;
            }
            let active = row.is_active();
            let action = if active { "enable" } else { "disable" };
            if !systemctl(&[action, "--now", SERVICE]) {
                this.toast("Could not change the background service");
                reverting.set(true);
                row.set_active(!active);
                reverting.set(false);
            }
        });
    }
}

fn show_toast(toasts: &adw::ToastOverlay, message: &str) {
    toasts.add_toast(adw::Toast::new(&glib::markup_escape_text(message)));
}

/// Opens the desktop's sound settings, or a volume control as a fallback.
fn open_sound_settings() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let mut candidates: Vec<&[&str]> = vec![
        &["systemsettings", "kcm_pulseaudio"],
        &["gnome-control-center", "sound"],
        &["pavucontrol"],
    ];
    if desktop.contains("GNOME") {
        candidates.swap(0, 1);
    }
    candidates.into_iter().any(|command| {
        // GLib also reaps the process when it ends.
        let args: Vec<_> = command.iter().map(std::ffi::OsStr::new).collect();
        gtk::gio::Subprocess::newv(&args, gtk::gio::SubprocessFlags::NONE).is_ok()
    })
}

fn describe(state: &State) -> String {
    match state {
        State::Starting => "Starting…".into(),
        State::Standby => "Controlled by the background service".into(),
        State::Released => "The microphone uses its own lighting".into(),
        State::Running => "Controlling the microphone".into(),
        State::Problem(message) => glib::markup_escape_text(message).into(),
    }
}

fn systemctl(args: &[&str]) -> bool {
    Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .is_ok_and(|output| output.status.success())
}
