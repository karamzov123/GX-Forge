//! The sky round the track: its picker, its layers and its fog, and drawing
//! it in the 3D view.

use crate::kit::Choices as _;
use super::{TrackDialogResult, TrackTab};
use crate::kit;
use eframe::egui;
use gx_track::atmosphere::{VENUES, Venue, VenueAtmosphere, venue_for_slot};
use gx_track::layout::Adjust;
use gx_track::sky::{LayerKind, Made, SkyLayer};
use std::collections::HashMap;

/// The course's own sky or a venue's, each with its picture; true when one
/// was clicked.
fn sky_picker(ui: &mut egui::Ui, venue: &mut Venue, changed: bool, slot: u8, pictures: &HashMap<Venue, egui::TextureHandle>) -> bool {
    let choices: Vec<Venue> = std::iter::once(Venue::SlotDefault).chain(VENUES).collect();
    // As many in a row as fit, sharing its width.
    let width = ui.available_width();
    let columns = (width / 128.0).floor().clamp(1.0, 6.0);
    let size = egui::vec2((width - 4.0 * (columns - 1.0)) / columns - 0.5, 66.0);
    let pal = crate::theme::palette(ui.ctx());
    let mut clicked = false;
    kit::tiles(ui, choices.len(), size, |ui, k, rect| {
        let choice = choices[k];
        let shown = choice.resolve_for_slot(slot);
        let preset = shown.preset();
        let (name, why) = match choice {
            Venue::SlotDefault => ("Course's own", format!("The sky of the course this track replaces ({})", preset.label)),
            _ => (preset.label, format!("{}'s sky, ground and skyline", preset.label)),
        };
        let (name, why) = if changed && *venue == choice { (format!("{name} (changed)"), format!("{why}. Click for it as it was")) } else { (name.to_owned(), why) };
        let response = ui.put(rect, egui::Button::new("").selected(*venue == choice)).on_hover_text(why);
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, *venue == choice, &name));
        let inside = rect.shrink(3.0);
        let painter = ui.painter().with_clip_rect(inside);
        if let Some(picture) = pictures.get(&shown) {
            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            painter.image(picture.id(), kit::cover(inside, picture.aspect_ratio()), uv, egui::Color32::WHITE);
        } else {
            let (zenith, horizon) = inside.split_top_bottom_at_fraction(0.5);
            for (part, [r, g, b]) in [(zenith, preset.sky_zenith), (horizon, preset.sky_horizon)] {
                painter.rect_filled(part, 0.0, egui::Color32::from_rgb(r, g, b));
            }
        }
        let strip = egui::Rect::from_min_max(egui::pos2(inside.left(), inside.bottom() - 16.0), inside.max);
        painter.rect_filled(strip, 0.0, egui::Color32::from_black_alpha(170));
        painter.text(strip.left_center() + egui::vec2(4.0, 0.0), egui::Align2::LEFT_CENTER, name, crate::theme::small(painter.ctx()), egui::Color32::WHITE);
        if *venue == choice || response.hovered() {
            let colour = if *venue == choice { pal.accent } else { pal.border };
            ui.painter().rect_stroke(rect, 2.0, egui::Stroke::new(2.0_f32, colour), egui::StrokeKind::Inside);
        }
        if response.clicked() {
            *venue = choice;
            clicked = true;
        }
    });
    clicked
}

/// What a layer is, in a word.
fn what(layer: &SkyLayer) -> &'static str {
    match &layer.made {
        None => layer.kind.label(),
        Some(Made::Picture(_)) => "Picture",
        Some(Made::Gradient { .. }) => "Colours",
        Some(Made::Model(_)) => "Model",
    }
}

/// What the list calls each layer: what it is, numbered when there are more.
fn layer_names(layers: &[SkyLayer]) -> Vec<String> {
    let nth = |k: usize| layers[..=k].iter().filter(|l| what(l) == what(&layers[k])).count();
    let many = |k: usize| layers.iter().filter(|l| what(l) == what(&layers[k])).count() > 1;
    (0..layers.len()).map(|k| if many(k) { format!("{} {}", what(&layers[k]), nth(k)) } else { what(&layers[k]).to_owned() }).collect()
}

