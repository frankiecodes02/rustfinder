#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod icons;
mod index;
mod launch;
mod panel;
#[cfg(windows)]
mod resident;
mod search;
mod settings;
#[cfg(windows)]
mod update;
mod worker;

use std::{sync::mpsc, thread::JoinHandle};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, Modifiers, Rect, RichText, Sense, Stroke,
    TextFormat, ViewportCommand, emath::GuiRounding, pos2, text::LayoutJob, vec2,
};

use search::Hit;
use settings::{Saver, Settings, Size};
use worker::{Event, Worker};

const SIZE: egui::Vec2 = vec2(720.0, 480.0);
/// How long the window takes to appear, in seconds.
#[cfg(windows)]
const FADE: f32 = 0.12;
fn main() -> eframe::Result {
    #[cfg(windows)]
    let hidden = std::env::args().any(|arg| arg == "--hidden");
    #[cfg(windows)]
    let Some(claim) = resident::claim(hidden) else { return Ok(()) };
    #[cfg_attr(not(windows), expect(unused_mut))]
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("rustfinder")
            .with_app_id("rustfinder")
            .with_inner_size(SIZE)
            // Tiling window managers float and centre windows of a fixed size.
            .with_resizable(false)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_active(true),
        centered: true,
        ..Default::default()
    };
    // eframe always shows its first frame. Paint it out of sight, without taking
    // the keyboard; the window is centred whenever it is shown later.
    #[cfg(windows)]
    if hidden {
        options.centered = false;
        options.viewport = options.viewport.with_active(false).with_position([-20000.0, -20000.0]);
    }
    let (keep, refresher) = mpsc::channel::<JoinHandle<()>>();
    let result = eframe::run_native(
        "rustfinder",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            let (worker, handle) = Worker::start(move || ctx.request_repaint());
            let _ = keep.send(handle);
            #[cfg_attr(not(windows), expect(unused_mut))]
            let mut app = App::new(&cc.egui_ctx, worker);
            #[cfg(windows)]
            app.stay_resident(cc, claim, hidden)?;
            Ok(Box::new(app))
        }),
    );
    // The window is gone. Let a running refresh finish, or an index of a large
    // disk would never be saved by someone who searches quickly.
    if let Ok(handle) = refresher.try_recv() {
        let _ = handle.join();
    }
    result
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    Open,
    Reveal,
}

struct App {
    worker: Worker,
    input: String,
    /// The query that `hits` answers.
    answered: String,
    hits: Vec<Hit>,
    total: usize,
    selected: usize,
    scroll_to_selected: bool,
    /// Enter was pressed before the results for the current input arrived.
    pending: Option<Action>,
    indexed: Option<(usize, usize, bool)>,
    error: Option<String>,
    /// The window is being dragged.
    moving: bool,
    settings: Settings,
    /// The settings that were last given to saver.
    saved: Settings,
    saver: Saver,
    /// The settings that egui and Windows have been told about.
    applied: Option<Settings>,
    settings_open: bool,
    /// Windows can round the corners and frost the glass.
    effects: bool,
    #[cfg(windows)]
    icons: icons::Icons,
    #[cfg(windows)]
    resident: Option<Resident>,
}

/// The hidden life of the window between searches.
#[cfg(windows)]
struct Resident {
    window: resident::Resident,
    commands: mpsc::Receiver<resident::Command>,
    /// Frames left to paint before hiding, so that the next time the window
    /// appears it does not flash the previous search.
    hide_after: Option<u8>,
    refreshed: std::time::Instant,
    /// When the window last appeared.
    shown: std::time::Instant,
    updates: update::Updates,
}

/// Opening the window again within this time does not walk the disk again.
#[cfg(windows)]
const REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);

#[cfg(windows)]
const KEYS: &str = "Enter open · Ctrl+Enter show in folder · Esc hide";
#[cfg(not(windows))]
const KEYS: &str = "Enter open · Ctrl+Enter show in folder · Esc close";

/// A result, as it is painted.
struct Row<'a> {
    name: &'a str,
    dir: &'a str,
    query: &'a str,
    folder: bool,
    selected: bool,
    hovered: bool,
}

