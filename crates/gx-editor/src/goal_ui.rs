//! Where a race starts and ends: the "Start line and goals" window, and the
//! commands that put either at the cursor or the selected point.

use super::*;
use gx_track::goal::{Goal, LEAST, RUN_OUT, passes};
use gx_track::roads::RoadId;

/// The choices of the window.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Laps,
    Line,
    Passes,
    Road,
}

impl TrackTab {
    /// The lap distance of the selected lap point, else of the cursor.
    fn spot_on_lap(&self) -> Option<f32> {
        match self.doc.picked() {
            Some((RoadId::Lap, i)) => self.doc.lap_distance_of(i),
            Some(_) => None,
            None => self.timeline.cursor,
        }
    }

    /// The free road whose point is selected, or that is selected whole.
    fn goal_road_in_hand(&self) -> Option<usize> {
        match self.doc.picked() {
            Some((RoadId::Free(r), _)) => Some(r),
            _ => self.whole_road,
        }
        .filter(|&r| self.doc.layout.roads.get(r).is_some_and(|road| !road.closed))
    }

    pub(super) fn can_start_here(&self) -> Result<(), String> {
        if self.doc.layout.course.is_some() {
            return Err("In an in-game course the start line stays where it is: move the goal instead, or import its road into a track of your own".into());
        }
        if self.doc.picked().is_some_and(|(road, _)| road != RoadId::Lap) {
            return Err("The start line goes on the lap road: select a point of it".into());
        }
        if self.doc.layout.open && self.doc.picked().is_none() {
            return Err("Select a point of the lap road first".into());
        }
        if self.spot_on_lap().is_none() {
            return Err("Click the lap road or select a point of it first".into());
        }
        Ok(())
    }

    pub(super) fn can_goal_here(&self) -> Result<(), String> {
        if self.goal_road_in_hand().is_some() || self.spot_on_lap().is_some() { Ok(()) } else { Err("Click the road or select a point of it first".into()) }
    }

    /// Make the selected point, or the cursor's place, the start line.
    pub(super) fn start_here(&mut self) -> Result<(), String> {
        self.can_start_here()?;
        let notes = match self.doc.picked() {
            Some((RoadId::Lap, i)) => self.doc.start_at(i),
            _ => self.doc.start_at_lap_distance(self.timeline.cursor.unwrap_or(0.0)),
        }?;
        self.timeline.cursor = None;
        self.timeline.range = None;
        self.timeline.view = None;
        let start = self.doc.layout.start;
        self.frame_point_in_3d(start);
        self.status = format!("The race starts here now. The whole track was turned so that the start faces the way the game needs. {}", notes.join(" ")).trim_end().to_string();
        Ok(())
    }

    /// Put the goal at the selected point or the cursor; on a road beside
    /// the lap, at its end.
    pub(super) fn goal_here(&mut self) -> Result<(), String> {
        self.can_goal_here()?;
        if let Some(road) = self.goal_road_in_hand() {
            return self.goal_on_road(road);
        }
        let at = self.spot_on_lap().unwrap_or(0.0);
        self.goal_at(at)
    }

    pub(super) fn goal_at(&mut self, at: f32) -> Result<(), String> {
        if at < LEAST {
            return Err(format!("The goal must be at least {LEAST:.0} units after the start line"));
        }
        self.doc.set_goal(Some(Goal::Line { at }), None)?;
        self.status = format!("The goal is at {at:.0} now: the race is over there, after 1 lap");
        Ok(())
    }

    pub(super) fn goal_on_road(&mut self, road: usize) -> Result<(), String> {
        self.doc.set_goal(None, Some(road))?;
        self.status = format!("The goal is at the end of road {} now: the lap goes round and round until someone gets onto that road", road + 1);
        Ok(())
    }

    pub(super) fn no_goal(&mut self) -> Result<(), String> {
        self.doc.set_goal(None, None)?;
        self.status = "Every lap ends at the start line, as in the game's own races".into();
        Ok(())
    }

    /// The goal lines on the lap, by lap distance.
    pub(super) fn goal_marks(&self) -> Vec<f32> {
        self.doc.layout.goal.as_ref().map(Goal::distances).unwrap_or_default()
    }

