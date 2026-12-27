//! The Preferences window (Edit → Preferences…, Ctrl+,): how Build & Test
//! starts, every command's key in every mode, where the side modules sit,
//! and the view's options. What it changes is kept where it was already
//! kept: the user's settings file (`"keys"`, `"layouts"`) and the app's
//! own remembered choices.

use super::commands::{self, COMMANDS, Mode, UserKey};
use super::{SideTab, TrackTab, dock};
use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum Page {
    #[default]
    Test,
    Keys,
    Panels,
    View,
}

impl Page {
    const ALL: [Page; 4] = [Page::Test, Page::Keys, Page::Panels, Page::View];

    fn name(self) -> &'static str {
        match self {
            Page::Test => "Build & Test",
            Page::Keys => "Keys",
            Page::Panels => "Panels",
            Page::View => "View",
        }
    }
}

#[derive(Default)]
pub(super) struct Prefs {
    pub open: bool,
    pub page: Page,
    /// Whose keys the Keys page lists: one mode, or every mode (`None`).
    pub scope: Option<Mode>,
    pub find: String,
    /// The command waiting for its new key.
    pub capture: Option<&'static str>,
}

/// The settings file's `"keys"` object for `keys` (read back by
/// [`commands::user_keys`]).
pub(super) fn keys_json(keys: &[UserKey]) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    for key in keys {
        let scope = key.mode.map_or("global".to_string(), |mode| mode.name().to_lowercase());
        let entry = out.entry(scope).or_insert_with(|| serde_json::json!({}));
        entry[key.id] = serde_json::Value::String(key.chord.clone());
    }
    serde_json::Value::Object(out)
}

fn scope_name(scope: Option<Mode>) -> &'static str {
    scope.map_or("Every mode", |mode| mode.name())
}

impl TrackTab {
    /// Give command `id` the key `chord` in `scope` (replacing what the
    /// owner set there before) and write the settings file.
    pub(super) fn set_user_key(&mut self, scope: Option<Mode>, id: &'static str, chord: &str) -> Result<(), String> {
        let (key, ctrl, shift, alt, chord) = commands::parse_chord(chord).ok_or_else(|| format!("\"{chord}\" is not a key"))?;
        self.user_keys.retain(|k| !(k.mode == scope && k.id == id));
        self.user_keys.push(UserKey { mode: scope, id, chord, key, ctrl, shift, alt });
        self.save_user_keys()
    }

    /// Back to the command's own key in `scope`.
    pub(super) fn clear_user_key(&mut self, scope: Option<Mode>, id: &str) -> Result<(), String> {
        self.user_keys.retain(|k| !(k.mode == scope && k.id == id));
        self.save_user_keys()
    }

    fn save_user_keys(&mut self) -> Result<(), String> {
        match &self.settings {
            Some(path) => crate::settings::save_key(path, "keys", keys_json(&self.user_keys)).map_err(|error| format!("settings not saved: {error}")),
            None => Ok(()),
        }
    }

    /// While a command waits for its key: the next key pressed is taken
    /// (Esc gives up) and nothing else sees it. Called before any other
    /// key handling of the frame.
    pub(super) fn prefs_capture(&mut self, ctx: &egui::Context) {
        let Some(id) = self.prefs.capture else { return };
        let pressed = ctx.input_mut(|i| {
            let found = i.events.iter().find_map(|event| match event {
                egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            });
            // Nothing typed reaches the editor while a key is being chosen.
            i.events.retain(|event| !matches!(event, egui::Event::Key { .. } | egui::Event::Text(_)));
            found
        });
        let Some((key, modifiers)) = pressed else { return };
        self.prefs.capture = None;
        if key == egui::Key::Escape {
            return;
        }
        let mut chord = String::new();
        for (on, name) in [(modifiers.ctrl || modifiers.command, "Ctrl+"), (modifiers.shift, "Shift+"), (modifiers.alt, "Alt+")] {
            if on {
                chord.push_str(name);
            }
        }
        chord.push_str(key.name());
        let scope = self.prefs.scope;
        // The same key on another command of this scope: say so (the newest wins when pressed).
        let clash = self.user_keys.iter().find(|k| k.mode == scope && k.id != id && k.chord == chord).map(|k| k.id);
        self.status = match self.set_user_key(scope, id, &chord) {
            Ok(()) => match clash.and_then(commands::find) {
                Some(other) => format!("{chord}: also set for \"{}\" in {} — change one of them", other.label, scope_name(scope)),
                None => format!("{chord} · {}", commands::find(id).map_or(id, |c| c.label)),
            },
            Err(problem) => problem,
        };
    }

