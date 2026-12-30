//! The Studio's Sky & surroundings section. The 3D view is its preview.

use super::*;
use gx_track::stage_studio::{FogKeyframe, MotePreset};

impl TrackTab {
    pub(super) fn studio_world(&mut self, ui: &mut egui::Ui) {
        let mut atmosphere = self.doc.layout.atmosphere.clone();
        let mut studio = self.doc.layout.studio.clone();
        let now = atmosphere.resolve(self.sky_slot());
        if !self.view3d.show_skybox {
            ui.horizontal_wrapped(|ui| {
                ui.label("The 3D view has its sky and fog switched off.");
                if ui.button("Show them").clicked() {
                    self.view3d.show_skybox = true;
                }
            });
            ui.add_space(6.0);
        }
        crate::kit::card(ui, "Mood", "Sets the sky and the fog together.", |ui| {
            ui.horizontal_wrapped(|ui| {
                for mood in &crate::presets::all().moods {
                    if ui.button(if mood.has_weather() { format!("{} *", mood.name) } else { mood.name.clone() }).clicked()
                        && let Err(error) = mood.put_on(self.workspace.root(), &mut atmosphere, &mut studio.weather, &mut studio.fog_curves)
                    {
                        self.fail(error);
                    }
                }
                if let Some(name) = crate::presets::save_button(ui, "Save mood…", "Keep this sky, weather and fog as a mood") {
                    match crate::presets::Mood::of(&name, &self.doc.layout, self.workspace.root()) {
                        Ok(mood) => self.keep_preset(crate::presets::Preset::Mood(mood)),
                        Err(error) => self.fail(format!("Not saved: {error}")),
                    }
                }
            });
            ui.add(egui::Label::new(egui::RichText::new("* with rain or particles, which show only in the editor so far").small().weak()).wrap());
        });
        self.sky_cards(ui, &mut atmosphere);
        crate::kit::card(ui, "Fog over time", "The fog goes from key to key and round again: storms, nightfall, a slow pulse.", |ui| {
            let fog = &mut studio.fog_curves;
            ui.horizontal_wrapped(|ui| {
                ui.check(&mut fog.enabled, "Fog changes");
                for (code, name) in [(2u8, "linear"), (4, "smooth"), (5, "dense")] {
                    if ui.selectable_label(fog.fog_type == code, name).clicked() {
                        fog.fog_type = code;
                    }
                }
                if ui.button("+ Key").on_hover_text("Three seconds after the last one, with the fog as it is now").clicked() {
                    let first = fog.keyframes.is_empty();
                    let frame = fog.keyframes.iter().map(|k| k.frame + 180.0).fold(0.0, f32::max);
                    let key = FogKeyframe { frame, start: now.fog_start, end: now.fog_end, color: now.fog_color };
                    fog.keyframes.push(key.clone());
                    // One key alone changes nothing: a second comes with it.
                    if first {
                        fog.keyframes.push(FogKeyframe { frame: 180.0, end: (key.end * 0.5).max(key.start + 100.0), ..key });
                    }
                    fog.enabled = true;
                }
            });
            let mut remove = None;
            for (i, key) in fog.keyframes.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        rgb(ui, &mut key.color);
                        ui.add(egui::DragValue::new(&mut key.frame).speed(5.0).range(0.0..=36000.0).custom_formatter(|v, _| format!("{:.1} s", v / 60.0)).custom_parser(|s| s.trim().trim_end_matches('s').trim().parse::<f64>().ok().map(|v| v * 60.0)));
                        ui.add(egui::DragValue::new(&mut key.start).speed(25.0).range(0.0..=50000.0).prefix("near "));
                        ui.add(egui::DragValue::new(&mut key.end).speed(50.0).range(100.0..=100000.0).prefix("far "));
                        if ui.small_button("×").on_hover_text("Remove this key").clicked() {
                            remove = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = remove {
                fog.keyframes.remove(i);
            }
        });
        if unbuilt(ui, weather::any(&studio.weather)) {
        crate::kit::card(ui, "Rain and particles", "", |ui| {
            preview_only(ui);
            let weather = &mut studio.weather;
            ui.horizontal_wrapped(|ui| {
                ui.check(&mut weather.rain_enabled, "Rain");
                if weather.rain_enabled {
                    rgba(ui, &mut weather.rain_start_color);
                }
            });
            if weather.rain_enabled {
                ui.add(egui::Slider::new(&mut weather.rain_density, 32..=1024).text("density"));
                ui.add(egui::Slider::new(&mut weather.rain_speed, 0.2..=3.0).text("speed"));
            }
            ui.horizontal_wrapped(|ui| {
                for preset in MotePreset::ALL {
                    if ui.selectable_label(weather.mote_preset == preset, preset.label()).clicked() {
                        weather.mote_preset = preset;
                    }
                }
                if weather.mote_preset != MotePreset::None {
                    rgb(ui, &mut weather.mote_color);
                }
            });
        });
        }
        if unbuilt(ui, studio.lighting.custom_enabled) {
        crate::kit::card(ui, "Track and racer light", "", |ui| {
            preview_only(ui);
            let light = &mut studio.lighting;
            ui.check(&mut light.custom_enabled, "Own light instead of the sky's");
            if light.custom_enabled {
                for (name, dir, colour, ambient) in [
                    ("Track", &mut light.course_light_dir, &mut light.course_light_color, &mut light.course_ambient),
                    ("Racers", &mut light.car_light_dir, &mut light.car_light_color, &mut light.car_ambient),
                ] {
                    ui.push_id(name, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(name);
                            ui.label("light");
                            rgb(ui, colour);
                            ui.label("shade");
                            rgb(ui, ambient);
                            xyz(ui, dir, ["x ", "y ", "z "], 0.05, -1.0..=1.0);
                        });
                    });
                }
            }
        });
        }
        if atmosphere != self.doc.layout.atmosphere || studio != self.doc.layout.studio {
            let result = self.doc.set_world(atmosphere, studio);
            self.edited(result);
        }
    }
}