    /// Menu entries for the lap road at `at`.
    pub(super) fn goal_menu(&mut self, ui: &mut egui::Ui, at: f32, point: Option<usize>, result: &mut Option<Result<(), String>>) {
        if self.doc.layout.course.is_none()
            && point.is_none_or(|i| i != self.doc.layout.start)
            && ui.button("Start line here").on_hover_text("The race starts here. The track is turned as a whole, so nothing on it changes place").clicked()
        {
            match point {
                Some(i) => self.doc.select_point(Some(i)),
                None => {
                    self.doc.select_point(None);
                    self.timeline.cursor = Some(at);
                }
            }
            *result = Some(self.start_here());
        }
        if at >= LEAST && ui.button("Goal here").on_hover_text("The race is over when a machine crosses this place: a race from the start line to here, 1 lap").clicked() {
            *result = Some(self.goal_at(at));
        }
    }

    pub(super) fn goals_window(&mut self, ctx: &egui::Context) {
        if !self.goals_open {
            return;
        }
        let mut open = true;
        let mut result = None;
        crate::kit::dialog(ctx, "Start line and goals", &mut open).resizable(false).default_width(400.0).show(ctx, |ui| {
            ui.set_max_width(400.0);
            self.goals_body(ui, &mut result);
        });
        if let Some(result) = result {
            self.edited(result);
        }
        self.goals_open = open;
    }