/// Put `layer` in the sky a track has in `slot`. One's own that is all round
/// takes the place of what was all round.
pub(super) fn add_layer(atmosphere: &mut VenueAtmosphere, slot: u8, layer: SkyLayer) {
    let mut layers = atmosphere.layers(slot);
    if layer.made.is_some() && layer.kind == LayerKind::Dome {
        // (Mute City's whole sky is its clouds: they would lie over it.)
        layers.retain(|l| !matches!(l.kind, LayerKind::Dome | LayerKind::Clouds));
        layers.insert(0, layer);
    } else {
        layers.push(layer);
    }
    atmosphere.set_layers(Some(layers));
}

/// A layer of the `.glb` `file` of the track in `root`. One that is small is
/// an object of its own (a moon, an island): it is made large, and goes up
/// into the sky ahead. A large one is drawn round the track already.
fn model_layer(root: &std::path::Path, file: String) -> Result<SkyLayer, String> {
    let bytes = gx_project::read_own(root, &file, gx_formats::glb::MAX_GLB_BYTES as u64, "sky model").map_err(|e| e.to_string())?;
    let mesh = gx_formats::glb::parse_glb(&bytes).map_err(|e| format!("{file}: {e}"))?;
    let reach = mesh.vertices.iter().map(|v| v[0].hypot(v[1]).hypot(v[2])).fold(0.0, f32::max);
    let layer = SkyLayer::own(LayerKind::Skyline, Made::Model(file));
    Ok(if reach > 0.0 && reach < 1000.0 {
        let size = 2000.0 / reach;
        let scale = if size >= 10.0 { size.round() } else { (size * 100.0).round() / 100.0 };
        SkyLayer { kind: LayerKind::Sun, scale, offset: [0.0, 5000.0, -14_000.0], ..layer }
    } else {
        layer
    })
}

/// "8, 9 and 13": the slots that run the code drawing `venue`'s sky.
fn coded_slots(venue: Venue) -> String {
    let slots: Vec<String> = gx_track::RETAIL_COURSE_SLOTS.iter().filter(|&&s| venue_for_slot(s) == venue).map(u8::to_string).collect();
    match slots.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => "none".into(),
    }
}

impl TrackTab {
    /// The sky's models round the track, where the build puts them.
    pub(super) fn paint_sky(&mut self, painter: &egui::Painter, rect: egui::Rect) {
        let atmosphere = &self.doc.layout.atmosphere;
        if self.sky_is_the_courses() {
            return;
        }
        let layers = atmosphere.layers(self.sky_slot());
        self.sky.update(painter.ctx(), &self.retail_iso, self.workspace.root(), &layers);
        let points: Vec<[f32; 3]> = self.preview.track.as_ref().map(|t| t.1.iter().map(|s| s.centre).collect()).unwrap_or_default();
        let fog = self.live_atmosphere();
        let atmosphere = &self.doc.layout.atmosphere;
        self.sky.paint(painter, rect, &self.camera, &layers, &points, self.doc.layout.course.is_none() && gx_project::sky::is_the_slots_own(atmosphere, self.slot), fog, self.view3d.texture_clock);
    }

    /// The course whose sky the track has unless another is picked: the one
    /// it is made from, or the one it replaces.
    pub(super) fn sky_slot(&self) -> u8 {
        self.doc.layout.course.as_ref().map_or(self.slot, |course| course.stage)
    }

    /// Whether the sky is among the models of the course the track is made
    /// from (`course_ui` draws them all).
    fn sky_is_the_courses(&self) -> bool {
        self.doc.layout.course.is_some() && !gx_project::course::picks_a_sky(&self.doc.layout.atmosphere, self.sky_slot())
    }

