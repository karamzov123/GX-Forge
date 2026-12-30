//! Home's Machines page: the machines of the driving preview (Sim), and
//! tuning them for it. Builds and games keep the disc's own machines.

use std::collections::BTreeMap;

use eframe::egui;
use gx_track::machines::{MACHINES, MachinePack, MachineSpec};
use serde::{Deserialize, Serialize};

const TUNING: crate::settings::Pref = crate::settings::Pref { name: "machine_tuning", legacy: "gx_machine_tuning" };

/// What the settings file keeps of a tuned machine.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Saved {
    id: u8,
    weight: f32,
    accel: f32,
    max_speed: f32,
    grip_1: f32,
    boost_strength: f32,
    boost_duration: f32,
    body: f32,
}

/// One slider: its name, what it does, its range (a little past the game's
/// lightest and heaviest machines) and its decimals.
type Row = (&'static str, &'static str, fn(&mut MachineSpec) -> &mut f32, std::ops::RangeInclusive<f32>, usize);

const ROWS: [Row; 7] = [
    ("Weight", "In kilograms. Heavy machines keep their speed and are pushed about less", |m| &mut m.weight, 500.0..=3000.0, 0),
    ("Acceleration", "How fast it gains speed", |m| &mut m.accel, 0.1..=1.0, 2),
    ("Top speed", "How fast it can go without a boost", |m| &mut m.max_speed, 0.05..=0.6, 3),
    ("Grip", "How firmly it holds the road in corners", |m| &mut m.grip_1, 0.1..=5.0, 2),
    ("Boost strength", "How hard a boost pushes", |m| &mut m.boost_strength, 5.0..=30.0, 1),
    ("Boost length", "In seconds. A boost plate's lasts half as long", |m| &mut m.boost_duration, 0.3..=3.0, 2),
    ("Damage taken", "How much a hit costs: lower is a tougher body", |m| &mut m.body, 0.2..=2.0, 2),
];

pub type Tuned = BTreeMap<u8, MachineSpec>;

/// The machines that were tuned, as they are now.
pub fn tuned(ctx: &egui::Context) -> Tuned {
    crate::settings::get::<Vec<Saved>>(ctx, TUNING).unwrap_or_default().iter().filter_map(|s| Some((s.id, read(s)?))).collect()
}

fn read(s: &Saved) -> Option<MachineSpec> {
    let base = *MACHINES.get(usize::from(s.id))?;
    let mut out = MachineSpec {
        weight: s.weight,
        accel: s.accel,
        max_speed: s.max_speed,
        grip_1: s.grip_1,
        boost_strength: s.boost_strength,
        boost_duration: s.boost_duration,
        body: s.body,
        ..base
    };
    // (Editors before 2026-12-30 pushed values the sliders did not reach to
    // their ends, unasked: those are the machine's own again.)
    for (_, _, field, range, _) in &ROWS {
        if !range.contains(field(&mut out)) {
            *field(&mut out) = *field(&mut { base });
        }
    }
    (out != base).then_some(out)
}

fn save(ctx: &egui::Context, tuned: &Tuned) {
    let list: Vec<Saved> = tuned
        .values()
        .map(|m| Saved {
            id: m.id,
            weight: m.weight,
            accel: m.accel,
            max_speed: m.max_speed,
            grip_1: m.grip_1,
            boost_strength: m.boost_strength,
            boost_duration: m.boost_duration,
            body: m.body,
        })
        .collect();
    let _ = crate::settings::set(ctx, TUNING, list);
}

