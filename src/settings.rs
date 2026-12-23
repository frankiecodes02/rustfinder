//! How the window looks, and remembering it.

use std::{
    fs, io,
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
    thread::{self, JoinHandle},
    time::Duration,
};

use eframe::egui::{Color32, Stroke, Visuals};

/// More than this and text is hard to read over a bright window.
pub const MAX_TRANSPARENCY: u8 = 80;

pub struct Theme {
    pub name: &'static str,
    pub background: Color32,
    /// The selected result, and buttons.
    pub selected: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub accent: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const fn theme(name: &'static str, [background, selected, text, dim, accent]: [u32; 5]) -> Theme {
    Theme {
        name,
        background: rgb(background),
        selected: rgb(selected),
        text: rgb(text),
        dim: rgb(dim),
        accent: rgb(accent),
    }
}

/// The first is the default. They are saved by name.
pub const THEMES: [Theme; 10] = [
    theme("Midnight", [0x18191F, 0x303446, 0xE6E8F0, 0x8C91A5, 0x6EA0FF]),
    theme("Black", [0x000000, 0x262626, 0xF2F2F2, 0x8A8A8A, 0x00D1C1]),
    theme("Nord", [0x2E3440, 0x434C5E, 0xECEFF4, 0xA3AEC2, 0x88C0D0]),
    theme("Dracula", [0x282A36, 0x44475A, 0xF8F8F2, 0x9AA5CE, 0xFF79C6]),
    theme("Gruvbox", [0x282828, 0x45403D, 0xEBDBB2, 0xA89984, 0xFABD2F]),
    theme("Tokyo Night", [0x1A1B26, 0x2F3549, 0xC8D3F5, 0x828BB8, 0xBB9AF7]),
    theme("Catppuccin", [0x1E1E2E, 0x3A3C50, 0xCDD6F4, 0x9399B2, 0xF5C2E7]),
    theme("Rosé Pine", [0x191724, 0x332F48, 0xE0DEF4, 0x908CAA, 0xEBBCBA]),
    theme("Forest", [0x14201A, 0x284033, 0xE2EFE6, 0x86A593, 0x6FD391]),
    theme("Daylight", [0xF7F7FA, 0xDCE3F2, 0x1D2030, 0x646A80, 0x2F62D9]),
];

impl Theme {
    pub fn is_dark(&self) -> bool {
        self.background.r() < 128
    }

    /// For the bar that offers an update.
    pub fn notice(&self) -> Color32 {
        self.background.lerp_to_gamma(self.accent, 0.35)
    }

    pub fn error(&self) -> Color32 {
        if self.is_dark() { rgb(0xFF7878) } else { rgb(0xC02020) }
    }

    /// Colours for the sliders and buttons of egui.
    pub fn visuals(&self) -> Visuals {
        let mut visuals = if self.is_dark() { Visuals::dark() } else { Visuals::light() };
        visuals.override_text_color = Some(self.text);
        visuals.extreme_bg_color = self.selected;
        visuals.selection.bg_fill = self.background.lerp_to_gamma(self.accent, 0.45);
        visuals.selection.stroke = Stroke::new(1.0, self.text);
        visuals.text_cursor.stroke.color = self.accent;
        visuals.window_fill = self.background;
        visuals.panel_fill = self.background;
        let hover = self.selected.lerp_to_gamma(self.accent, 0.25);
        let widgets = &mut visuals.widgets;
        for (state, fill) in
            [(&mut widgets.inactive, self.selected), (&mut widgets.hovered, hover), (&mut widgets.active, hover)]
        {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.fg_stroke.color = self.accent;
        }
        visuals
    }
}

/// Settings with a few named choices.
macro_rules! choice {
    ($name:ident { $($variant:ident),+ }) => {
        #[derive(Clone, Copy, PartialEq, Debug)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),+];

            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => stringify!($variant)),+ }
            }

            fn parse(text: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|choice| choice.name() == text)
            }
        }
    };
}

choice!(Size { Compact, Normal, Large });
choice!(Corners { Square, Slight, Round });

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    /// Index into `THEMES`.
    pub theme: usize,
    /// Of the background, in percent.
    pub transparency: u8,
    /// Blur what is behind a transparent background.
    pub frosted: bool,
    pub size: Size,
    pub corners: Corners,
    /// Draw the edge of the window in the accent colour.
    pub border: bool,
    pub icons: bool,
    /// Colour the letters that match the search.
    pub highlight: bool,
    pub fade: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: 0,
            transparency: 0,
            frosted: false,
            size: Size::Normal,
            corners: Corners::Round,
            border: false,
            icons: true,
            highlight: true,
            fade: true,
        }
    }
}

impl Settings {
    pub fn theme(&self) -> &'static Theme {
        &THEMES[self.theme]
    }

    fn file() -> Option<PathBuf> {
        Some(dirs::config_local_dir()?.join("rustfinder").join("settings.txt"))
    }

    pub fn load() -> Self {
        Self::file().and_then(|file| fs::read_to_string(file).ok()).map_or_else(Self::default, |t| Self::parse(&t))
    }

    fn save(&self) -> io::Result<()> {
        let Some(file) = Self::file() else { return Ok(()) };
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(file, self.to_text())
    }

    fn to_text(&self) -> String {
        format!(
            "theme={}\ntransparency={}\nfrosted={}\nsize={}\ncorners={}\nborder={}\nicons={}\nhighlight={}\nfade={}\n",
            self.theme().name,
            self.transparency,
            self.frosted,
            self.size.name(),
            self.corners.name(),
            self.border,
            self.icons,
            self.highlight,
            self.fade,
        )
    }

    /// Whatever is missing or makes no sense keeps its default.
    fn parse(text: &str) -> Self {
        fn set<T>(place: &mut T, value: Option<T>) {
            if let Some(value) = value {
                *place = value;
            }
        }
        let mut settings = Self::default();
        for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
            let value = value.trim();
            match key.trim() {
                "theme" => set(&mut settings.theme, THEMES.iter().position(|theme| theme.name == value)),
                "transparency" => set(
                    &mut settings.transparency,
                    value.parse().ok().map(|percent: u8| percent.min(MAX_TRANSPARENCY)),
                ),
                "frosted" => set(&mut settings.frosted, value.parse().ok()),
                "size" => set(&mut settings.size, Size::parse(value)),
                "corners" => set(&mut settings.corners, Corners::parse(value)),
                "border" => set(&mut settings.border, value.parse().ok()),
                "icons" => set(&mut settings.icons, value.parse().ok()),
                "highlight" => set(&mut settings.highlight, value.parse().ok()),
                "fade" => set(&mut settings.fade, value.parse().ok()),
                _ => {}
            }
        }
        settings
    }
}

