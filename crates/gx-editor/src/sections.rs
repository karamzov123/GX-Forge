//! The Sections module: everything that textures the road, in one list —
//! painted areas (on the lap road and on branches' roads), the stretches
//! drawn with a design, and retail road looks. A section is picked in the
//! list or by a click on it in the 3D view (Texture mode); the picked one
//! is outlined, and is moved, resized, recoloured, given another texture or
//! design, duplicated, hidden and deleted here.

use super::area::Area;
use super::designer::adjust_rows;
use super::{SideTab, TrackTab, fields, group};
use crate::scene::Line;
use eframe::egui;
use gx_track::layout::{Adjust, Paint, TextureRef};
use gx_track::roads::RoadId;

/// One textured section of road.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Piece {
    /// A painted area: the road it is on (`None` the lap's, else a
    /// branch's) and its place in that road's list.
    Paint(Option<usize>, usize),
    /// A stretch drawn with a design (its place in `design_uses`).
    Use(usize),
    /// A retail road look on the lap road.
    Look(usize),
}

/// How a texture is named in the lists.
pub(super) fn texture_name(texture: &TextureRef) -> String {
    match texture {
        TextureRef::Png(path) => path.clone(),
        TextureRef::Retail { stage, texture } => format!("{} #{texture}", crate::asset_browser::stage_label(*stage)),
    }
}

impl TrackTab {
    fn paint_of(&self, route: Option<usize>, index: usize) -> Option<&Paint> {
        match route {
            None => self.doc.layout.paint.get(index),
            Some(k) => self.doc.layout.branches.get(k)?.paint.get(index),
        }
    }

    /// Every textured section, the lap road's first, each road's in the
    /// order they lie along it.
    pub(super) fn pieces(&self) -> Vec<Piece> {
        let layout = &self.doc.layout;
        let mut found: Vec<(usize, f32, Piece)> = Vec::new();
        found.extend(layout.paint.iter().enumerate().map(|(i, p)| (0, p.from, Piece::Paint(None, i))));
        found.extend(layout.design_uses.iter().enumerate().map(|(i, u)| (0, u.from, Piece::Use(i))));
        found.extend(layout.looks.iter().enumerate().map(|(i, l)| (0, l.span().0, Piece::Look(i))));
        for (k, branch) in layout.branches.iter().enumerate() {
            found.extend(branch.paint.iter().enumerate().map(|(i, p)| (k + 1, p.from, Piece::Paint(Some(k), i))));
        }
        found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        found.into_iter().map(|(_, _, piece)| piece).collect()
    }

    /// Where `piece` lies (a design's stretch and a look span the road).
    pub(super) fn piece_area(&self, piece: Piece) -> Option<Area> {
        let layout = &self.doc.layout;
        match piece {
            Piece::Paint(route, i) => self.paint_of(route, i).map(|p| Area { route, from: p.from, to: p.to, left: p.left, right: p.right }),
            Piece::Use(i) => layout.design_uses.get(i).map(|u| Area { route: None, from: u.from, to: u.to, left: -1.0, right: 1.0 }),
            Piece::Look(i) => layout.looks.get(i).map(|l| Area { route: None, from: l.span().0, to: l.span().1, left: -1.0, right: 1.0 }),
        }
    }

    fn piece_hidden(&self, piece: Piece) -> bool {
        let layout = &self.doc.layout;
        match piece {
            Piece::Paint(route, i) => self.paint_of(route, i).is_some_and(|p| p.hidden),
            Piece::Use(i) => layout.design_uses.get(i).is_some_and(|u| u.hidden),
            Piece::Look(i) => layout.looks.get(i).is_some_and(|l| l.hidden),
        }
    }