/// The page, in cards `width` wide. `picked` is the machine shown.
pub fn show(ui: &mut egui::Ui, picked: &mut usize, card: impl Fn(&mut egui::Ui, bool, &mut dyn FnMut(&mut egui::Ui))) {
    let pal = crate::theme::palette(ui.ctx());
    let mut all = tuned(ui.ctx());
    let before = all.clone();
    let packs = MachinePack::ALL;
    if !packs.iter().any(|pack| pack.machine_ids().contains(picked)) {
        *picked = packs[0].machine_ids()[0];
    }
    ui.label(egui::RichText::new("MACHINES").strong().color(pal.accent));
    ui.add_space(4.0);
    ui.add(egui::Label::new(egui::RichText::new("Tune the machines of the driving preview (Sim, Shift+P in a track). Only the preview uses this: the game keeps its own.").small().color(pal.muted)).wrap());
    ui.add_space(10.0);
    card(ui, false, &mut |ui| {
        for pack in packs {
            ui.horizontal_wrapped(|ui| {
                let height = ui.spacing().interact_size.y;
                ui.allocate_ui_with_layout(egui::vec2(56.0, height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(56.0);
                    ui.label(egui::RichText::new(pack.label()).color(pal.muted));
                });
                for id in pack.machine_ids() {
                    let own = &MACHINES[id];
                    let name = if all.contains_key(&own.id) { format!("• {}", own.name) } else { own.name.to_owned() };
                    if ui.selectable_label(*picked == id, name).clicked() {
                        *picked = id;
                    }
                }
            });
        }
    });
    ui.add_space(10.0);
    let base = MACHINES[*picked];
    let mut spec = all.get(&base.id).copied().unwrap_or(base);
    card(ui, true, &mut |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(spec.name).strong().heading());
            if spec != base && ui.button("Reset").on_hover_text("This machine as it is in the game").clicked() {
                spec = base;
            }
            if all.len() > 1 && ui.button("Reset all").on_hover_text(format!("All {} tuned machines as they are in the game", all.len())).clicked() {
                all.clear();
                spec = base;
            }
        });
        ui.add_space(8.0);
        egui::Grid::new("machine_stats").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
            for (name, about, field, range, decimals) in &ROWS {
                ui.label(*name).on_hover_text(*about);
                ui.add(egui::Slider::new(field(&mut spec), range.clone()).fixed_decimals(*decimals));
                let own = *field(&mut { base });
                if *field(&mut spec) == own {
                    ui.label("");
                } else {
                    ui.label(egui::RichText::new(format!("was {own:.decimals$}")).small().color(pal.muted));
                }
                ui.end_row();
            }
        });
    });
    if spec == base {
        all.remove(&base.id);
    } else {
        all.insert(base.id, spec);
    }
    if all != before {
        save(ui.ctx(), &all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_machine_of_the_game_is_within_the_sliders() {
        // Else showing or moving one slider changes the others' values.
        for machine in MACHINES {
            for (name, _, field, range, decimals) in &ROWS {
                let value = *field(&mut { machine });
                assert!(range.contains(&value), "{} {name}: {value}", machine.name);
                let shown: f32 = format!("{value:.decimals$}").parse().unwrap();
                assert!((shown - value).abs() < 0.006 * value.max(1.0), "{} {name}: {value} is shown as {shown}", machine.name);
            }
        }
    }

    #[test]
    fn a_tuned_machine_is_kept_and_what_the_old_sliders_broke_is_not() {
        let ctx = egui::Context::default();
        let falcon = MACHINES[6];
        save(&ctx, &Tuned::from([(6, MachineSpec { weight: 2000.0, ..falcon })]));
        assert_eq!(tuned(&ctx)[&6], MachineSpec { weight: 2000.0, ..falcon });
        // (The old boost slider ended at 4.)
        save(&ctx, &Tuned::from([(6, MachineSpec { weight: 2000.0, boost_strength: 4.0, ..falcon })]));
        assert_eq!(tuned(&ctx)[&6].boost_strength, falcon.boost_strength);
        save(&ctx, &Tuned::from([(6, MachineSpec { boost_strength: 4.0, ..falcon })]));
        assert!(tuned(&ctx).is_empty());
    }

    #[test]
    fn looking_at_a_machine_does_not_tune_it() {
        let ctx = egui::Context::default();
        let mut picked = 999;
        for id in [999, 6, 31, 40] {
            picked = if id == 999 { picked } else { id };
            for _ in 0..3 {
                let _ = ctx.run(egui::RawInput::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| show(ui, &mut picked, |ui, _, add| add(ui)));
                });
            }
            assert!(tuned(&ctx).is_empty(), "{picked}");
        }
        assert_eq!(picked, 40);
    }
}