/// Saves settings without holding up the window: writing even this little can
/// take half a second while the disk is being searched.
pub struct Saver {
    outbox: Option<Sender<Settings>>,
    errors: Receiver<io::Error>,
    thread: Option<JoinHandle<()>>,
}

/// Something else may have the file open for a moment. When to try again, in milliseconds.
const RETRY: [u64; 3] = [50, 400, 2000];

impl Saver {
    /// `failed` is called when there is an error to look at.
    pub fn start(failed: impl Fn() + Send + 'static) -> Self {
        Self::start_with(Settings::save, failed)
    }

    fn start_with(
        save: impl Fn(&Settings) -> io::Result<()> + Send + 'static,
        failed: impl Fn() + Send + 'static,
    ) -> Self {
        let (outbox, inbox) = channel::<Settings>();
        let (to_window, errors) = channel();
        let thread = thread::spawn(move || {
            while let Ok(mut settings) = inbox.recv() {
                let mut waits = RETRY.iter();
                loop {
                    // Only the newest matter.
                    while let Ok(newer) = inbox.try_recv() {
                        settings = newer;
                    }
                    let Err(e) = save(&settings) else { break };
                    let Some(&wait) = waits.next() else {
                        let _ = to_window.send(e);
                        failed();
                        break;
                    };
                    thread::sleep(Duration::from_millis(wait));
                }
            }
        });
        Self { outbox: Some(outbox), errors, thread: Some(thread) }
    }

    pub fn save(&self, settings: &Settings) {
        if let Some(outbox) = &self.outbox {
            let _ = outbox.send(settings.clone());
        }
    }

    pub fn error(&self) -> Option<io::Error> {
        self.errors.try_recv().ok()
    }
}

impl Drop for Saver {
    /// Finish saving before the program ends.
    fn drop(&mut self) {
        self.outbox = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn saving_is_tried_again_and_ends_with_the_newest() {
        let tries = Arc::<Mutex<Vec<u8>>>::default();
        let log = tries.clone();
        let save = move |settings: &Settings| {
            let mut log = log.lock().unwrap();
            log.push(settings.transparency);
            if log.len() < 3 { Err(io::Error::other("in use")) } else { Ok(()) }
        };
        let saver = Saver::start_with(save, || panic!("it did succeed"));
        for transparency in 1..=30 {
            saver.save(&Settings { transparency, ..Settings::default() });
        }
        drop(saver);
        let tries = tries.lock().unwrap();
        assert!(tries.len() >= 3 && tries.last() == Some(&30), "{tries:?}");
    }

    #[test]
    fn an_error_that_stays_is_reported() {
        let saver = Saver::start_with(|_| Err(io::Error::other("denied")), || {});
        saver.save(&Settings::default());
        let error = saver.errors.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(error.to_string(), "denied");
    }

    #[test]
    fn settings_survive_saving() {
        let changed = Settings {
            theme: 7,
            transparency: 35,
            frosted: true,
            size: Size::Large,
            corners: Corners::Square,
            border: true,
            icons: false,
            highlight: false,
            fade: false,
        };
        assert_eq!(Settings::parse(&changed.to_text()), changed);
        assert_eq!(Settings::parse(&Settings::default().to_text()), Settings::default());
    }

    #[test]
    fn damaged_settings_fall_back_to_the_defaults() {
        for text in ["", "\0\0\0", "theme=Nope\nsize=\nfrosted=maybe\ntransparency=-5\nnew=1", "theme"] {
            assert_eq!(Settings::parse(text), Settings::default(), "{text:?}");
        }
        let settings = Settings::parse("transparency = 250\r\ntheme = Nord\r\n");
        assert_eq!((settings.transparency, settings.theme().name), (MAX_TRANSPARENCY, "Nord"));
    }

    /// The contrast ratio of the web accessibility guidelines.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let light = |c: Color32| {
            let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| {
                let v = f32::from(v) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            });
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        let (a, b) = (light(a), light(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn every_theme_is_readable() {
        for (i, theme) in THEMES.iter().enumerate() {
            assert!(THEMES[..i].iter().all(|other| other.name != theme.name));
            for (what, over, under, least) in [
                ("text", theme.text, theme.background, 7.0),
                ("selected text", theme.text, theme.selected, 6.0),
                ("notice", theme.text, theme.notice(), 4.5),
                ("dim", theme.dim, theme.background, 4.5),
                ("selected dim", theme.dim, theme.selected, 3.0),
                ("accent", theme.accent, theme.background, 4.5),
                ("selected accent", theme.accent, theme.selected, 3.0),
                ("error", theme.error(), theme.background, 4.5),
            ] {
                let ratio = contrast(over, under);
                assert!(ratio >= least, "{} {what}: {ratio}", theme.name);
            }
        }
    }
}
