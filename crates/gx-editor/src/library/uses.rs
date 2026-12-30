//! What can be done with a model or a texture of the library. Each use is
//! one row of a table here; every right-click menu and every row of buttons
//! is made from the table, so a new use shows up in all of them.

use super::*;

/// One thing to do with an item of the library.
struct Use<T: 'static> {
    /// In a menu.
    name: &'static str,
    /// On a button in a preview.
    short: &'static str,
    about: &'static str,
    /// Whether it can be done now.
    ready: fn(&LibraryContext) -> bool,
    /// Whether it is what the brush holds just now.
    armed: fn(&LibraryContext, &T) -> bool,
    action: fn(T) -> LibraryAction,
}

const MODEL_USES: &[Use<Asset>] = &[
    Use {
        name: "✏ Equip stamp brush (B)",
        short: "Stamp (B)",
        about: "Stamp brush: each click in the 3D view places a copy ([ ] rotate, - = scale, A align, R randomize)",
        ready: |_| true,
        armed: |track, asset| track.equipped_model.as_ref() == Some(asset),
        action: LibraryAction::EquipStamp,
    },
    Use {
        name: "Place at cursor",
        short: "Place",
        about: "Place one copy at the cursor / road",
        ready: |_| true,
        armed: |_, _| false,
        action: LibraryAction::PlaceModel,
    },
    Use {
        name: "Swap selected objects",
        short: "Swap",
        about: "Replace the selected objects with this model",
        ready: |track| track.has_selected_objects,
        armed: |_, _| false,
        action: LibraryAction::SwapSelectedModels,
    },
];

const TEXTURE_USES: &[Use<TextureDrag>] = &[
    Use {
        name: "✏ Equip paint brush (B)",
        short: "Brush (B)",
        about: "Paint brush: click on the road in the 3D view to paint with this texture",
        ready: |_| true,
        armed: |track, texture| track.equipped_texture.as_ref() == Some(texture),
        action: LibraryAction::EquipPaintBrush,
    },
    Use {
        name: "Apply to road",
        short: "Road",
        about: "Replace this track's main road texture",
        ready: |_| true,
        armed: |_, _| false,
        action: LibraryAction::ApplyRoadTexture,
    },
    Use {
        name: "Apply to barriers",
        short: "Barriers",
        about: "Replace this track's barrier texture",
        ready: |_| true,
        armed: |_, _| false,
        action: LibraryAction::ApplyBarrierTexture,
    },
    Use {
        name: "Apply to selected mesh",
        short: "Mesh",
        about: "Apply to the mesh picked in the road look's preview",
        ready: |track| track.has_selected_mesh,
        armed: |_, _| false,
        action: LibraryAction::ApplySelectedMeshTexture,
    },
    Use {
        name: "Paint marked stretch",
        short: "Stretch",
        about: "Paint across the stretch marked on the timeline",
        ready: |track| track.has_marked_stretch,
        armed: |_, _| false,
        action: LibraryAction::PaintMarkedStretch,
    },
];

fn menu<T: Clone>(ui: &mut egui::Ui, uses: &[Use<T>], item: &T, track: &LibraryContext) -> Option<LibraryAction> {
    let mut chosen = None;
    for u in uses {
        if ui.add_enabled((u.ready)(track), egui::Button::new(u.name)).on_hover_text(u.about).clicked() {
            chosen = Some((u.action)(item.clone()));
            ui.close();
        }
    }
    chosen
}

fn buttons<T: Clone>(ui: &mut egui::Ui, uses: &[Use<T>], item: &T, track: &LibraryContext) -> Option<LibraryAction> {
    let mut chosen = None;
    for u in uses {
        let button = egui::Button::new(egui::RichText::new(u.short).small()).small().selected((u.armed)(track, item));
        if ui.add_enabled((u.ready)(track), button).on_hover_text(u.about).clicked() {
            chosen = Some((u.action)(item.clone()));
        }
    }
    chosen
}

/// A venue's own backdrop or creature: to look at, a track cannot place it.
fn look_only(item: &Dragged) -> bool {
    matches!(item, Dragged::Model(Asset::Retail { stage: 0, .. }))
}

impl AssetLibrary {
    /// The right-click menu of a model or a texture, wherever it is listed.
    pub(super) fn item_menu(&mut self, ui: &mut egui::Ui, item: &Dragged, desk: &mut Desk) {
        if look_only(item) {
            ui.weak("To look at only");
            return;
        }
        let chosen = match item {
            Dragged::Model(asset) => menu(ui, MODEL_USES, asset, desk.track),
            Dragged::Texture(texture) => {
                if let Some(part) = self.selected_part {
                    if ui.button(format!("Show on part {} of the previewed model", part + 1)).clicked() {
                        self.select(item);
                        self.replace_part(texture);
                        ui.close();
                    }
                    ui.separator();
                }
                menu(ui, TEXTURE_USES, texture, desk.track)
            }
        };
        self.chose(item, chosen, desk);
        ui.separator();
        if ui.button("✏ Name and tags…").on_hover_text("Under its preview").clicked() {
            self.select(item);
            self.naming = Some(Self::name_it(item));
            ui.close();
        }
        if ui.button(if self.is_favorite(item) { "Remove from favorites" } else { "★ Add to favorites" }).clicked() {
            self.toggle_favorite(ui.ctx(), item);
            ui.close();
        }
    }

    /// The buttons under a preview.
    pub(super) fn item_buttons(&mut self, ui: &mut egui::Ui, item: &Dragged, desk: &mut Desk) {
        self.naming_fields(ui, item);
        if look_only(item) {
            ui.weak("To look at only: a track cannot place this one.");
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let chosen = match item {
                Dragged::Model(asset) => buttons(ui, MODEL_USES, asset, desk.track),
                Dragged::Texture(texture) => {
                    if let Some(part) = self.selected_part
                        && ui.small_button(format!("Part {}", part + 1)).on_hover_text("Show this texture on the selected part of the previewed model").clicked()
                    {
                        self.replace_part(texture);
                    }
                    buttons(ui, TEXTURE_USES, texture, desk.track)
                }
            };
            self.chose(item, chosen, desk);
        });
    }

    fn chose(&mut self, item: &Dragged, action: Option<LibraryAction>, desk: &mut Desk) {
        if action.is_some() {
            self.note_recent(item);
            desk.out.action = action;
        }
    }

    /// What a click, a double click, a drag and the right button do on a
    /// listed item: show it, put it on the selected part, carry it off, and
    /// open its menu.
    pub(super) fn item_response(&mut self, response: &egui::Response, item: &Dragged, desk: &mut Desk) {
        if response.clicked() {
            self.select(item);
        }
        if response.double_clicked()
            && let Dragged::Texture(texture) = item
        {
            self.replace_part(texture);
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            self.note_recent(item);
            desk.out.drag = Some(LibraryDrag { item: item.clone(), replace: false });
        }
        response.context_menu(|ui| self.item_menu(ui, item, desk));
    }
}