    /// The shown section at a spot of road: the painted area on top there
    /// (the newest), else the design drawn there, else the retail look.
    pub(super) fn piece_at(&self, route: Option<usize>, distance: f32, lateral: f32) -> Option<Piece> {
        let layout = &self.doc.layout;
        let list: &[Paint] = match route {
            None => &layout.paint,
            Some(k) => layout.branches.get(k).map_or(&[], |b| b.paint.as_slice()),
        };
        let painted = list.iter().enumerate().rev().find(|(_, p)| !p.hidden && (p.from..=p.to).contains(&distance) && (p.left..=p.right).contains(&lateral));
        if let Some((i, _)) = painted {
            return Some(Piece::Paint(route, i));
        }
        if route.is_some() {
            return None;
        }
        let used = layout.design_uses.iter().position(|u| !u.hidden && (u.from..=u.to).contains(&distance));
        let look = layout.looks.iter().position(|l| !l.hidden && (l.span().0..=l.span().1).contains(&distance));
        used.map(Piece::Use).or(look.map(Piece::Look))
    }

    /// What kind of section `piece` is and what it is drawn with.
    fn piece_words(&self, piece: Piece) -> Option<(&'static str, String)> {
        let layout = &self.doc.layout;
        Some(match piece {
            Piece::Paint(route, i) => ("Painted area", texture_name(&self.paint_of(route, i)?.texture)),
            Piece::Use(i) => ("Design", layout.design_uses.get(i)?.design.clone()),
            Piece::Look(i) => ("Road look", format!("{}'s own road", crate::asset_browser::stage_label(layout.looks.get(i)?.stage))),
        })
    }

    /// Where `piece` lies, in words.
    fn piece_place(&self, piece: Piece) -> String {
        let Some(area) = self.piece_area(piece) else { return String::new() };
        let road = match area.route {
            None => String::new(),
            Some(k) => format!("branch {} · ", k + 1),
        };
        let across = if area.left <= -0.999 && area.right >= 0.999 { String::new() } else { format!(" · {:.0}% – {:.0}% across", (area.left + 1.0) * 50.0, (area.right + 1.0) * 50.0) };
        format!("{road}{:.0} – {:.0}{across}", area.from, area.to)
    }

    /// Pick `piece` from the list (`None`: let go): the camera frames it,
    /// and the cursor goes to a lap section's start so the Inspect preview
    /// shows it — when that does not cover this list.
    pub(super) fn select_piece(&mut self, piece: Option<Piece>) {
        self.designer.piece = piece;
        let Some(area) = piece.and_then(|piece| self.piece_area(piece)) else { return };
        // The camera goes to it (with some road round it).
        let corners: Vec<[f32; 3]> = self.outline(&area, [0; 3]).iter().flat_map(|line| [line.a, line.b]).collect();
        if let Some(first) = corners.first() {
            let (lo, hi) = corners.iter().fold((*first, *first), |(lo, hi), p| ([0, 1, 2].map(|k| lo[k].min(p[k])), [0, 1, 2].map(|k| hi[k].max(p[k]))));
            self.camera = crate::camera::Camera::framing(lo.map(|v| v - 60.0), hi.map(|v| v + 60.0));
            self.free_camera = false;
        }
        let layout = self.dock.of(self.mode);
        if area.route.is_none() && layout.place(SideTab::Sections) != layout.place(SideTab::Inspect) {
            self.timeline.cursor = Some(area.from + 0.5);
            self.timeline.range = None;
            self.cursor_across = Some((None, (area.left + area.right) / 2.0));
        }
    }

    /// The picked section's outline in the 3D view, bright.
    pub(super) fn piece_lines(&self) -> Vec<Line> {
        let Some(area) = self.designer.piece.and_then(|piece| self.piece_area(piece)) else { return Vec::new() };
        self.outline(&area, [255, 255, 255])
    }

    pub(super) fn delete_piece(&mut self, piece: Piece) -> Result<(), String> {
        self.designer.piece = None;
        match piece {
            Piece::Paint(route, i) => self.doc.remove_paint(&[(route, i)]),
            Piece::Use(i) => self.doc.remove_design_use(i),
            Piece::Look(i) => self.doc.remove_look(RoadId::Lap, i),
        }
    }

