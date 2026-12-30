//! The Audio tab: hardware volumes and a live level of the microphone.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};

use super::percent_row;
use crate::audio::{self, Change, LevelMeter, Mixer};

const LEVEL_REFRESH: Duration = Duration::from_millis(50);
const MIXER_REFRESH: Duration = Duration::from_secs(1);
const WRITE_DELAY: Duration = Duration::from_millis(80);

/// A volume slider with an on/off switch next to it.
struct Volume {
    row: adw::ActionRow,
    scale: gtk::Scale,
    switch: gtk::Switch,
}

impl Volume {
    fn new(title: &str, switch_tooltip: &str) -> Self {
        let (row, scale) = percent_row(title);
        let switch = gtk::Switch::builder()
            .valign(gtk::Align::Center)
            .tooltip_text(switch_tooltip)
            .build();
        row.add_suffix(&switch);
        Self { row, scale, switch }
    }

    fn show(&self, percent: Option<u8>, on: Option<bool>) {
        self.scale.set_sensitive(percent.is_some());
        self.switch.set_sensitive(on.is_some());
        self.scale.set_value(percent.unwrap_or(0).into());
        self.switch.set_active(on.unwrap_or(false));
    }
}

pub struct AudioPage {
    pub page: adw::PreferencesPage,
    mic: Volume,
    headphones: Volume,
    level: gtk::LevelBar,
    meter: RefCell<Option<LevelMeter>>,
    /// Set while widgets are updated from the mixer, to ignore their signals.
    loading: Cell<bool>,
    /// Changes not written yet; the mixer is not read back until they are.
    pending: RefCell<Vec<Change>>,
    writing: Cell<bool>,
    on_error: Box<dyn Fn(&str)>,
}

impl AudioPage {
    pub fn new(on_error: impl Fn(&str) + 'static) -> Rc<Self> {
        let mic = Volume::new("Gain", "Microphone on");
        let level = gtk::LevelBar::builder()
            .hexpand(true)
            .valign(gtk::Align::Center)
            .width_request(220)
            .build();
        // The built-in color thresholds are meant for batteries: low is bad.
        for name in ["low", "high", "full"] {
            level.remove_offset_value(Some(name));
        }
        let level_row = adw::ActionRow::builder().title("Level").build();
        level_row.add_suffix(&level);
        let mic_group = adw::PreferencesGroup::builder().title("Microphone").build();
        mic_group.add(&mic.row);
        mic_group.add(&level_row);

        let headphones = Volume::new("Volume", "Headphones on");
        let headphone_group = adw::PreferencesGroup::builder()
            .title("Headphones")
            .description(
                "The monitoring mix, equalizer, noise reduction, compressor and limiter \
                 are not supported yet.",
            )
            .build();
        headphone_group.add(&headphones.row);

        let page = adw::PreferencesPage::new();
        page.add(&mic_group);
        page.add(&headphone_group);

        let this = Rc::new(Self {
            page,
            mic,
            headphones,
            level,
            meter: RefCell::default(),
            loading: Cell::new(false),
            pending: RefCell::default(),
            writing: Cell::new(false),
            on_error: Box::new(on_error),
        });
        this.show(None);
        this.connect_changes();
        this.connect_refresh();
        this
    }

    fn connect_changes(self: &Rc<Self>) {
        let on_scale = |scale: &gtk::Scale, change: fn(u8) -> Change| {
            let this = self.clone();
            scale.connect_value_changed(move |scale| {
                this.queue(change(scale.value().round() as u8));
            });
        };
        on_scale(&self.mic.scale, Change::MicGain);
        on_scale(&self.headphones.scale, Change::HeadphoneVolume);

        let on_switch = |switch: &gtk::Switch, change: fn(bool) -> Change| {
            let this = self.clone();
            switch.connect_active_notify(move |switch| this.queue(change(switch.is_active())));
        };
        on_switch(&self.mic.switch, Change::MicOn);
        on_switch(&self.headphones.switch, Change::HeadphonesOn);
    }

    /// Reads the mixer and listens to the microphone only while the tab is visible.
    fn connect_refresh(self: &Rc<Self>) {
        let this = self.clone();
        self.page.connect_map(move |page| {
            this.meter.replace(Some(LevelMeter::start()));
            this.refresh();

            let weak = Rc::downgrade(&this);
            let level_page = page.downgrade();
            glib::timeout_add_local(LEVEL_REFRESH, move || {
                match (weak.upgrade(), level_page.upgrade()) {
                    (Some(this), Some(page)) if page.is_mapped() => {
                        let level = this.meter.borrow().as_ref().map_or(0.0, LevelMeter::level);
                        this.level.set_value(level.into());
                        glib::ControlFlow::Continue
                    }
                    _ => glib::ControlFlow::Break,
                }
            });
            let weak = Rc::downgrade(&this);
            let mixer_page = page.downgrade();
            glib::timeout_add_local(MIXER_REFRESH, move || {
                match (weak.upgrade(), mixer_page.upgrade()) {
                    (Some(this), Some(page)) if page.is_mapped() => {
                        this.refresh();
                        glib::ControlFlow::Continue
                    }
                    _ => glib::ControlFlow::Break,
                }
            });
        });
        let this = self.clone();
        self.page.connect_unmap(move |_| {
            this.meter.replace(None);
        });
    }

    fn is_busy(&self) -> bool {
        self.writing.get() || !self.pending.borrow().is_empty()
    }

    fn refresh(self: &Rc<Self>) {
        if self.is_busy() {
            return;
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            let mixer = gio::spawn_blocking(Mixer::read).await;
            // The user may have moved a slider in the meantime.
            if !this.is_busy() {
                this.show(mixer.ok().and_then(Result::ok));
            }
        });
    }

    fn show(&self, mixer: Option<Mixer>) {
        self.loading.set(true);
        let state = mixer.unwrap_or_default();
        self.mic.show(state.mic_gain, state.mic_on);
        self.mic.row.set_subtitle(match (mixer, state.mic_on) {
            (None, _) => "Microphone not connected",
            (_, Some(false)) => "Muted",
            _ => "",
        });
        self.headphones
            .show(state.headphone_volume, state.headphones_on);
        let plugged = state.headphones_plugged != Some(false);
        self.headphones
            .row
            .set_sensitive(mixer.is_some() && plugged);
        self.headphones
            .row
            .set_subtitle(match (plugged, state.headphones_on) {
                (false, _) => "Nothing plugged into the microphone",
                (_, Some(false)) => "Muted",
                _ => "",
            });
        self.loading.set(false);
    }

    fn queue(self: &Rc<Self>, change: Change) {
        if self.loading.get() {
            return;
        }
        // Dragging fires many changes; only the last one of each kind matters.
        let mut pending = self.pending.borrow_mut();
        pending.retain(|old| std::mem::discriminant(old) != std::mem::discriminant(&change));
        pending.push(change);
        if !self.writing.replace(true) {
            let this = self.clone();
            glib::spawn_future_local(async move { this.write_pending().await });
        }
    }

    async fn write_pending(self: Rc<Self>) {
        loop {
            glib::timeout_future(WRITE_DELAY).await;
            let changes = self.pending.take();
            if changes.is_empty() {
                break;
            }
            let write = move || changes.into_iter().try_for_each(audio::apply);
            if let Ok(Err(e)) = gio::spawn_blocking(write).await {
                (self.on_error)(&format!("Could not change the volume: {e}"));
            }
        }
        self.writing.set(false);
        self.refresh();
    }
}