    fn goals_body(&mut self, ui: &mut egui::Ui, result: &mut Option<Result<(), String>>) {
        ui.strong("Start line");
        let can = self.can_start_here();
        ui.add(egui::Label::new(if self.doc.layout.course.is_some() { "In an in-game course it stays where it is." } else { "Click the road or select a point where the race should start. The track is turned as a whole; nothing on it changes place." }).wrap());
        if self.doc.layout.course.is_none() && ui.add_enabled(can.is_ok(), egui::Button::new("Start line here")).on_disabled_hover_text(can.err().unwrap_or_default()).clicked() {
            *result = Some(self.start_here());
        }
        ui.separator();
        ui.strong("Goal");
        let layout = &self.doc.layout;
        let now = match &layout.goal {
            _ if layout.goal_road().is_some() => Way::Road,
            Some(Goal::Line { .. }) => Way::Line,
            Some(Goal::Passes { .. }) => Way::Passes,
            None => Way::Laps,
        };
        let samples = self.samples();
        let lap = self.lap_length();
        let places = samples.as_ref().map(|track| passes(&track.1)).unwrap_or_default();
        let roads: Vec<usize> = (0..layout.roads.len()).filter(|&r| !layout.roads[r].closed && layout.roads[r].is_raced()).collect();
        let last = self.doc.lap_distance_of(layout.points.len().saturating_sub(1)).filter(|_| layout.open).map(|end| end - RUN_OUT / 2.0);

        if ui.choice(true, egui::RadioButton::new(now == Way::Laps, "The start line, every lap")).on_hover_text("As in the game's own races").clicked() && now != Way::Laps {
            *result = Some(self.no_goal());
        }
        let default = self.spot_on_lap().filter(|at| *at >= LEAST).or(last).unwrap_or((lap * 0.75).max(LEAST));
        if ui.choice(true, egui::RadioButton::new(now == Way::Line, "Somewhere else on the road")).on_hover_text("A race from the start line to the goal, 1 lap").clicked() && now != Way::Line {
            *result = Some(self.goal_at(default));
        }
        if let (Way::Line, Some(Goal::Line { at })) = (now, self.doc.layout.goal.clone()) {
            ui.indent("goal_line", |ui| {
                ui.horizontal(|ui| {
                    let mut to = at;
                    let most = if lap > 0.0 { lap - 20.0 } else { f32::MAX };
                    if ui.add(egui::DragValue::new(&mut to).range(LEAST..=most.max(LEAST)).speed(5.0).suffix(" from the start")).changed() {
                        *result = Some(self.goal_at(to));
                    }
                    let spot = self.spot_on_lap().filter(|at| *at >= LEAST);
                    if ui.add_enabled(spot.is_some(), egui::Button::new("Put it here")).on_hover_text("At the selected point or the cursor").on_disabled_hover_text("Click the road or select a point of it first, away from the start line").clicked()
                        && let Some(spot) = spot
                    {
                        *result = Some(self.goal_at(spot));
                    }
                    if let Some(last) = last
                        && ui.button("Road's end").on_hover_text("A little before the lap road's last point").clicked()
                    {
                        *result = Some(self.goal_at(last));
                    }
                });
            });
        }
        let none = "The road has to come past the start line again, beside, above or below it, in the direction of the start. A road that winds up or down in three rounds has two such places, for three goals in all: File → New track → Three goals";
        if ui.choice(now == Way::Passes || !places.is_empty(), egui::RadioButton::new(now == Way::Passes, "Several goals, each the end of a lap")).on_hover_text("The road never repeats: each goal counts a lap, the last one is the start line").on_disabled_hover_text(none).clicked()
            && now != Way::Passes
        {
            // As many as the game's three laps want.
            let at: Vec<f32> = places.iter().copied().take(2).collect();
            *result = Some(self.doc.set_goal(Some(Goal::Passes { at }), None));
        }
        if let (Way::Passes, Some(Goal::Passes { at })) = (now, self.doc.layout.goal.clone()) {
            ui.indent("goal_passes", |ui| {
                let near = |p: f32| at.iter().position(|a| (a - p).abs() < 150.0);
                for &place in &places {
                    let mut on = near(place).is_some();
                    if ui.choice(true, egui::Checkbox::new(&mut on, format!("a goal at {place:.0}, where the road comes past the start"))).changed() {
                        let mut next: Vec<f32> = at.iter().copied().filter(|a| (a - place).abs() >= 150.0).collect();
                        if on {
                            next.push(place);
                        }
                        next.sort_by(f32::total_cmp);
                        *result = Some(self.doc.set_goal((!next.is_empty()).then_some(Goal::Passes { at: next }), None));
                    }
                }
                let count = at.len() + 1;
                ui.weak(format!("{count} goals with the start line. {}", if count == 3 { "Three laps, as every race mode has.".to_string() } else { format!("Set the laps to {count} in Practice or VS Battle, or go round the track more than once.") }));
            });
        }
        if ui.choice(now == Way::Road || (!roads.is_empty() && !self.doc.layout.open), egui::RadioButton::new(now == Way::Road, "The end of a road that leaves the lap"))
            .on_hover_text("The lap never ends: the race is won by whoever gets onto that road")
            .on_disabled_hover_text("Draw a road beside or below the closed lap first (N), one that a machine can get onto from the lap: by a jump, or by a fall through a gap")
            .clicked()
            && now != Way::Road
        {
            let road = self.goal_road_in_hand().filter(|r| roads.contains(r)).unwrap_or(roads[0]);
            *result = Some(self.goal_on_road(road));
        }
        if now == Way::Road {
            let goal = self.doc.layout.goal_road();
            ui.indent("goal_road", |ui| {
                ui.horizontal_wrapped(|ui| {
                    for &r in &roads {
                        if ui.selectable_label(goal == Some(r), format!("Road {}", r + 1)).clicked() && goal != Some(r) {
                            *result = Some(self.goal_on_road(r));
                        }
                    }
                });
                ui.add(egui::Label::new(egui::RichText::new("The lap and the road need not touch. Lay the road below a gap in the lap, or off a jump, and only some will make it. The other racers stay on the lap.").weak()).wrap());
            });
        }
        if self.doc.layout.is_one_way() {
            ui.separator();
            ui.add(egui::Label::new("One goal is 1 lap. In the game choose Practice or VS Battle and set the laps to 1: the Grand Prix and Time Attack always want 3, and would never end. Build & Test sets 1 lap by itself (FZGX-Native after 0.2.4; an older one races 3).").wrap());
        }
        if now != Way::Laps {
            ui.weak("A line of black and white squares is drawn on the road at each goal.");
        }
    }
}