    /// Whether nothing is behind the sky's models, as in the game. Until they
    /// are read, without a disc, and where the game's own code draws clouds,
    /// the venue's colours stand for what is not seen here.
    pub(super) fn sky_is_black_behind(&self) -> bool {
        let atmosphere = &self.doc.layout.atmosphere;
        if self.sky_is_the_courses() {
            return self.course.shows();
        }
        let venue = atmosphere.venue.resolve_for_slot(self.sky_slot());
        let coded = venue.sky_is_coded() && venue_for_slot(self.slot) == venue;
        !coded && self.sky.shows(&atmosphere.layers(self.sky_slot()))
    }

    /// The sky in the course settings: what it is, and the way to its panel.
    pub(super) fn sky_summary(&mut self, ui: &mut egui::Ui) {
        let atmosphere = &self.doc.layout.atmosphere;
        let fog = self.doc.layout.studio.fog_curves.sample(0.0).is_some() || atmosphere.fog_enabled;
        let own = if atmosphere.has_own_layers() { ", changed" } else { "" };
        let text = format!("{}{own} · {}", atmosphere.resolve(self.sky_slot()).venue.label(), if fog { "fog" } else { "no fog" });
        super::fields(ui, "sky_summary", |ui| {
            ui.label("Sky");
            kit::cell(ui, |ui| {
                ui.add(egui::Label::new(text).truncate());
            });
            ui.end_row();
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Sky & surroundings…").on_hover_text("Pick a sky, change its layers, set the fog").clicked() {
                self.set_studio(Some(super::studio::Section::World));
            }
            ui.check(&mut self.view3d.show_skybox, "Show").on_hover_text("Draw the sky and the fog in the 3D view");
        });
    }

    /// Put the camera on the road, where a racer sees the sky from.
    fn see_sky(&mut self) {
        let at = self.timeline.cursor.unwrap_or(0.0);
        if let Some(camera) = self.samples().and_then(|track| super::view3d::sky_camera(&track.1, at, self.camera.fov_y)) {
            self.sky.came_from.get_or_insert(self.camera);
            self.camera = camera;
            self.free_camera = true;
            self.view3d.play = None;
        }
    }

    /// Buttons that put a layer of one's own in the sky; true when one was
    /// pressed.
    fn own_layer_buttons(&mut self, ui: &mut egui::Ui, atmo: &mut VenueAtmosphere, slot: u8) -> bool {
        let mut pressed = false;
        if ui.button("Colours").on_hover_text("A sky of three colours: straight up, at the horizon and below").clicked() {
            add_layer(atmo, slot, SkyLayer::own(LayerKind::Dome, Made::DUSK));
            pressed = true;
        }
        let root = self.workspace.root().to_path_buf();
        if ui.button("Picture…").on_hover_text("A .png all the way round. A 360° panorama is twice as wide as high; a wider one is a band along the horizon").clicked() {
            let root = root.clone();
            self.ask_for_file(move || {
                let picked = rfd::FileDialog::new().set_title("Choose a picture for the sky").add_filter("PNG images", &["png"]).pick_file()?;
                Some(TrackDialogResult::SkyLayer(crate::places::copy_in(&root, &picked).map(|file| SkyLayer::own(LayerKind::Dome, Made::Picture(file)))))
            });
            pressed = true;
        }
        if ui.button("Model…").on_hover_text("A .glb: a skyline, a moon, a planet, an island").clicked() {
            self.ask_for_file(move || {
                let picked = rfd::FileDialog::new().set_title("Choose a model for the sky").add_filter("glTF Binary", &["glb"]).pick_file()?;
                Some(TrackDialogResult::SkyLayer(crate::places::copy_in(&root, &picked).and_then(|file| model_layer(&root, file))))
            });
            pressed = true;
        }
        pressed
    }

    /// The sky, its layers and the distance fog, for the Studio's cards.
    pub(super) fn sky_cards(&mut self, ui: &mut egui::Ui, atmo: &mut VenueAtmosphere) {
        // (A track from a course has that course's sky, whatever slot it is in.)
        let slot = self.sky_slot();
        let disc = self.retail_iso.is_file();
        kit::card(ui, "Sky", "What is round your track, in the 3D view and in the race.", |ui| {
            let pictures = self.sky.pictures(ui.ctx(), &self.retail_iso);
            let changed = atmo.has_own_layers();
            if sky_picker(ui, &mut atmo.venue, changed, slot, pictures) {
                // Another sky comes as it is.
                atmo.set_layers(None);
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let seen = self.sky.came_from.is_some();
                if ui.button("See it from the road").on_hover_text("Look along the road, as a racer does; at the timeline's cursor").clicked() {
                    self.see_sky();
                }
                if seen
                    && ui.button("Back").on_hover_text("To where the view was before").clicked()
                    && let Some(camera) = self.sky.came_from.take()
                {
                    self.camera = camera;
                    self.view3d.play = None;
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Your own");
                self.own_layer_buttons(ui, atmo, slot);
                if let Some(name) = crate::presets::save_button(ui, "Save sky…", "Keep this sky alone as a mood, with your own files in it") {
                    match crate::presets::Mood::of_sky(&name, &self.doc.layout, slot, self.workspace.root()) {
                        Ok(mood) => self.keep_preset(crate::presets::Preset::Mood(mood)),
                        Err(error) => self.fail(format!("Not saved: {error}")),
                    }
                }
            });
            if !disc {
                ui.label("The skies are read from your game disc: choose it in Settings to see and build them.");
            }
            let venue = atmo.venue.resolve_for_slot(slot);
            if venue.sky_is_coded() && venue_for_slot(self.slot) != venue {
                ui.label(format!("{}'s storm clouds are drawn by the game itself, in slots {} only. Elsewhere this sky has its ground, under black.", venue.label(), coded_slots(venue)));
            }
        });
        kit::card(ui, "Layers", "What the sky is made of. Take from any course.", |ui| {
            let before = atmo.layers(slot);
            let mut layers = before.clone();
            let mut remove = None;
            if layers.is_empty() {
                ui.weak("Nothing: black all round.");
            }
            for (k, (layer, name)) in layers.iter_mut().zip(layer_names(&before)).enumerate() {
                // (By what it is: another sky's layer is not open because this one was.)
                ui.push_id((k, &before[k].model, before[k].course, what(&before[k])), |ui| {
                    let gradient = matches!(layer.made, Some(Made::Gradient { .. }));
                    let model = matches!(layer.made, Some(Made::Model(_)));
                    let id = ui.id().with("recolour");
                    let mut open = !gradient && ui.data(|d| d.get_temp(id).unwrap_or(false));
                    // What it is, and to the right what is done with all of it.
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("×").on_hover_text("Take this layer away").clicked() {
                                remove = Some(k);
                            }
                            // (Three colours are changed where they are.)
                            if !gradient {
                                let text = if layer.adjust.is_some() { "Recolour •" } else { "Recolour" };
                                if ui.selectable_label(open, text).on_hover_text("Hue, tint, brightness and more, for this layer").clicked() {
                                    open = !open;
                                    ui.data_mut(|d| d.insert_temp(id, open));
                                }
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                let mut shown = !layer.hidden;
                                let about = match layer.retail_course() {
                                    Some(course) => format!("{} from {}", layer.model, super::slot_label(course)),
                                    None => layer.name().to_owned(),
                                };
                                ui.check(&mut shown, &name).on_hover_text(format!("Show or hide it\n{about}"));
                                layer.hidden = !shown;
                                if let Some(file) = layer.made.as_ref().and_then(Made::file) {
                                    let file = file.rsplit(['/', '\\']).next().unwrap_or(file).to_owned();
                                    ui.add(egui::Label::new(egui::RichText::new(file).weak()).truncate());
                                }
                            });
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(20.0);
                        if let Some(Made::Gradient { top, horizon, below }) = &mut layer.made {
                            for (colour, name, where_) in [(top, "top", "Straight up"), (horizon, "horizon", "At the horizon"), (below, "below", "Straight down")] {
                                ui.color_edit_button_srgb(colour).on_hover_text(where_);
                                ui.weak(name);
                            }
                        }
                        if model {
                            let place = |kind: LayerKind| if kind == LayerKind::Skyline { "On the ground" } else { "In the sky" };
                            egui::ComboBox::from_id_salt("place").selected_text(place(layer.kind)).width(100.0).show_ui(ui, |ui| {
                                ui.selectable_value(&mut layer.kind, LayerKind::Skyline, place(LayerKind::Skyline)).on_hover_text("Fades into the fog, and leaves room for the road");
                                ui.selectable_value(&mut layer.kind, LayerKind::Sun, place(LayerKind::Sun)).on_hover_text("Behind the fog");
                            });
                            for (k, name) in [(0, "x "), (2, "z ")] {
                                ui.add(egui::DragValue::new(&mut layer.offset[k]).speed(50.0).range(-50_000.0..=50_000.0).prefix(name).max_decimals(0));
                            }
                        }
                        ui.add(egui::DragValue::new(&mut layer.offset[1]).speed(5.0).range(-50_000.0..=50_000.0).prefix("up ").max_decimals(0)).on_hover_text("Higher or lower. The ground starts a little under the lowest road");
                        // (Colours are the same all round, however far away.)
                        if !gradient {
                            let turns = self.sky.turns(layer);
                            ui.add_enabled(turns, egui::DragValue::new(&mut layer.yaw).speed(1.0).range(-360.0..=360.0).prefix("turn ").suffix("°").max_decimals(0)).on_disabled_hover_text("It turns by itself");
                            let size = f64::from(layer.scale);
                            ui.add(egui::DragValue::new(&mut layer.scale).speed(if model { size * 0.01 } else { 0.01 }).range(if model { 0.01..=100_000.0 } else { 0.05..=20.0 }).prefix("size ").max_decimals(2));
                        }
                    });
                    if open {
                        let mut now = layer.adjust.unwrap_or_default();
                        super::designer::adjust_rows(ui, "sky_adjust", &mut now);
                        if layer.adjust.is_some() && ui.small_button("As it was").clicked() {
                            now = Adjust::default();
                        }
                        layer.adjust = (!now.is_identity()).then_some(now);
                    }
                    if let Some(why) = self.sky.problem(layer).filter(|_| !layer.hidden) {
                        ui.colored_label(ui.visuals().warn_fg_color, why);
                    }
                });
            }
            if let Some(k) = remove {
                layers.remove(k);
            }
            // (A skyline as older layouts have it.)
            if let Some(file) = atmo.custom_backdrop.clone() {
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Label::new(format!("Skyline {file}")).truncate());
                    ui.add(egui::DragValue::new(&mut atmo.backdrop_scale).speed(0.1).range(0.05..=50.0).prefix("size "));
                    if ui.small_button("×").on_hover_text("Take it away").clicked() {
                        atmo.custom_backdrop = None;
                    }
                });
            }
            let mut added = false;
            ui.horizontal_wrapped(|ui| {
                ui.menu_button("+ Layer", |ui| {
                    if self.own_layer_buttons(ui, atmo, slot) {
                        added = true;
                        ui.close();
                    }
                    ui.separator();
                    for venue in VENUES {
                        ui.menu_button(venue.label(), |ui| {
                            let from = venue.sky_layers();
                            for (layer, name) in from.iter().zip(layer_names(&from)) {
                                if ui.button(name).on_hover_text(&layer.model).clicked() {
                                    layers.push(layer.clone());
                                    ui.close();
                                }
                            }
                        });
                    }
                });
                if atmo.has_own_layers() && ui.button("Back to the sky as it was").on_hover_text("Forget the changes to its layers").clicked() {
                    atmo.set_layers(None);
                    layers = atmo.layers(slot);
                }
                if self.sky.reading() {
                    ui.spinner();
                }
            });
            if !added && layers != atmo.layers(slot) {
                atmo.set_layers(Some(layers));
            }
        });
        let resolved = atmo.resolve(slot);
        kit::card(ui, "Fog", "Far things fade into its colour.", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.check(&mut atmo.fog_enabled, "Fog");
                if atmo.fog_enabled {
                    let mut colour = resolved.fog_color;
                    if ui.color_edit_button_srgb(&mut colour).changed() {
                        atmo.fog_color = Some(colour);
                    }
                    let (mut start, mut end) = (resolved.fog_start, resolved.fog_end);
                    if ui.add(egui::DragValue::new(&mut start).speed(25.0).range(0.0..=50_000.0).prefix("near ")).changed() {
                        atmo.fog_start = Some(start);
                    }
                    if ui.add(egui::DragValue::new(&mut end).speed(50.0).range(100.0..=100_000.0).prefix("far ")).changed() {
                        atmo.fog_end = Some(end);
                    }
                    for (kind, name) in [(2u8, "linear"), (4, "smooth"), (5, "dense")] {
                        if ui.selectable_label(resolved.fog_type == kind, name).clicked() {
                            atmo.fog_type = Some(kind);
                        }
                    }
                }
                let of_the_sky = VenueAtmosphere { fog_color: None, fog_start: None, fog_end: None, fog_type: None, ..atmo.clone() };
                if *atmo != of_the_sky && ui.small_button("The sky's own").on_hover_text("Its colour and distance as this sky has them").clicked() {
                    *atmo = of_the_sky;
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Light in the 3D view").on_hover_text("The colour of the light on what the 3D view shows. It is not in the race: with View → Game lighting on, the view has the course slot's own light, as the race does");
                let mut tint = resolved.ambient_tint;
                if ui.color_edit_button_srgb(&mut tint).changed() {
                    atmo.ambient_tint = Some(tint);
                }
                if atmo.ambient_tint.is_some() && ui.small_button("×").on_hover_text("As the sky has it").clicked() {
                    atmo.ambient_tint = None;
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_are_named_for_what_they_are() {
        assert_eq!(layer_names(&Venue::GreenPlant.sky_layers()), ["Sky", "Sun", "Ground"]);
        assert_eq!(layer_names(&Venue::CasinoPalace.sky_layers())[..3], ["Sky 1", "Sky 2", "Ground 1"]);
    }

    #[test]
    fn ones_own_sky_takes_the_place_of_the_dome_and_leaves_the_rest() {
        let mut sky = VenueAtmosphere { venue: Venue::GreenPlant, ..Default::default() };
        add_layer(&mut sky, 9, SkyLayer::own(LayerKind::Dome, Made::DUSK));
        assert_eq!(layer_names(&sky.layers(9)), ["Colours", "Sun", "Ground"]);
        add_layer(&mut sky, 9, SkyLayer::own(LayerKind::Dome, Made::Picture("a.png".into())));
        add_layer(&mut sky, 9, SkyLayer::own(LayerKind::Sun, Made::Model("moon.glb".into())));
        assert_eq!(layer_names(&sky.layers(9)), ["Picture", "Sun", "Ground", "Model"]);
        // Mute City has no dome: its sky is its clouds.
        let mut sky = VenueAtmosphere { venue: Venue::MuteCity, ..Default::default() };
        add_layer(&mut sky, 9, SkyLayer::own(LayerKind::Dome, Made::Picture("a.png".into())));
        assert_eq!(layer_names(&sky.layers(9)), ["Picture", "Ground"]);
    }

    #[test]
    fn the_storm_is_said_to_be_where_the_game_draws_it() {
        let slots = coded_slots(Venue::Lightning);
        assert!(slots.starts_with("8, 9"), "{slots}");
    }
}