    /// A copy of `piece` right after it along the road (before it when the
    /// lap ends there), picked.
    pub(super) fn duplicate_piece(&mut self, piece: Piece) -> Result<(), String> {
        let lap = self.samples().map_or(f32::MAX, |track| track.0.length());
        match piece {
            Piece::Paint(route, i) => {
                let mut copy = self.paint_of(route, i).cloned().ok_or("there is no such painted area")?;
                let long = copy.to - copy.from;
                let forward = route.is_some() || copy.to + long <= lap;
                if !forward && copy.from - long < 0.0 {
                    return Err("there is no room for a copy before or after it".into());
                }
                let shift = if forward { long } else { -long };
                (copy.from, copy.to) = (copy.from + shift, copy.to + shift);
                self.doc.add_paint(vec![(route, copy)])?;
                let last = match route {
                    None => self.doc.layout.paint.len(),
                    Some(k) => self.doc.layout.branches[k].paint.len(),
                };
                self.designer.piece = Some(Piece::Paint(route, last - 1));
                Ok(())
            }
            Piece::Use(i) => {
                let mut copy = self.doc.layout.design_uses.get(i).cloned().ok_or("there is no such use")?;
                let long = copy.to - copy.from;
                if copy.to + long > lap {
                    return Err("there is no room for a copy after it: the lap ends".into());
                }
                (copy.from, copy.to) = (copy.to, copy.to + long);
                self.doc.add_design_use(copy).map_err(|_| "there is no room for a copy after it: another design is drawn there".to_string())?;
                self.designer.piece = Some(Piece::Use(self.doc.layout.design_uses.len() - 1));
                Ok(())
            }
            Piece::Look(_) => Err("a retail road look is a copy of that course's road: import the stretch again to have it twice".into()),
        }
    }

    fn toggle_piece(&mut self, piece: Piece) -> Result<(), String> {
        match piece {
            Piece::Paint(route, i) => self.doc.edit_paint(route, i, |p| p.hidden = !p.hidden),
            Piece::Use(i) => {
                let hidden = self.doc.layout.design_uses.get(i).is_some_and(|u| u.hidden);
                self.doc.edit_design_use(i, |u| u.hidden = !hidden)
            }
            Piece::Look(_) => Err("a retail road look is shown or deleted, not hidden".into()),
        }
    }

    /// The picked painted area gets `texture` (a texture dropped on the 3D
    /// view with it picked). `None` when no painted area is picked.
    pub(super) fn retexture_piece(&mut self, texture: &TextureRef) -> Option<Result<(), String>> {
        match self.designer.piece? {
            Piece::Paint(route, i) => Some(self.doc.edit_paint(route, i, |p| p.texture = texture.clone())),
            _ => None,
        }
    }

    /// The texture the plain road is drawn with, as a layout names it: the
    /// track's road texture, else the template road's own.
    fn plain_road_texture(&mut self) -> Option<TextureRef> {
        if let Some(texture) = &self.doc.layout.road_texture {
            return Some(texture.clone());
        }
        let surface = super::designer::plain_design(&self.doc.layout).parts.into_iter().next()?;
        let art = self.stage_art(surface.material.stage)?;
        let (_, start, end) = gx_formats::gma::named_models(&art.gma).ok()?.into_iter().find(|m| m.0 == surface.material.model)?;
        let material = gx_formats::gcmf::SourceMaterial::from_model(&art.gma[start..end], surface.material.submesh).ok()?;
        Some(TextureRef::Retail { stage: surface.material.stage, texture: *material.textures().first()? })
    }