    /// The Preferences window.
    pub(super) fn prefs_window(&mut self, ctx: &egui::Context) {
        if !self.prefs.open {
            self.prefs.capture = None;
            return;
        }
        let mut open = true;
        egui::Window::new("Preferences").open(&mut open).collapsible(false).default_size([640.0, 520.0]).min_width(520.0).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            ui.horizontal(|ui| {
                for page in Page::ALL {
                    ui.selectable_value(&mut self.prefs.page, page, egui::RichText::new(page.name()).strong());
                }
            });
            ui.separator();
            match self.prefs.page {
                Page::Test => self.prefs_test(ui),
                Page::Keys => self.prefs_keys(ui),
                Page::Panels => self.prefs_panels(ui),
                Page::View => self.prefs_view(ui),
            }
            ui.separator();
            let file = self.settings.as_ref().map_or("no settings file".to_string(), |path| path.display().to_string());
            ui.weak(format!("Keys and panels are kept in {file}")).on_hover_text("One JSON file: \"keys\" and \"layouts\". It can be edited by hand; it is read when the editor starts.");
        });
        if !open {
            self.prefs.open = false;
        }
    }

    fn prefs_test(&mut self, ui: &mut egui::Ui) {
        self.controls_menu(ui);
    }

    fn prefs_keys(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Keys of");
            egui::ComboBox::from_id_salt("prefs_scope").selected_text(scope_name(self.prefs.scope)).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.prefs.scope, None, "Every mode").on_hover_text("A key set here works in every mode, unless a mode has its own");
                for mode in Mode::ALL {
                    ui.selectable_value(&mut self.prefs.scope, Some(mode), egui::RichText::new(mode.name()).color(mode.colour()));
                }
            });
            ui.add(egui::TextEdit::singleline(&mut self.prefs.find).hint_text("find a command").desired_width(180.0));
            if ui.small_button("✖").on_hover_text("Clear the search").clicked() {
                self.prefs.find.clear();
            }
        });
        ui.weak("Click a key to change it, then press the new one (Esc: leave it). ⟲ gives the command its own key back.");
        let scope = self.prefs.scope;
        let find = self.prefs.find.to_lowercase();
        let mut capture = self.prefs.capture;
        let mut clear: Option<&'static str> = None;
        egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("prefs_keys").num_columns(4).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
                let mut category = None;
                for command in COMMANDS.iter().filter(|c| find.is_empty() || c.label.to_lowercase().contains(&find) || c.id.contains(&find)) {
                    if category != Some(command.category) {
                        category = Some(command.category);
                        ui.strong(command.category.name());
                        ui.end_row();
                    }
                    ui.label(command.label).on_hover_text(format!("{}\n({})", command.about, command.id));
                    let own = self.user_keys.iter().find(|k| k.mode == scope && k.id == command.id).map(|k| k.chord.clone());
                    let shown = match (&own, scope) {
                        (Some(chord), _) => chord.clone(),
                        (None, Some(mode)) => self.key_of(mode, command.id),
                        (None, None) => commands::GLOBAL_KEYS.iter().find(|b| b.id == command.id).map_or(String::new(), |b| b.chord.to_string()),
                    };
                    let waiting = capture == Some(command.id);
                    let text = if waiting { "press a key…".to_string() } else if shown.is_empty() { "—".to_string() } else { shown };
                    let button = egui::Button::new(egui::RichText::new(text).monospace()).min_size(egui::vec2(120.0, 0.0)).selected(waiting);
                    if ui.add(button).on_hover_text("Click, then press the key (with Ctrl, Shift or Alt if you like)").clicked() {
                        capture = if waiting { None } else { Some(command.id) };
                    }
                    if own.is_some() {
                        if ui.small_button("⟲").on_hover_text("Back to its own key").clicked() {
                            clear = Some(command.id);
                        }
                    } else {
                        ui.label("");
                    }
                    // Where else it has a key.
                    let elsewhere = match scope {
                        Some(mode) => commands::key_anywhere(mode, command.id).filter(|(_, other)| *other != mode).map(|(key, other)| format!("{key} in {}", other.name())),
                        None => Mode::ALL.into_iter().find_map(|mode| commands::mode_keys(mode).iter().find(|b| b.id == command.id).map(|b| format!("{} in {}", b.chord, mode.name()))),
                    };
                    ui.weak(elsewhere.unwrap_or_default());
                    ui.end_row();
                }
            });
        });
        self.prefs.capture = capture;
        if let Some(id) = clear
            && let Err(problem) = self.clear_user_key(scope, id)
        {
            self.status = problem;
        }
        ui.horizontal(|ui| {
            let mine = self.user_keys.len();
            ui.weak(format!("{mine} key(s) of your own"));
            if ui.add_enabled(mine > 0, egui::Button::new("Reset all keys")).on_hover_text("Every command back to its own key, in every mode").clicked() {
                self.user_keys.clear();
                if let Err(problem) = self.save_user_keys() {
                    self.status = problem;
                }
            }
        });
        ui.weak("Ctrl+Z, Delete, N, T, P and the other older built-in keys keep working beside a key you add.");
    }

    fn prefs_panels(&mut self, ui: &mut egui::Ui) {
        ui.weak("Where each side module sits in each mode. The layout changes with the mode.");
        egui::Grid::new("prefs_panels").num_columns(Mode::ALL.len() + 1).striped(true).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("");
            for mode in Mode::ALL {
                ui.label(egui::RichText::new(mode.name()).monospace().strong().color(mode.colour())).on_hover_text(mode.about());
            }
            ui.end_row();
            for tab in SideTab::ALL {
                ui.strong(tab.name()).on_hover_text(tab.about());
                for mode in Mode::ALL {
                    let before = self.dock.of(mode).place(tab);
                    let mut place = before;
                    let name = |place: dock::Place| match place {
                        dock::Place::Left => "left",
                        dock::Place::Right => "right",
                        dock::Place::Hidden => "hidden",
                    };
                    egui::ComboBox::from_id_salt(("prefs_place", tab.name(), mode.name())).selected_text(name(place)).width(70.0).show_ui(ui, |ui| {
                        for choice in [dock::Place::Left, dock::Place::Right, dock::Place::Hidden] {
                            ui.selectable_value(&mut place, choice, name(choice));
                        }
                    });
                    if place != before {
                        self.dock.of_mut(mode).put(tab, place);
                    }
                }
                ui.end_row();
            }
        });
        ui.horizontal(|ui| {
            if ui.button(format!("{}'s arrangement in every mode", self.mode.name())).on_hover_text("Copy the current mode's arrangement to the others").clicked() {
                let layout = self.dock.of(self.mode).clone();
                self.dock.layouts = std::array::from_fn(|_| layout.clone());
            }
            if ui.button("Everything on the left").on_hover_text("The arrangement the editor starts with").clicked() {
                self.dock = dock::Dock::all_left();
            }
        });
    }

    fn prefs_view(&mut self, ui: &mut egui::Ui) {
        const PREF_GRID: crate::settings::Pref = crate::settings::Pref { name: "point_grid", legacy: "" };
        const PREF_NODES: crate::settings::Pref = crate::settings::Pref { name: "show_nodes", legacy: "" };
        const PREF_SPEED: crate::settings::Pref = crate::settings::Pref { name: "fly_speed", legacy: "" };
        let (old_grid, old_nodes, old_speed) = (self.view3d.point_grid, self.view3d.show_nodes, self.view3d.fly_speed);
        super::view3d::view_options(ui);
        ui.separator();
        egui::Grid::new("prefs_view").num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| {
            let mut active_theme = crate::theme::current(ui.ctx());
            ui.label("Theme");
            ui.horizontal(|ui| {
                for choice in crate::theme::AppTheme::ALL {
                    if ui.selectable_value(&mut active_theme, choice, choice.label()).changed() {
                        crate::theme::set_theme(ui.ctx(), active_theme);
                    }
                }
            });
            ui.end_row();
            ui.label("Snap dragged points to").on_hover_text("Round dragged control points and roads to this grid (world units)");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.view3d.point_grid, None, "off");
                for g in [5.0, 10.0, 25.0, 50.0, 100.0] {
                    ui.selectable_value(&mut self.view3d.point_grid, Some(g), format!("{g:.0}"));
                }
            });
            ui.end_row();
            ui.label("Checkpoint nodes");
            ui.checkbox(&mut self.view3d.show_nodes, "Draw the game's checkpoint nodes across the road");
            ui.end_row();
            ui.label("Free camera speed").on_hover_text("Also the mouse wheel while holding right-click");
            ui.add(egui::Slider::new(&mut self.view3d.fly_speed, 0.1..=20.0).logarithmic(true).prefix("×"));
            ui.end_row();
            let mut always_wasd = super::view3d::always_wasd_fly(ui.ctx());
            ui.label("Camera fly");
            if ui
                .checkbox(&mut always_wasd, "Always-on WASD / E / Q (default: hold Right-Click)")
                .on_hover_text("Off keeps bare W/A/S/D/E/Q free for tools until you hold right-click")
                .changed()
            {
                let _ = crate::settings::set(ui.ctx(), super::view3d::ALWAYS_WASD_FLY, always_wasd);
            }
            ui.end_row();
        });
        if self.view3d.point_grid != old_grid {
            let _ = crate::settings::set(ui.ctx(), PREF_GRID, self.view3d.point_grid);
        }
        if self.view3d.show_nodes != old_nodes {
            let _ = crate::settings::set(ui.ctx(), PREF_NODES, self.view3d.show_nodes);
        }
        if (self.view3d.fly_speed - old_speed).abs() > 1e-6 {
            let _ = crate::settings::set(ui.ctx(), PREF_SPEED, self.view3d.fly_speed);
        }
    }
}
