//! The library's lists: the search line, the filters, and what they leave —
//! models by stage and kind, textures as swatches, files by folder.

use crate::kit::Choices as _;
use super::*;
use crate::kit::{self, Axis};
use crate::places::set_places;
use load::MAX_MATCHES;
use std::path::Path;

const ERROR: egui::Color32 = egui::Color32::LIGHT_RED;

/// Whether `text` has what was searched for (`needle` is in capitals).
fn found(needle: &str, text: &str) -> bool {
    crate::names::found(needle, &[text])
}

/// Whether stage `stage` is what was searched for: its number, its course's
/// name or its venue's.
fn found_stage(needle: &str, stage: u8) -> bool {
    found(needle, &stage_label(stage)) || found(needle, venue_for_slot(stage).preset().label)
}

/// Why nothing of the retail disc can be shown.
fn no_iso(ui: &mut egui::Ui) {
    ui.add(egui::Label::new(egui::RichText::new("Choose your GFZE01 disc under File → Paths… to browse the game's own models and textures.").weak()).wrap());
}

fn section(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).strong()
}

impl AssetLibrary {
    pub(super) fn show_shelf(&mut self, ui: &mut egui::Ui, shelf: Shelf, desk: &mut Desk) {
        self.search_line(ui, shelf, desk);
        self.folder_field(ui);
        self.filters(ui, shelf);
        let needle = match shelf {
            Shelf::Models => &self.search_models,
            Shelf::Textures => &self.search_textures,
        };
        let needle = needle.trim().to_ascii_uppercase();
        let (canvas, listed) = match shelf {
            Shelf::Models => (self.look.model_canvas, self.look.models_open),
            Shelf::Textures => (self.look.texture_canvas, self.look.stages_open || self.look.swatches_open || self.texture_filter != TextureFilter::All),
        };
        // With every list folded the preview has the panel to itself.
        let footer = kit::Footer { canvas: if listed { canvas } else { f32::MAX }, canvas_min: 64.0, body_min: if listed { 96.0 } else { 44.0 } };
        let after = kit::body_and_footer(
            ui,
            if shelf == Shelf::Models { "models" } else { "textures" },
            footer,
            &mut (&mut *self, desk),
            |(library, desk), ui| match shelf {
                Shelf::Models => library.models_body(ui, &needle, desk),
                Shelf::Textures => library.textures_body(ui, &needle, desk),
            },
            |(library, desk), ui, canvas| library.docked_preview(ui, shelf, canvas, desk),
        );
        if after != footer.canvas {
            match shelf {
                Shelf::Models => self.look.model_canvas = after,
                Shelf::Textures => self.look.texture_canvas = after,
            }
        }
    }