    /// Make the marked areas (or the marked stretch) sections of their own,
    /// painted with the road's present texture at its tiling, so that just
    /// that part can be recoloured. The first is picked.
    pub(super) fn paint_marked_as_it_is(&mut self) -> Result<(), String> {
        let marked = self.paint_targets();
        if marked.is_empty() {
            return Err("Mark the part first: Ctrl+drag an area on the road, or click then Shift+click for a stretch".into());
        }
        let texture = self.plain_road_texture().ok_or("the road's texture could not be read from the source ISO")?;
        let tile = self.doc.layout.road_texture_tile.unwrap_or([gx_track::generate::U_UNITS, gx_track::generate::V_UNITS]);
        let route = marked[0].route;
        let paint = marked.iter().map(|a| (a.route, Paint { from: a.from, to: a.to, left: a.left, right: a.right, texture: texture.clone(), tile: Some(tile), adjust: None, hidden: false })).collect();
        self.doc.add_paint(paint)?;
        let count = match route {
            None => self.doc.layout.paint.len(),
            Some(k) => self.doc.layout.branches[k].paint.len(),
        };
        self.designer.piece = Some(Piece::Paint(route, count - marked.iter().filter(|a| a.route == route).count()));
        self.areas.clear();
        Ok(())
    }

    /// The picked section's fields, colours and actions.
    pub(super) fn piece_editor(&mut self, ui: &mut egui::Ui) {
        let Some(piece) = self.designer.piece else { return };
        let Some((kind, what)) = self.piece_words(piece) else {
            self.designer.piece = None;
            return;
        };
        let mut result: Option<Result<(), String>> = None;
        egui::Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(6.0).corner_radius(4.0).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(kind);
                ui.label(&what);
                ui.weak(self.piece_place(piece));
            });
            let mut held = false;
            let drag = |ui: &mut egui::Ui, held: &mut bool, value: &mut f32, speed: f64, range: std::ops::RangeInclusive<f32>, suffix: &str| {
                *held |= crate::fields::resettable(ui, &mut *value, |v| egui::DragValue::new(v).speed(speed).range(range).suffix(suffix)).dragged();
            };
            match piece {
                Piece::Paint(route, i) => {
                    let Some(was) = self.paint_of(route, i).cloned() else { return };
                    let mut now = was.clone();
                    let width = self.piece_area(piece).and_then(|area| self.area_half_width(&area)).unwrap_or(self.doc.layout.width / 2.0) * (was.right - was.left);
                    fields(ui, ("piece_paint", route, i), |ui| {
                        ui.label("Along").on_hover_text("Where it starts and ends along the road");
                        ui.horizontal(|ui| {
                            drag(ui, &mut held, &mut now.from, 1.0, 0.0..=now.to - 1.0, "");
                            ui.label("–");
                            drag(ui, &mut held, &mut now.to, 1.0, now.from + 1.0..=1.0e6, "");
                        });
                        ui.end_row();
                        ui.label("Across").on_hover_text("Its left and right edges across the road: −1 is the road's left edge, 1 its right edge");
                        ui.horizontal(|ui| {
                            drag(ui, &mut held, &mut now.left, 0.01, -1.0..=now.right - 0.01, "");
                            ui.label("–");
                            drag(ui, &mut held, &mut now.right, 0.01, now.left + 0.01..=1.0, "");
                        });
                        ui.end_row();
                        ui.label("Texture").on_hover_text("Drag a texture from the Textures module onto the 3D view while this area is picked: it replaces this one");
                        ui.label(texture_name(&was.texture));
                        ui.end_row();
                        ui.label("Repeats every").on_hover_text("The size of one repeat of the texture, across and along the road, in units");
                        let mut tile = now.tile.unwrap_or([width.max(1.0), width.max(1.0)]);
                        let before = tile;
                        ui.horizontal(|ui| {
                            drag(ui, &mut held, &mut tile[0], 0.5, 1.0..=100_000.0, " u");
                            ui.label("×");
                            drag(ui, &mut held, &mut tile[1], 0.5, 1.0..=100_000.0, " u");
                        });
                        if tile != before {
                            now.tile = Some(tile);
                        }
                        ui.end_row();
                    });
                    let mut colours = now.adjust.unwrap_or_default();
                    ui.horizontal(|ui| {
                        ui.strong("Colours of this area").on_hover_text("Recolours the texture on this area only. The texture itself is not changed");
                        if ui.add_enabled(!colours.is_identity(), egui::Button::new("Reset").small()).clicked() {
                            colours = Adjust::default();
                        }
                    });
                    held |= adjust_rows(ui, ("piece_paint_adjust", route, i), &mut colours);
                    now.adjust = (!colours.is_identity()).then_some(colours);
                    let changed = now != was;
                    result = self.adjusted("section", held, changed.then_some(move |doc: &mut crate::layout_doc::LayoutDoc| doc.edit_paint(route, i, |p| *p = now)));
                }
                Piece::Use(i) => {
                    let Some(was) = self.doc.layout.design_uses.get(i).cloned() else { return };
                    let mut now = was.clone();
                    let names: Vec<String> = self.doc.layout.designs.iter().map(|d| d.name.clone()).collect();
                    fields(ui, ("piece_use", i), |ui| {
                        ui.label("Along").on_hover_text("Where the design starts and ends along the lap road");
                        ui.horizontal(|ui| {
                            drag(ui, &mut held, &mut now.from, 1.0, 0.0..=now.to - 4.0, "");
                            ui.label("–");
                            drag(ui, &mut held, &mut now.to, 1.0, now.from + 4.0..=1.0e6, "");
                        });
                        ui.end_row();
                        ui.label("Design").on_hover_text("Draw this stretch with another of the track's designs");
                        egui::ComboBox::from_id_salt(("piece_use_design", i)).selected_text(&now.design).show_ui(ui, |ui| {
                            for name in &names {
                                ui.selectable_value(&mut now.design, name.clone(), name);
                            }
                        });
                        ui.end_row();
                    });
                    let mut colours = now.adjust.unwrap_or_default();
                    ui.horizontal(|ui| {
                        ui.strong("Colours on this stretch").on_hover_text("Recolours every texture of the design on this stretch only: the design itself, and its other stretches, stay as they are");
                        if ui.add_enabled(!colours.is_identity(), egui::Button::new("Reset").small()).clicked() {
                            colours = Adjust::default();
                        }
                    });
                    held |= adjust_rows(ui, ("piece_use_adjust", i), &mut colours);
                    now.adjust = (!colours.is_identity()).then_some(colours);
                    let changed = now != was;
                    result = self.adjusted("section", held, changed.then_some(move |doc: &mut crate::layout_doc::LayoutDoc| doc.edit_design_use(i, |u| *u = now)));
                    if let Some(at) = self.doc.layout.designs.iter().position(|d| d.name == was.design)
                        && ui.small_button("Edit the design's meshes").on_hover_text("Its meshes, their places and textures (in the Inspect module); a change there shows on every stretch drawn with it").clicked()
                    {
                        self.designer.selected = Some(at);
                        self.designer.looking = false;
                        self.show_tab(SideTab::Inspect);
                    }
                }
                Piece::Look(_) => {
                    ui.weak("An exact copy of that course's road (its own models and textures). It can be deleted; to change its meshes or colours, add that course's road as a design instead and draw this stretch with it.");
                }
            }
            ui.horizontal(|ui| {
                if !matches!(piece, Piece::Look(_)) {
                    if ui.button("Duplicate").on_hover_text("A copy right after it along the road").clicked() {
                        result = Some(self.duplicate_piece(piece));
                    }
                    let hidden = self.piece_hidden(piece);
                    if ui.button(if hidden { "Show" } else { "Hide" }).on_hover_text("A hidden section stays in the track but is not drawn or built").clicked() {
                        result = Some(self.toggle_piece(piece));
                    }
                }
                if ui.button("🗑 Delete").on_hover_text("Take it off the road (Delete); what was drawn under it shows again").clicked() {
                    result = Some(self.delete_piece(piece));
                }
                if ui.button("Let go").on_hover_text("Pick nothing").clicked() {
                    self.designer.piece = None;
                }
            });
        });
        if let Some(result) = result {
            self.edited(result);
        }
    }

    /// The Sections module.
    pub(super) fn sections_tab(&mut self, ui: &mut egui::Ui) {
        if self.mode != super::commands::Mode::Texture {
            ui.weak("What the road is drawn with, section by section. Sections are picked and marked in the 3D view in Texture mode.");
            if ui.button("Texture mode (F6)").clicked() {
                self.set_mode(super::commands::Mode::Texture);
            }
            ui.add_space(4.0);
        }
        let pieces = self.pieces();
        let layout = &self.doc.layout;
        let plain = match (&layout.road_texture, &layout.barrier_texture) {
            (None, None) => "the template's own road and barriers".to_string(),
            (road, barrier) => format!("road: {} · barriers: {}", road.as_ref().map_or("the template's".into(), texture_name), barrier.as_ref().map_or("the template's".into(), texture_name)),
        };
        ui.horizontal_wrapped(|ui| {
            ui.strong("Everywhere else");
            ui.weak(format!("the plain road — {plain}"));
        });
        ui.separator();
        // A marked part of plain road becomes a section of its own.
        let marked = self.paint_targets();
        if !marked.is_empty() {
            let what = if self.areas.is_empty() { "the marked stretch".to_string() } else { format!("the {} marked area(s)", marked.len()) };
            if ui.button(format!("Make {what} a section")).on_hover_text("Paints it with the road's present texture, as a section of its own: its colours (hue, saturation, …) can then be changed without touching the rest of the road. A texture dragged onto the road does the same with another texture").clicked() {
                let result = self.paint_marked_as_it_is();
                self.edited(result);
            }
        } else if pieces.is_empty() {
            ui.weak("No sections yet. Mark part of the road (Ctrl+drag an area, or click then Shift+click for a stretch), then drag a texture onto it or press the button that appears here.");
        }
        group(ui, &format!("Sections · {}", pieces.len()), true, |ui| {
            let mut pick = None;
            let mut act: Option<Result<(), String>> = None;
            for piece in &pieces {
                let Some((kind, what)) = self.piece_words(*piece) else { continue };
                let hidden = self.piece_hidden(*piece);
                let colours = match *piece {
                    Piece::Paint(route, i) => self.paint_of(route, i).and_then(|p| p.adjust).is_some(),
                    Piece::Use(i) => self.doc.layout.design_uses.get(i).and_then(|u| u.adjust).is_some(),
                    Piece::Look(_) => false,
                };
                ui.horizontal(|ui| {
                    let text = format!("{kind} · {what}{}", if colours { " · recoloured" } else { "" });
                    let text = if hidden { egui::RichText::new(text).weak().strikethrough() } else { egui::RichText::new(text) };
                    let row = ui.selectable_label(self.designer.piece == Some(*piece), text).on_hover_text("Click: pick it (outlined white in the 3D view). Right-click: more");
                    if row.clicked() {
                        pick = Some((self.designer.piece != Some(*piece)).then_some(*piece));
                    }
                    row.context_menu(|ui| {
                        if !matches!(piece, Piece::Look(_)) {
                            if ui.button("Duplicate").clicked() {
                                act = Some(self.duplicate_piece(*piece));
                                ui.close();
                            }
                            if ui.button(if hidden { "Show" } else { "Hide" }).clicked() {
                                act = Some(self.toggle_piece(*piece));
                                ui.close();
                            }
                        }
                        if ui.button("Delete").clicked() {
                            act = Some(self.delete_piece(*piece));
                            ui.close();
                        }
                    });
                    ui.weak(self.piece_place(*piece));
                });
            }
            if let Some(piece) = pick {
                self.select_piece(piece);
            }
            if let Some(result) = act {
                self.edited(result);
            }
        });
        if self.designer.piece.is_some() {
            ui.add_space(4.0);
            self.piece_editor(ui);
        } else if !pieces.is_empty() {
            ui.weak("Pick a section (here, or click it on the road in Texture mode) to move it, recolour it, give it another texture or design, duplicate or delete it.");
        }
    }
}