impl App {
    fn new(ctx: &egui::Context, worker: Worker) -> Self {
        // The one that the colours of the chosen scheme are given to.
        ctx.set_theme(egui::Theme::Dark);
        let settings = Settings::load();
        Self {
            worker,
            input: String::new(),
            answered: String::new(),
            hits: Vec::new(),
            total: 0,
            selected: 0,
            scroll_to_selected: false,
            pending: None,
            indexed: None,
            error: None,
            moving: false,
            saved: settings.clone(),
            saver: Saver::start({
                let ctx = ctx.clone();
                move || ctx.request_repaint()
            }),
            settings,
            applied: None,
            settings_open: false,
            effects: false,
            #[cfg(windows)]
            icons: icons::Icons::start(ctx),
            #[cfg(windows)]
            resident: None,
        }
    }

    #[cfg(windows)]
    fn stay_resident(
        &mut self,
        cc: &eframe::CreationContext<'_>,
        claim: resident::Claim,
        hidden: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::Win32(handle) = cc.window_handle()?.as_raw() else {
            return Err("not a Win32 window".into());
        };
        let (outbox, commands) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        let window = resident::Resident::start(claim, handle.hwnd.get(), move |command| {
            let _ = outbox.send(command);
            ctx.request_repaint();
        });
        let ctx = cc.egui_ctx.clone();
        self.resident = Some(Resident {
            window,
            commands,
            hide_after: hidden.then_some(1),
            refreshed: std::time::Instant::now(),
            shown: std::time::Instant::now(),
            updates: update::Updates::watch(move || ctx.request_repaint()),
        });
        Ok(())
    }