    /// Search, what can be added, and how it is shown.
    fn search_line(&mut self, ui: &mut egui::Ui, shelf: Shelf, desk: &mut Desk) {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("⋯", |ui| self.view_menu(ui, shelf)).response.on_hover_text("How the library is shown");
                ui.menu_button("+", |ui| {
                    let file = if shelf == Shelf::Textures { "Import PNG textures… (Ctrl+I)" } else { "Import GLB models… (Ctrl+I)" };
                    if ui.button(file).on_hover_text("Copied into the track's folder").clicked() {
                        desk.out.action = Some(LibraryAction::ImportFile(shelf));
                        ui.close();
                    }
                    ui.separator();
                    if ui.add_enabled(!self.picking, egui::Button::new("Add a folder…")).on_hover_text("List a folder of yours beside the track's own").clicked() {
                        self.pick_folder();
                        ui.close();
                    }
                    if ui.button("Type a folder path…").clicked() {
                        self.adding = Some(String::new());
                        ui.close();
                    }
                    if ui.button("Read the folders again").clicked() {
                        self.refresh();
                        ui.close();
                    }
                })
                .response
                .on_hover_text("Add files and folders");
                let (search, hint) = match shelf {
                    Shelf::Models => (&mut self.search_models, "search models"),
                    Shelf::Textures => (&mut self.search_textures, "search stages, names, #"),
                };
                if !search.is_empty() && ui.small_button("✖").on_hover_text("Clear search").clicked() {
                    search.clear();
                }
                ui.add(egui::TextEdit::singleline(search).id_salt("search") // (the ✖ coming must not take its focus)
                    .hint_text(hint).desired_width(f32::INFINITY));
            });
        });
    }

    fn view_menu(&mut self, ui: &mut egui::Ui, shelf: Shelf) {
        match shelf {
            Shelf::Textures => {
                ui.weak("Swatches");
                ui.horizontal(|ui| {
                    for (name, size) in [("Small", 42.0), ("Medium", 56.0), ("Large", 88.0)] {
                        ui.selectable_value(&mut self.look.swatch, size, name);
                    }
                });
            }
            Shelf::Models => {
                ui.weak("Models");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.look.model_grid, false, "List");
                    ui.selectable_value(&mut self.look.model_grid, true, "Cards");
                });
            }
        }
        ui.separator();
        ui.weak("Floating windows");
        for (_, about, open) in self.window_switches() {
            ui.check(open, about.split(':').next().unwrap_or(about));
        }
        ui.separator();
        if ui.button("Put the arrangement back").on_hover_text("Sizes, folds and windows as they come").clicked() {
            self.look = Look::default();
            ui.close();
        }
    }

    /// The "Type a folder path" field, while open.
    fn folder_field(&mut self, ui: &mut egui::Ui) {
        let Some(mut text) = self.adding.take() else { return };
        let mut keep = true;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                keep &= !ui.small_button("✖").on_hover_text("Cancel").clicked();
                let add = ui.small_button("Add").clicked();
                let edit = ui.add(egui::TextEdit::singleline(&mut text).hint_text("/path/to/folder").desired_width(f32::INFINITY));
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (enter || add)
                    && let Some(path) = crate::places::normalize_place(&text)
                {
                    self.folder_picked(ui.ctx(), Some(path));
                    keep = false;
                }
            });
        });
        if keep {
            if crate::places::normalize_place(&text).is_none() && !text.trim().is_empty() {
                ui.small("not a folder");
            }
            self.adding = Some(text);
        }
    }

    /// The filters of a shelf: folded, their header says what they are set to.
    fn filters(&mut self, ui: &mut egui::Ui, shelf: Shelf) {
        let presets = crate::presets::all();
        let mut set: Vec<&str> = Vec::new();
        match shelf {
            Shelf::Textures => {
                if self.texture_filter != TextureFilter::All {
                    set.extend(TextureFilter::NAMES.iter().find(|n| n.0 == self.texture_filter).map(|n| n.1));
                }
                set.extend(self.venue.map(|v| v.preset().label));
                set.extend(self.purpose);
            }
            Shelf::Models => {
                if self.model_filter != ModelFilter::All {
                    set.extend(ModelFilter::NAMES.iter().find(|n| n.0 == self.model_filter).map(|n| n.1));
                }
                set.extend(self.category.and_then(|k| presets.categories.get(k)).map(|c| c.name.as_str()));
                set.extend([("Solid", self.traits.solid), ("Grouped", self.traits.grouped), ("Animated", self.traits.animated)].into_iter().filter(|t| t.1).map(|t| t.0));
            }
        }
        let tag = self.tag.clone();
        set.extend(tag.as_deref());
        let text = if set.is_empty() { "Filters".to_string() } else { format!("Filters · {}", set.join(" · ")) };
        let mut open = self.look.filters_open;
        kit::fold_row(ui, &mut open, text, |ui| {
            if !set.is_empty() && ui.small_button("Clear").clicked() {
                self.tag = None;
                match shelf {
                    Shelf::Textures => (self.texture_filter, self.venue, self.purpose) = Default::default(),
                    Shelf::Models => (self.model_filter, self.category, self.traits) = Default::default(),
                }
            }
        });
        self.look.filters_open = open;
        if !open {
            return;
        }
        // The user's own tags: what has one, whatever its kind.
        let tags = crate::names::tags();
        if !tags.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.weak("Tags");
                for tag in &tags {
                    if kit::chip(ui, self.tag.as_ref() == Some(tag), tag) {
                        self.tag = (self.tag.as_ref() != Some(tag)).then(|| tag.clone());
                    }
                }
            });
        }
        if self.tag.is_some() {
            return;
        }
        match shelf {
            Shelf::Textures => {
                let mut filter = Some(self.texture_filter);
                kit::chips(ui, &mut filter, TextureFilter::NAMES);
                self.texture_filter = filter.unwrap_or_default();
                if matches!(self.texture_filter, TextureFilter::All | TextureFilter::RoadSwatches) {
                    kit::chips(ui, &mut self.venue, VENUES.map(|v| (v, v.preset().label)));
                } else {
                    self.venue = None;
                }
                if self.texture_filter == TextureFilter::All {
                    kit::chips(ui, &mut self.purpose, PURPOSES.map(|p| (p, p)));
                } else {
                    self.purpose = None;
                }
            }
            Shelf::Models => {
                let mut filter = Some(self.model_filter);
                kit::chips(ui, &mut filter, ModelFilter::NAMES);
                self.model_filter = filter.unwrap_or_default();
                if self.model_filter == ModelFilter::All {
                    kit::chips(ui, &mut self.category, presets.categories.iter().enumerate().map(|(k, c)| (k, c.name.as_str())));
                    ui.horizontal_wrapped(|ui| {
                        for (on, name, about) in [
                            (&mut self.traits.solid, "Solid", "Models with solid collision geometry"),
                            (&mut self.traits.grouped, "Grouped", "Multi-part paired props"),
                            (&mut self.traits.animated, "Animated", "Moving or animated stage models"),
                        ] {
                            ui.toggle_value(on, egui::RichText::new(name).small()).on_hover_text(about);
                        }
                    });
                } else {
                    (self.category, self.traits) = Default::default();
                }
            }
        }
    }

    // ── Textures ────────────────────────────────────────────────────────

    /// The retail stages, and the swatches of the one picked.
    fn textures_body(&mut self, ui: &mut egui::Ui, needle: &str, desk: &mut Desk) {
        if self.tag.is_some() {
            self.tagged_list(ui, Shelf::Textures, needle, desk);
            return;
        }
        if self.texture_filter != TextureFilter::All {
            egui::ScrollArea::vertical().id_salt("texture_list").auto_shrink([false, false]).show(ui, |ui| self.textures_list(ui, needle, desk));
            return;
        }
        if self.look.stages_open && self.look.swatches_open {
            // Side by side where there is room, else one above the other.
            let (axis, least) = if ui.available_width() >= 440.0 { (Axis::Horizontal, [130.0, 200.0]) } else { (Axis::Vertical, [70.0, 90.0]) };
            self.look.stages_share = kit::split(
                ui,
                "stages_and_swatches",
                axis,
                self.look.stages_share,
                least,
                &mut (&mut *self, desk),
                |(library, desk), ui| library.stages_section(ui, needle, desk),
                |(library, desk), ui| library.swatches_section(ui, needle, desk),
            );
        } else {
            self.stages_section(ui, needle, desk);
            self.swatches_section(ui, needle, desk);
        }
    }

    /// The stage list (and the files of the person's own).
    fn stages_section(&mut self, ui: &mut egui::Ui, needle: &str, desk: &mut Desk) {
        kit::fold(ui, &mut self.look.stages_open, "Stages and files").on_hover_text("Fold or open the list");
        if !self.look.stages_open {
            return;
        }
        egui::ScrollArea::vertical().id_salt("texture_stages").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.5;
            for stage in self.stages_found(needle) {
                let row = egui::Button::selectable(self.texture_stage == stage, egui::RichText::new(stage_label(stage)).small()).truncate();
                if ui.add(row).clicked() {
                    self.texture_stage = stage;
                    self.look.swatches_open = true;
                }
            }
            ui.add_space(4.0);
            self.files(ui, Shelf::Textures, needle, false, desk);
        });
    }

    /// The retail stages the venue filter and the search leave. A search for
    /// something no stage is called looks among the textures: every stage
    /// stays.
    pub(super) fn stages_found(&self, needle: &str) -> Vec<u8> {
        let stages: Vec<u8> = gx_track::RETAIL_COURSE_SLOTS.iter().copied().filter(|&s| self.venue.is_none_or(|v| venue_for_slot(s) == v)).collect();
        let named: Vec<u8> = stages.iter().copied().filter(|&s| found_stage(needle, s)).collect();
        if named.is_empty() { stages } else { named }
    }

    /// The picked stage's textures; the stage can be changed here too, so
    /// the list beside it can stay folded.
    fn swatches_section(&mut self, ui: &mut egui::Ui, needle: &str, desk: &mut Desk) {
        // (The list was narrowed to other stages: the first of them then.)
        let stages = self.stages_found(needle);
        if !stages.contains(&self.texture_stage)
            && let Some(&first) = stages.first()
        {
            self.texture_stage = first;
        }
        let mut stage = self.texture_stage;
        ui.horizontal(|ui| {
            kit::fold(ui, &mut self.look.swatches_open, "Textures").on_hover_text("Fold or open the swatches");
            let width = ui.available_width() - 8.0;
            egui::ComboBox::from_id_salt("texture_stage").width(width.max(40.0)).truncate().selected_text(egui::RichText::new(stage_label(stage)).small()).height(400.0).show_ui(ui, |ui| {
                for &id in gx_track::RETAIL_COURSE_SLOTS {
                    ui.selectable_value(&mut stage, id, stage_label(id));
                }
            });
        });
        if stage != self.texture_stage {
            // (Picked here: the filters must not take it back.)
            self.texture_stage = stage;
            self.venue = None;
            self.look.swatches_open = true;
            if !found_stage(needle, stage) {
                self.search_textures.clear();
            }
        }
        if !self.look.swatches_open {
            return;
        }
        egui::ScrollArea::vertical().id_salt(("swatches", stage)).auto_shrink([false, false]).show(ui, |ui| {
            // (A search for the stage's own name shows all of it.)
            let needle = if found_stage(needle, stage) { "" } else { needle };
            self.swatches(ui, stage, needle, self.look.swatch, true, desk);
        });
    }

    /// Stage `stage`'s textures as a grid of swatches of `side`.
    pub(super) fn swatches(&mut self, ui: &mut egui::Ui, stage: u8, needle: &str, side: f32, named: bool, desk: &mut Desk) {
        if !self.iso.is_file() {
            no_iso(ui);
            return;
        }
        self.open_textures(stage);
        let tiles = match self.textures.get(&stage) {
            None => {
                ui.spinner();
                return;
            }
            Some(Err(error)) => {
                ui.colored_label(ERROR, error);
                return;
            }
            Some(Ok(tiles)) => tiles.clone(),
        };
        let names = tile_names(stage, &tiles);
        let shown: Vec<(&TextureTile, &String)> = tiles
            .iter()
            .zip(&names)
            .filter(|(t, _)| self.purpose.is_none_or(|p| t.purpose == p))
            .filter(|(t, _)| {
                let known = format!("{} {} {} #{}", t.purpose, t.used_by, crate::names::in_words(&t.used_by), t.index);
                found(needle, &known) || Dragged::Texture(TextureDrag::Retail { stage, texture: t.index }).has(needle)
            })
            .collect();
        if shown.is_empty() {
            ui.weak("No textures match the filters and the search.");
            return;
        }
        let pal = crate::theme::palette(ui.ctx());
        let size = egui::vec2(side, side + if named { 13.0 } else { 0.0 });
        kit::tiles(ui, shown.len(), size, |ui, k, rect| {
            let (tile, name) = shown[k];
            let texture = TextureDrag::Retail { stage, texture: tile.index };
            let (picked, armed) = (self.preview_texture.as_ref() == Some(&texture), desk.track.equipped_texture.as_ref() == Some(&texture));
            let item = Dragged::Texture(texture);
            let favorite = self.is_favorite(&item);
            let response = ui.interact(rect, ui.id().with(("swatch", stage, tile.index)), egui::Sense::click_and_drag());
            let frame = egui::Rect::from_min_size(rect.min, egui::Vec2::splat(side));
            let picture = kit::fit(frame.shrink(2.0), f32::from(tile.width) / f32::from(tile.height.max(1)));
            ui.painter().rect_filled(frame, 0.0, pal.widget);
            ui.painter().image(tile.handle.id(), picture, kit::WHOLE, egui::Color32::WHITE);
            let edge = if picked || armed {
                Some(pal.accent)
            } else if response.hovered() {
                Some(pal.text)
            } else {
                favorite.then_some(pal.amber.gamma_multiply(0.6))
            };
            if let Some(color) = edge {
                ui.painter().rect_stroke(frame, 0.0, egui::Stroke::new(if picked || armed { 2.0_f32 } else { 1.0_f32 }, color), egui::StrokeKind::Inside);
            }
            if favorite {
                ui.painter().text(frame.right_top() + egui::vec2(-2.0, 1.0), egui::Align2::RIGHT_TOP, "★", crate::theme::small(ui.painter().ctx()), pal.amber);
            }
            if named {
                let under = egui::Rect::from_min_max(egui::pos2(rect.left(), frame.bottom()), rect.max);
                ui.put(under, egui::Label::new(egui::RichText::new(name).small().color(pal.muted)).truncate().selectable(false).sense(egui::Sense::hover()));
            }
            let response = response.on_hover_text(format!("{name} (#{} {})\n{}\n{}×{} {}", tile.index, tile.used_by, tile.purpose, tile.width, tile.height, format_name(tile.format)));
            self.item_response(&response, &item, desk);
        });
    }

    /// The Textures lists that are not one stage's swatches.
    fn textures_list(&mut self, ui: &mut egui::Ui, needle: &str, desk: &mut Desk) {
        let (textures, empty): (Vec<TextureDrag>, _) = match self.texture_filter {
            TextureFilter::All => return,
            TextureFilter::RoadSwatches => {
                self.road_swatches(ui, needle, desk);
                return;
            }
            TextureFilter::Custom => {
                self.files(ui, Shelf::Textures, needle, true, desk);
                return;
            }
            TextureFilter::TrackPalette => (desk.track.used_textures.clone(), "This track uses no textures of its own yet."),
            TextureFilter::Recent => (self.recent_textures.clone(), "Textures you use are kept here."),
            TextureFilter::Favorites => {
                let all = self.favorites[1].iter().filter_map(|key| Dragged::from_key(Shelf::Textures, key));
                (all.filter_map(|item| if let Dragged::Texture(t) = item { Some(t) } else { None }).collect(), "No favorites yet: right-click a texture, or ★ in the preview.")
            }
        };
        self.plain_list(ui, textures.into_iter().map(Dragged::Texture).collect(), empty, needle, desk);
    }

    /// What has `tag`. A names file may come from someone else, so of files
    /// only the track's own and those in the user's places are listed: a
    /// path to anything else must not be a click away from being copied in.
    pub(super) fn tagged_items(&self, shelf: Shelf, tag: &str) -> Vec<Dragged> {
        crate::names::tagged(tag)
            .iter()
            // (A texture's name is a number; no model's is.)
            .filter(|key| !key.starts_with("retail:") || key.rsplit(':').next().is_some_and(|name| name.parse::<u16>().is_ok()) == (shelf == Shelf::Textures))
            .filter_map(|key| Dragged::from_key(shelf, key))
            .filter(|item| match item {
                Dragged::Model(Asset::Glb(path)) => self.own_file(Path::new(path)).is_ok(),
                Dragged::Texture(TextureDrag::Png(path)) => self.own_file(path).is_ok(),
                _ => true,
            })
            .collect()
    }

    /// What has the tag picked in the filters.
    fn tagged_list(&mut self, ui: &mut egui::Ui, shelf: Shelf, needle: &str, desk: &mut Desk) {
        let items = self.tag.as_deref().map(|tag| self.tagged_items(shelf, tag)).unwrap_or_default();
        egui::ScrollArea::vertical().id_salt(("tagged", shelf == Shelf::Models)).auto_shrink([false, false]).show(ui, |ui| {
            self.plain_list(ui, items, if shelf == Shelf::Models { "No model has this tag." } else { "No texture has this tag." }, needle, desk);
        });
    }

    /// Rows for `items`, or `empty` where there are none.
    fn plain_list(&mut self, ui: &mut egui::Ui, items: Vec<Dragged>, empty: &str, needle: &str, desk: &mut Desk) {
        if items.is_empty() {
            ui.weak(empty);
            return;
        }
        for item in items.iter().filter(|item| item.has(needle)) {
            let picture = match item {
                Dragged::Texture(TextureDrag::Retail { stage, texture }) => self.tile(*stage, *texture).and_then(Result::ok).map(|t| t.handle),
                Dragged::Texture(TextureDrag::Png(path)) => self.png(path).and_then(Result::ok).map(|p| p.handle),
                Dragged::Model(_) => None,
            };
            self.row(ui, item, item.label().into(), item.hint(), picture, desk);
        }
    }

    /// Every course's own road and rail, put on the track with one click.
    fn road_swatches(&mut self, ui: &mut egui::Ui, needle: &str, desk: &mut Desk) {
        if !self.iso.is_file() {
            no_iso(ui);
            return;
        }
        self.start_road_swatches();
        if self.swatches_pending > 0 {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.small(format!("reading the courses… {} left", self.swatches_pending));
            });
        }
        let stages = self.stages_found(needle);
        let pal = crate::theme::palette(ui.ctx());
        // As many cards in a row as fit, sharing its width.
        let width = ui.available_width();
        let columns = ((width / 170.0).floor()).max(1.0);
        let size = egui::vec2((width - 4.0 * (columns - 1.0)) / columns - 0.5, 84.0);
        kit::tiles(ui, stages.len(), size, |ui, k, rect| {
            let stage = stages[k];
            let swatch = self.road_swatches.get(&stage).cloned();
            let (road, rail) = swatch.map_or((None, None), |s| (s.road, s.barrier));
            ui.painter().rect(rect, egui::CornerRadius::same(pal.radius), pal.panel, egui::Stroke::new(1.0_f32, pal.border), egui::StrokeKind::Inside);
            kit::bounded(ui, ("road_card", stage), rect.shrink(6.0), |ui| {
                ui.horizontal(|ui| {
                    for (picture, width) in [(&road, 44.0), (&rail, 20.0)] {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 44.0), egui::Sense::hover());
                        match picture {
                            Some((_, handle)) => ui.painter().image(handle.id(), rect, kit::WHOLE, egui::Color32::WHITE),
                            None => ui.painter().rect_filled(rect, 0.0, pal.widget),
                        };
                    }
                    ui.add(egui::Label::new(egui::RichText::new(stage_label(stage)).small().strong()).wrap());
                });
                ui.horizontal(|ui| {
                    let button = |ui: &mut egui::Ui, on: bool, name: &str, about: &str| ui.add_enabled(on, egui::Button::new(egui::RichText::new(name).small()).small()).on_hover_text(about).clicked();
                    let texture = |of: &Option<(u16, egui::TextureHandle)>| of.as_ref().map(|t| TextureDrag::Retail { stage, texture: t.0 });
                    let mut action = None;
                    if button(ui, road.is_some(), "Road", "Use this course's road texture") {
                        action = texture(&road).map(LibraryAction::ApplyRoadTexture);
                    }
                    if button(ui, rail.is_some(), "Rail", "Use this course's barrier texture") {
                        action = texture(&rail).map(LibraryAction::ApplyBarrierTexture);
                    }
                    if button(ui, true, "Look", "Make the marked stretch (or the whole lap) look like this course: its whole road, every layer, with its glow and moving textures") {
                        action = Some(LibraryAction::ApplyFullRoadDesign(stage));
                    }
                    if let Some(LibraryAction::ApplyRoadTexture(t) | LibraryAction::ApplyBarrierTexture(t)) = &action {
                        self.note_recent(&Dragged::Texture(t.clone()));
                    }
                    if action.is_some() {
                        desk.out.action = action;
                    }
                });
            });
        });
    }

    // ── Models ──────────────────────────────────────────────────────────

    fn models_body(&mut self, ui: &mut egui::Ui, needle: &str, desk: &mut Desk) {
        kit::fold(ui, &mut self.look.models_open, "Models").on_hover_text("Fold or open the list");
        if !self.look.models_open {
            return;
        }
        if self.tag.is_some() {
            self.tagged_list(ui, Shelf::Models, needle, desk);
            return;
        }
        egui::ScrollArea::vertical().id_salt("model_list").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.5;
            self.models_list(ui, needle, desk);
        });
    }

    fn models_list(&mut self, ui: &mut egui::Ui, needle: &str, desk: &mut Desk) {
        let (models, empty): (Vec<Dragged>, _) = match self.model_filter {
            ModelFilter::All => {
                self.files(ui, Shelf::Models, needle, true, desk);
                egui::CollapsingHeader::new(section("Retail")).id_salt("place_retail").default_open(true).show(ui, |ui| self.retail_models(ui, needle, desk));
                return;
            }
            ModelFilter::Custom => {
                self.files(ui, Shelf::Models, needle, true, desk);
                return;
            }
            ModelFilter::VenueBg => {
                self.venue_models(ui, needle, desk);
                return;
            }
            ModelFilter::Placed => (desk.track.placed_models.iter().cloned().map(Dragged::Model).collect(), "Nothing is placed in this track yet."),
            ModelFilter::Recent => (self.recent_models.iter().cloned().map(Dragged::Model).collect(), "Models you use are kept here."),
            ModelFilter::Favorites => {
                (self.favorites[0].iter().filter_map(|key| Dragged::from_key(Shelf::Models, key)).collect(), "No favorites yet: right-click a model, or ★ in the preview.")
            }
        };
        self.plain_list(ui, models, empty, needle, desk);
    }

    fn retail_models(&mut self, ui: &mut egui::Ui, needle: &str, desk: &mut Desk) {
        if !self.iso.is_file() {
            no_iso(ui);
            return;
        }
        if self.category.is_some() || !needle.is_empty() || self.traits.any() {
            self.sweep_names();
            let key = (self.category, needle.to_string(), self.traits, self.names_pending, crate::names::revision());
            let matches = match &self.matched {
                Some((known, matches)) if *known == key => matches.clone(),
                _ => {
                    let traits = self.traits;
                    let matches = Arc::new(self.matches_filtered(self.category, needle, |m| traits.allow(m)));
                    self.matched = Some((key, matches.clone()));
                    matches
                }
            };
            let more = if matches.len() >= MAX_MATCHES { "+" } else { "" };
            ui.label(section(format!("Matches · {}{more}", matches.len())));
            if !self.names_complete() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.small(format!("reading stage names… {} left", self.names_pending));
                });
            }
            self.catalog_items(ui, &matches.iter().map(|(stage, m)| (*stage, m)).collect::<Vec<_>>(), true, desk);
            return;
        }
        for &stage in gx_track::RETAIL_COURSE_SLOTS {
            egui::CollapsingHeader::new(stage_label(stage)).id_salt(("retail_stage", stage)).show(ui, |ui| self.stage_models(ui, stage, needle, desk));
        }
    }

    /// One stage's models, those of a kind together.
    pub(super) fn stage_models(&mut self, ui: &mut egui::Ui, stage: u8, needle: &str, desk: &mut Desk) {
        self.open_stage(stage);
        if let Some(error) = self.stage_errors.get(&stage) {
            ui.colored_label(ERROR, error);
            return;
        }
        let Some(files) = self.stage_files(stage) else {
            ui.spinner();
            return;
        };
        let models: Vec<(u8, &CatalogModel)> = files.1.iter().filter(|m| Dragged::Model(Asset::Retail { stage, model: m.name.clone() }).has(needle)).map(|m| (stage, m)).collect();
        if models.len() <= 8 {
            self.catalog_items(ui, &models, false, desk);
            return;
        }
        let presets = crate::presets::all();
        let categories = &presets.categories;
        let other = |m: &CatalogModel| !categories.iter().any(|c| c.matches(&m.name));
        let folders = categories
            .iter()
            .map(|c| (c.name.as_str(), models.iter().copied().filter(|(_, m)| c.matches(&m.name)).collect::<Vec<_>>()))
            .chain([("Other", models.iter().copied().filter(|(_, m)| other(m)).collect())]);
        for (name, items) in folders.filter(|(_, items)| !items.is_empty()) {
            egui::CollapsingHeader::new(format!("📁 {name} ({})", items.len()))
                .id_salt(("retail_stage_sub", stage, name))
                .show(ui, |ui| self.catalog_items(ui, &items, false, desk));
        }
    }

    /// Retail models as rows, or as cards.
    fn catalog_items(&mut self, ui: &mut egui::Ui, items: &[(u8, &CatalogModel)], show_stage: bool, desk: &mut Desk) {
        /// What is worth knowing of a model at a glance, and on a closer look.
        fn describe(m: &CatalogModel) -> (String, String) {
            let (mut badges, mut hint) = (m.badge_summary(), format!("{}\n{}", m.name, m.detail_hint()));
            if let Some(hit) = gx_track::name_rules::inspect_model_name(&m.name, gx_track::atmosphere::Venue::SlotDefault) {
                badges = format!("{badges} [{}]", hit.rule.category.badge()).trim_start().to_string();
                hint = format!("{hint}\n⚡ Engine hook: {}", hit.rule.detail);
            }
            (badges, hint)
        }
        let title = |stage: u8, m: &CatalogModel| Asset::Retail { stage, model: m.name.clone() }.title();
        let weak = ui.visuals().weak_text_color();
        let font = egui::TextStyle::Button.resolve(ui.style());
        let colour = ui.visuals().widgets.inactive.fg_stroke.color;
        let size = |m: &CatalogModel| format!("{:.0}×{:.0}×{:.0}", m.size[0], m.size[1], m.size[2]);
        if self.look.model_grid {
            let columns = (ui.available_width() / 150.0).floor().max(1.0);
            let card = egui::vec2((ui.available_width() - 4.0 * (columns - 1.0)) / columns - 0.5, 36.0);
            kit::tiles(ui, items.len(), card, |ui, k, rect| {
                let (stage, m) = items[k];
                let item = Dragged::Model(Asset::Retail { stage, model: m.name.clone() });
                let (badges, hint) = describe(m);
                let under = if badges.is_empty() { size(m) } else { badges };
                let button = egui::Button::selectable(self.shows(&item, desk), egui::RichText::new(format!("{}\n{under}", title(stage, m))).small()).truncate().sense(egui::Sense::click_and_drag());
                let response = ui.put(rect, button.min_size(rect.size())).on_hover_text(hint);
                self.item_response(&response, &item, desk);
            });
            return;
        }
        for &(stage, m) in items {
            let (badges, hint) = describe(m);
            let tail = if show_stage { stage_label(stage) } else { size(m) };
            // Its name, then what is worth knowing, fainter.
            let mut label = egui::text::LayoutJob::default();
            label.append(&title(stage, m), 0.0, egui::TextFormat::simple(font.clone(), colour));
            label.append(&if badges.is_empty() { tail } else { format!("{badges} · {tail}") }, 8.0, egui::TextFormat::simple(font.clone(), weak));
            self.row(ui, &Dragged::Model(Asset::Retail { stage, model: m.name.clone() }), label.into(), hint, None, desk);
        }
    }

    /// The venues' backdrops and living creatures (`bg/` on the disc).
    fn venue_models(&mut self, ui: &mut egui::Ui, needle: &str, desk: &mut Desk) {
        if !self.iso.is_file() {
            no_iso(ui);
            return;
        }
        for venue in VENUES {
            let preset = venue.preset();
            let stem = preset.bg_archive;
            egui::CollapsingHeader::new(format!("{} ({stem})", preset.label)).id_salt(("bg_archive", stem)).default_open(stem == "bg_san" || stem == "bg_big").show(ui, |ui| {
                self.open_bg_archive(stem);
                let list = match self.bg_archives.get(stem) {
                    None => {
                        ui.spinner();
                        return;
                    }
                    Some(Err(error)) => {
                        ui.colored_label(ERROR, error);
                        return;
                    }
                    Some(Ok((_, list))) => list.clone(),
                };
                let mut any = false;
                for (name, skinned) in list.iter().filter(|(name, _)| found(needle, name)) {
                    any = true;
                    if !skinned {
                        let item = Dragged::Model(Asset::Retail { stage: preset.representative_slot, model: name.clone() });
                        self.row(ui, &item, crate::names::in_words(name).into(), format!("{name}, from {stem}: place it like any other model"), None, desk);
                        continue;
                    }
                    let creature = ["FISH", "BIRD", "WORM", "CREATURE"].iter().any(|word| found(word, name));
                    let tag = if creature { " [Creature]" } else { " [Skinned]" };
                    let shown = self.preview.as_ref().is_some_and(|a| matches!(a, Asset::Retail { stage: 0, model } if model.strip_prefix(stem).and_then(|m| m.strip_prefix('/')) == Some(name)));
                    // (To look at only: a skeleton moves these.)
                    let button = egui::Button::selectable(shown, egui::RichText::new(format!("{name}{tag}")).small()).truncate();
                    if ui.add(button).on_hover_text("Click to look at it in the preview. The game moves it with a skeleton, so it cannot be placed").clicked() {
                        self.select(&Dragged::Model(Asset::Retail { stage: 0, model: format!("{stem}/{name}") }));
                    }
                }
                if !any {
                    ui.weak("No matches.");
                }
            });
        }
    }

    // ── Files and rows ──────────────────────────────────────────────────

    /// The track's folder and the person's own, as trees.
    fn files(&mut self, ui: &mut egui::Ui, shelf: Shelf, needle: &str, open: bool, desk: &mut Desk) {
        let root = self.root.clone();
        egui::CollapsingHeader::new(section("Track folder"))
            .id_salt(("place_track", shelf == Shelf::Models))
            .default_open(open)
            .show(ui, |ui| self.folder(ui, &root, shelf, needle, desk));
        let mut remove = None;
        for place in places(ui.ctx()) {
            let name = place.file_name().map_or_else(|| place.display().to_string(), |n| n.to_string_lossy().into_owned());
            let header = egui::CollapsingHeader::new(section(format!("📂 {name}")))
                .id_salt(("place", &place))
                .show(ui, |ui| self.folder(ui, &place, shelf, needle, desk));
            header.header_response.on_hover_text(format!("{}\n(right-click to take it off the list)", place.display())).context_menu(|ui| {
                if ui.button("Remove from the library").on_hover_text("The folder itself stays as it is").clicked() {
                    remove = Some(place.clone());
                    ui.close();
                }
            });
        }
        if let Some(place) = remove {
            let list: Vec<PathBuf> = places(ui.ctx()).into_iter().filter(|p| *p != place).collect();
            set_places(ui.ctx(), &list);
        }
    }

    /// A folder's rows (subfolders expand in place).
    fn folder(&mut self, ui: &mut egui::Ui, path: &Path, shelf: Shelf, needle: &str, desk: &mut Desk) {
        let (entries, more) = match self.dir(path) {
            None => {
                ui.spinner();
                return;
            }
            Some(Err(error)) => {
                ui.colored_label(ERROR, error);
                return;
            }
            Some(Ok(listing)) => listing.clone(),
        };
        let wanted = match shelf {
            Shelf::Models => EntryKind::Glb,
            Shelf::Textures => EntryKind::Png,
        };
        let presets = crate::presets::all();
        let category = self.category.and_then(|k| presets.categories.get(k)).filter(|_| shelf == Shelf::Models);
        // (A track's own working folders hold nothing to place.)
        let working = |e: &Entry| e.kind == EntryKind::Dir && path == self.root && ["builds", "template", "traces"].contains(&e.name.as_str());
        let entries: Vec<_> = entries.into_iter().filter(|e| !working(e)).collect();
        if !entries.iter().any(|e| e.kind == EntryKind::Dir || e.kind == wanted) {
            ui.weak(if shelf == Shelf::Models { "no .glb models here" } else { "no .png textures here" });
        }
        for entry in entries {
            if entry.kind == EntryKind::Dir {
                egui::CollapsingHeader::new(format!("📁 {}", entry.name))
                    .id_salt(("place_dir", &entry.path))
                    .default_open(entry.name == "textures" || entry.name == "models")
                    .show(ui, |ui| self.folder(ui, &entry.path, shelf, needle, desk));
                continue;
            }
            if entry.kind != wanted || category.is_some_and(|c| !c.matches(&entry.name)) {
                continue;
            }
            // (A name or a tag of the user's finds a file too.)
            let named = |item: &Dragged| {
                let given = crate::names::card(&item.key()).name;
                if given.is_empty() { entry.name.clone() } else { given }
            };
            if entry.kind == EntryKind::Png {
                let item = Dragged::Texture(TextureDrag::Png(entry.path.clone()));
                if !item.has(needle) {
                    continue;
                }
                let visible = ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), 22.0)));
                let picture = if visible { self.thumb(&entry).and_then(|t| t.as_ref().ok()).cloned() } else { None };
                let hint = format!("{}\ndrag it onto the road, or click for the preview", entry.name);
                self.row(ui, &item, named(&item).into(), hint, picture, desk);
            } else {
                let inside = entry.path.strip_prefix(&self.root).map(|p| p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
                let asset = Asset::Glb(inside.unwrap_or_else(|_| entry.path.display().to_string()));
                let item = Dragged::Model(asset.clone());
                if !item.has(needle) {
                    continue;
                }
                let hint = match self.failed(&asset) {
                    Some(error) => format!("{}\n⚠ {error}", entry.name),
                    None => format!("{}\ndrag it into the 3D view, or click for the preview", entry.name),
                };
                self.row(ui, &item, named(&item).into(), hint, None, desk);
            }
        }
        if more > 0 {
            ui.weak(format!("… {more} more"));
        }
    }

    /// Whether `item` is what a preview shows or a brush holds.
    fn shows(&self, item: &Dragged, desk: &Desk) -> bool {
        match item {
            Dragged::Model(a) => self.preview.as_ref() == Some(a) || desk.track.equipped_model.as_ref() == Some(a),
            Dragged::Texture(t) => self.preview_texture.as_ref() == Some(t) || desk.track.equipped_texture.as_ref() == Some(t),
        }
    }

    /// One row of a list: an optional picture, then the label.
    fn row(&mut self, ui: &mut egui::Ui, item: &Dragged, label: egui::WidgetText, hint: String, picture: Option<egui::TextureHandle>, desk: &mut Desk) {
        let star = self.is_favorite(item);
        let button = egui::Button::selectable(self.shows(item, desk), label).truncate().sense(egui::Sense::click_and_drag());
        let response = ui
            .horizontal(|ui| {
                if let Some(picture) = &picture {
                    ui.add(egui::Image::new(picture).fit_to_exact_size(egui::vec2(18.0, 18.0)));
                }
                if star {
                    ui.colored_label(crate::theme::palette(ui.ctx()).amber, "★");
                }
                ui.add(button)
            })
            .inner
            .on_hover_text(hint);
        self.item_response(&response, item, desk);
    }
}