    #[cfg(windows)]
    fn obey(&mut self, ctx: &egui::Context) {
        // Alt+F4 puts the window away like Esc does, or the hotkey would die with it.
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dismiss(ctx);
        }
        let Some(resident) = &mut self.resident else { return };
        match &mut resident.hide_after {
            Some(0) => {
                resident.window.hide();
                resident.hide_after = None;
            }
            Some(frames) => {
                *frames -= 1;
                ctx.request_repaint();
            }
            None => {}
        }
        if let Some(message) = resident.updates.poll() {
            self.error = Some(message);
        }
        while let Some(command) = self.resident.as_ref().and_then(|r| r.commands.try_recv().ok()) {
            match command {
                resident::Command::Dismiss => self.dismiss(ctx),
                resident::Command::Failed(message) => self.error = Some(message),
                resident::Command::Shown => {
                    let Some(resident) = &mut self.resident else { return };
                    resident.shown = std::time::Instant::now();
                    if resident.refreshed.elapsed() > REFRESH_INTERVAL {
                        resident.refreshed = std::time::Instant::now();
                        self.worker.refresh();
                        if let Some((_, _, fresh)) = &mut self.indexed {
                            *fresh = false;
                        }
                    }
                }
            }
        }
    }

    /// Done with this search.
    #[cfg(windows)]
    fn dismiss(&mut self, ctx: &egui::Context) {
        self.input.clear();
        self.answered.clear();
        self.hits.clear();
        (self.total, self.selected) = (0, 0);
        (self.pending, self.error) = (None, None);
        self.settings_open = false;
        self.scroll_to_selected = true;
        self.icons.forget();
        if let Some(resident) = &mut self.resident {
            resident.hide_after = Some(2);
        }
        ctx.request_repaint();
    }

    #[cfg(not(windows))]
    fn dismiss(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /// The Google prompt, if the input is a web search.
    fn web_prompt(&self) -> Option<&str> {
        self.input.trim_start().strip_prefix('@').map(str::trim)
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.worker.events.try_recv() {
            match event {
                Event::Results { query, hits, total } if query == self.input => {
                    // A refresh re-answers the same query: stay on the same file.
                    let kept = self.hits.get(self.selected).filter(|_| query == self.answered);
                    self.selected = kept
                        .and_then(|old| hits.iter().position(|h| h.name == old.name && h.dir == old.dir))
                        .unwrap_or(0);
                    (self.answered, self.hits, self.total) = (query, hits, total);
                    if let Some(action) = self.pending.take() {
                        self.act(ctx, action);
                    }
                }
                Event::Results { .. } => {}
                Event::Ready { files, unreadable, fresh } => {
                    // The cached index can finish loading after the refresh.
                    if fresh || self.indexed.is_none() {
                        self.indexed = Some((files, unreadable, fresh));
                    }
                }
                Event::Failed(message) => self.error = Some(message),
            }
        }
    }

    fn input_changed(&mut self) {
        self.error = None;
        self.pending = None;
        self.selected = 0;
        self.scroll_to_selected = true;
        if self.web_prompt().is_none() {
            self.worker.query(&self.input);
        }
    }

    fn act(&mut self, ctx: &egui::Context, action: Action) {
        let result = if let Some(prompt) = self.web_prompt() {
            if prompt.is_empty() {
                return;
            }
            launch::google(prompt)
        } else if self.input.trim().is_empty() {
            return;
        } else if self.answered != self.input {
            self.pending = Some(action);
            return;
        } else if let Some(hit) = self.hits.get(self.selected) {
            match action {
                Action::Open => launch::open_file(&hit.path()),
                Action::Reveal => launch::reveal(&hit.path()),
            }
        } else {
            return;
        };
        match result {
            Ok(()) => self.dismiss(ctx),
            Err(e) => self.error = Some(format!("Could not open: {e}")),
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        // Taken before the text field sees them.
        let (escape, up, down, reveal, open) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::Escape),
                i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp),
                i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::CTRL, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });
        if escape && self.settings_open {
            self.settings_open = false;
        } else if escape {
            self.dismiss(ctx);
        }
        if self.settings_open {
            return;
        }
        if up + down > 0 {
            let last = self.hits.len().saturating_sub(1);
            self.selected = (self.selected + down).min(last).saturating_sub(up);
            self.scroll_to_selected = true;
        }
        if reveal {
            self.act(ctx, Action::Reveal);
        } else if open {
            self.act(ctx, Action::Open);
        }
    }

    fn row_height(&self) -> f32 {
        match self.settings.size {
            Size::Compact => 36.0,
            Size::Normal => 46.0,
            Size::Large => 58.0,
        }
    }

    fn paint_row(&mut self, ui: &egui::Ui, rect: Rect, row: &Row) {
        let theme = self.settings.theme();
        let (icon, name_size, dir_size) = match self.settings.size {
            Size::Compact => (24.0, 13.5, 10.5),
            Size::Normal => (32.0, 15.0, 11.5),
            Size::Large => (40.0, 18.5, 13.0),
        };
        let painter = ui.painter();
        if row.selected {
            painter.rect_filled(rect, CornerRadius::same(6), theme.selected);
        } else if row.hovered {
            painter.rect_filled(rect, CornerRadius::same(6), theme.selected.gamma_multiply(0.5));
        }
        let mut left = 12.0;
        if self.settings.icons {
            // On whole pixels, or it is blurred.
            let corner = rect.min + vec2(8.0, (rect.height() - icon) / 2.0);
            let place = Rect::from_min_size(corner.round_to_pixels(ui.ctx().pixels_per_point()), vec2(icon, icon));
            self.paint_icon(ui, place, row);
            left = 8.0 + icon + 10.0;
        }
        let line = |size: f32, color: Color32, text: &str, marked: &[std::ops::Range<usize>]| {
            let mut job = LayoutJob { break_on_newline: false, ..Default::default() };
            let format = |color| TextFormat::simple(FontId::proportional(size), color);
            let mut done = 0;
            for range in marked {
                job.append(&text[done..range.start], 0.0, format(color));
                job.append(&text[range.clone()], 0.0, format(theme.accent));
                done = range.end;
            }
            job.append(&text[done..], 0.0, format(color));
            job.wrap.max_width = rect.width() - left - 12.0;
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            painter.layout_job(job)
        };
        let marked = if self.settings.highlight { search::matched(row.query, row.name) } else { Vec::new() };
        let name = line(name_size, theme.text, row.name, &marked);
        let dir = line(dir_size, theme.dim, row.dir, &[]);
        let top = rect.top() + (rect.height() - name.size().y - dir.size().y) / 2.0;
        let below = top + name.size().y;
        painter.galley(pos2(rect.left() + left, top), name, theme.text);
        painter.galley(pos2(rect.left() + left, below), dir, theme.dim);
    }

    #[cfg(windows)]
    fn paint_icon(&mut self, ui: &egui::Ui, place: Rect, row: &Row) {
        let path = std::path::Path::new(row.dir).join(row.name);
        let width = place.width() * ui.ctx().pixels_per_point();
        if let Some(icon) = self.icons.get(ui.ctx(), path, row.folder, width) {
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(icon.id(), place, whole, Color32::WHITE);
        }
    }

    #[cfg(not(windows))]
    fn paint_icon(&mut self, ui: &egui::Ui, place: Rect, row: &Row) {
        let (picture, font) = (if row.folder { "🗀" } else { "🗋" }, FontId::proportional(place.height() * 0.75));
        ui.painter().text(place.center(), Align2::CENTER_CENTER, picture, font, self.settings.theme().dim);
    }

    fn results(&mut self, ui: &mut egui::Ui) {
        let mut clicked = None;
        let scroll = std::mem::take(&mut self.scroll_to_selected);
        let height = self.row_height();
        let query = std::mem::take(&mut self.answered);
        let hits = std::mem::take(&mut self.hits);
        let folder = search::folder_query(&query).is_some();
        if self.settings.transparency > 0 {
            // It is painted in the background colour, over the background.
            ui.spacing_mut().scroll.fade.strength = 0.0;
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, hit) in hits.iter().enumerate() {
                let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
                let selected = i == self.selected;
                if selected && scroll {
                    row.scroll_to_me(None);
                }
                // Pictures are loaded only for what can be seen.
                if ui.is_rect_visible(rect) {
                    let hovered = row.hovered();
                    let (name, dir, query) = (&hit.name, &hit.dir, &query);
                    self.paint_row(ui, rect, &Row { name, dir, query, folder, selected, hovered });
                }
                if row.clicked() {
                    let reveal = ui.input(|i| i.modifiers.ctrl);
                    clicked = Some((i, if reveal { Action::Reveal } else { Action::Open }));
                }
            }
        });
        (self.answered, self.hits) = (query, hits);
        if let Some((i, action)) = clicked {
            // The row on screen is what was clicked, even if newer input is pending.
            self.selected = i;
            if self.answered == self.input {
                self.act(ui.ctx(), action);
            }
        }
    }

    /// Offers a newer version, if there is one.
    #[cfg(windows)]
    fn update_bar(&mut self, ui: &mut egui::Ui) {
        let theme = self.settings.theme();
        let Some(updates) = self.resident.as_mut().map(|r| &mut r.updates) else { return };
        let (text, sense) = match updates.state {
            None => return,
            Some(update::State::Available(version)) => {
                (format!("rustfinder {version} is available. Click here to update"), Sense::click())
            }
            Some(update::State::Installing(version)) => {
                (format!("Updating to rustfinder {version}…"), Sense::hover())
            }
        };
        let (rect, bar) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), sense);
        let fill = theme.notice().lerp_to_gamma(theme.accent, if bar.hovered() { 0.15 } else { 0.0 });
        ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), theme.text);
        if bar.clicked() {
            self.error = None;
            updates.install();
        }
        ui.add_space(6.0);
    }

    fn message(&self) -> Option<String> {
        if let Some(prompt) = self.web_prompt() {
            return Some(if prompt.is_empty() {
                "Type a prompt to search Google".into()
            } else {
                format!("Press Enter to search Google for “{prompt}”")
            });
        }
        if self.input.trim().is_empty() {
            return Some("Type to find a file. Start with / to find a folder, or @ to search Google".into());
        }
        let folder = search::folder_query(&self.input);
        if folder == Some("") {
            return Some("Type the name of a folder".into());
        }
        if self.indexed.is_none() {
            return Some("Reading the disk for the first time…".into());
        }
        let none = if folder.is_some() { "No folders found" } else { "No files found" };
        (self.answered == self.input && self.hits.is_empty()).then(|| none.into())
    }

    fn status(&self) -> String {
        let Some((files, unreadable, fresh)) = self.indexed else { return "Indexing…".into() };
        let mut status = format!("{files} files");
        if let Some(folder) = search::folder_query(&self.input) {
            if !folder.is_empty() {
                status = format!("{} matching folders", self.total);
            }
        } else if !self.input.trim().is_empty() && self.web_prompt().is_none() {
            status = format!("{} matches in {status}", self.total);
        }
        if !fresh {
            status += " · refreshing…";
        } else if unreadable > 0 {
            status += &format!(" · {unreadable} folders need admin rights");
        }
        status
    }
}

impl App {
    /// Tell egui and Windows about changed settings, and save them.
    fn apply_settings(&mut self, ctx: &egui::Context) {
        if self.applied.as_ref() != Some(&self.settings) {
            ctx.set_visuals_of(egui::Theme::Dark, self.settings.theme().visuals());
            #[cfg(windows)]
            {
                if self.applied.as_ref().is_some_and(|applied| applied.size != self.settings.size) {
                    self.icons.forget();
                }
                if let Some(resident) = &self.resident {
                    self.effects = resident.window.style(&self.settings);
                }
            }
            self.applied = Some(self.settings.clone());
            ctx.request_repaint();
        }
        // Not for every step of the slider.
        if self.settings != self.saved && !ctx.input(|i| i.pointer.any_down()) {
            self.saved = self.settings.clone();
            self.saver.save(&self.settings);
        }
        if let Some(e) = self.saver.error() {
            self.error = Some(format!("Could not save the settings: {e}"));
        }
    }

    /// How far the window has appeared, from 0 to 1.
    #[cfg(windows)]
    fn opacity(&self, ctx: &egui::Context) -> f32 {
        let Some(resident) = self.resident.as_ref().filter(|_| self.settings.fade) else { return 1.0 };
        if resident.hide_after.is_some() {
            // The last thing painted is what shows first the next time.
            return 0.0;
        }
        let opacity = resident.shown.elapsed().as_secs_f32() / FADE;
        if opacity < 1.0 {
            ctx.request_repaint();
        }
        opacity.min(1.0)
    }

    #[cfg(not(windows))]
    fn opacity(&self, _: &egui::Context) -> f32 {
        1.0
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        #[cfg(windows)]
        self.icons.receive(&ctx);
        #[cfg(windows)]
        self.obey(&ctx);
        self.keys(&ctx);
        self.apply_settings(&ctx);
        ui.set_opacity(self.opacity(&ctx));
        let open = self.settings_open;
        let theme = self.settings.theme();
        let background = theme.background.gamma_multiply(1.0 - f32::from(self.settings.transparency) / 100.0);
        // Dragging moves the window. Added first, so that everything on top of it
        // that reacts to the mouse goes before.
        let behind = ui.interact(ui.max_rect(), ui.scope_id().with("move"), Sense::drag());
        let mut dragged = behind.dragged_by(egui::PointerButton::Primary);

        egui::Frame::new().fill(background).inner_margin(14).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.horizontal(|ui| {
                let width = ui.available_width() - 38.0;
                if self.settings_open {
                    ui.allocate_ui(vec2(width, 30.0), |ui| {
                        ui.set_min_size(vec2(width, 30.0));
                        let title = RichText::new("Settings").size(24.0).color(theme.text);
                        ui.add(egui::Label::new(title).selectable(false));
                    });
                } else {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.input)
                            .hint_text(RichText::new("Search files and folders").size(24.0).color(theme.dim))
                            .font(FontId::proportional(24.0))
                            .text_color(theme.text)
                            .frame(egui::Frame::NONE)
                            .desired_width(width),
                    );
                    field.request_focus();
                    // With text in the field, dragging selects it.
                    dragged |= self.input.is_empty() && field.dragged_by(egui::PointerButton::Primary);
                    if field.changed() {
                        self.input_changed();
                    }
                }
                self.cog(ui);
            });
            ui.add_space(4.0);
            let line = ui.available_rect_before_wrap();
            ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, theme.selected));
            ui.add_space(8.0);

            ui.with_layout(egui::Layout::bottom_up(Align::Min), |ui| {
                ui.horizontal(|ui| {
                    match &self.error {
                        Some(e) => ui.colored_label(theme.error(), e),
                        None => ui.add(small(&self.status(), theme.dim)),
                    };
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.add(small(if self.settings_open { "Esc back" } else { KEYS }, theme.dim));
                    });
                });
                ui.add_space(6.0);
                #[cfg(windows)]
                self.update_bar(ui);
                ui.with_layout(egui::Layout::top_down(Align::Min), |ui| match self.message() {
                    _ if self.settings_open => self.settings_page(ui),
                    Some(text) => {
                        let at = ui.available_rect_before_wrap().center();
                        ui.painter().text(at, Align2::CENTER_CENTER, text, FontId::proportional(15.0), theme.dim);
                    }
                    None => self.results(ui),
                });
            });
        });
        if self.applied.as_ref() != Some(&self.settings) || self.settings_open != open {
            // Changed by a click just now, when half of the frame was painted.
            ctx.request_repaint();
        }
        // Not from the first press: that may yet be a click on a result, and
        // the system hides the mouse movement that tells them apart.
        let moving = dragged && ctx.input(|i| i.pointer.is_decidedly_dragging());
        if moving && !self.moving {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        self.moving = moving;
    }
}

/// Text at the bottom edge. Not selectable, so that dragging it moves the window.
fn small(text: &str, color: Color32) -> egui::Label {
    egui::Label::new(RichText::new(text).size(11.5).color(color)).selectable(false)
}
