//! The pieces the editor's panels are made of. A panel is put together from
//! these instead of working out heights and widths by hand, so it keeps its
//! shape at every size:
//!
//! - [`fill`] / [`bounded`]: contents that never push their panel wider;
//! - [`fold`]: a section header that opens and closes;
//! - [`body_and_footer`]: a list with a pane under it, the pane measured, not
//!   guessed, and its canvas resizable;
//! - [`card`]: a framed box with a title and what it is for;
//! - [`cell`]: a form's cell whose controls wrap;
//! - [`split`]: two panes with a handle between them;
//! - [`tiles`]: a grid of pictures that wraps and only draws what is visible;
//! - [`wheel`]: the wheel for a canvas that zooms;
//! - [`chip`] / [`chips`]: rows of small on/off choices.

use eframe::egui;
use egui::{Align, Layout, Pos2, Rect, Sense, Ui, Vec2, pos2, vec2};

/// Room a splitter takes between two panes.
const SPLITTER: f32 = 7.0;

/// Which way two panes lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Side by side; the handle moves left and right.
    Horizontal,
    /// One above the other; the handle moves up and down.
    Vertical,
}

/// Checkboxes and radio buttons whose words stay readable under the pointer:
/// Editorial Black turns them black, for buttons that turn white. Used in place
/// of egui's own, by these names.
pub trait Choices {
    fn choice(&mut self, enabled: bool, widget: impl egui::Widget) -> egui::Response;

    fn check<'a>(&mut self, on: &'a mut bool, words: impl egui::IntoAtoms<'a>) -> egui::Response {
        self.choice(true, egui::Checkbox::new(on, words))
    }

    fn pick<'a>(&mut self, picked: bool, words: impl egui::IntoAtoms<'a>) -> egui::Response {
        self.choice(true, egui::RadioButton::new(picked, words))
    }

    fn pick_value<'a, T: PartialEq>(&mut self, now: &mut T, value: T, words: impl egui::IntoAtoms<'a>) -> egui::Response {
        let mut response = self.pick(*now == value, words);
        if response.clicked() && *now != value {
            *now = value;
            response.mark_changed();
        }
        response
    }
}

impl Choices for Ui {
    fn choice(&mut self, enabled: bool, widget: impl egui::Widget) -> egui::Response {
        let style = self.style().clone();
        let (text, fill) = (style.visuals.text_color(), style.visuals.widgets.inactive.bg_fill);
        let widgets = &mut self.visuals_mut().widgets;
        for state in [&mut widgets.hovered, &mut widgets.active] {
            state.fg_stroke.color = text;
            state.bg_fill = fill;
        }
        let response = self.add_enabled(enabled, widget);
        self.set_style(style);
        response
    }
}

/// Run `add` in exactly `rect`: clipped to it, and without telling the
/// parent how much room the contents would have liked. (A side panel takes
/// the width of its contents for its own; one row that does not wrap would
/// widen it for good.)
pub fn bounded<R>(ui: &mut Ui, salt: impl std::hash::Hash, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = Rect::from_min_max(rect.min, rect.max.max(rect.min));
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(salt).max_rect(rect).layout(Layout::top_down(Align::LEFT)));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    let out = add(&mut child);
    #[cfg(test)]
    overflow::note(&child, rect, "pane");
    out
}

/// [`bounded`] over everything that is left of `ui`.
pub fn fill<R>(ui: &mut Ui, salt: impl std::hash::Hash, add: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = ui.available_rect_before_wrap();
    let out = bounded(ui, salt, rect, add);
    ui.advance_cursor_after_rect(rect);
    out
}

/// A section header: an arrow and `text`; a click opens or closes it.
pub fn fold(ui: &mut Ui, open: &mut bool, text: impl AsRef<str>) -> egui::Response {
    let accent = crate::theme::palette(ui.ctx()).accent;
    let arrow = if *open { "▾" } else { "▸" };
    let label = egui::RichText::new(format!("{arrow} {}", text.as_ref())).small().color(accent);
    let response = ui.add(egui::Button::selectable(false, label).truncate());
    if response.clicked() {
        *open = !*open;
    }
    response
}

/// [`fold`] with more on the same line, laid from the right end inwards.
pub fn fold_row(ui: &mut Ui, open: &mut bool, text: impl AsRef<str>, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            right(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| fold(ui, open, text));
        });
    });
}

/// A framed box with a title, a line saying what it is for, and `body`.
pub fn card(ui: &mut Ui, title: &str, why: &str, body: impl FnOnce(&mut Ui)) {
    let pal = crate::theme::palette(ui.ctx());
    let frame = egui::Frame::NONE
        .fill(pal.panel)
        .stroke(egui::Stroke::new(1.0_f32, pal.border))
        .corner_radius(egui::CornerRadius::same(pal.radius))
        .inner_margin(egui::Margin::same(14));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        #[cfg(test)]
        let room = ui.max_rect();
        ui.label(egui::RichText::new(title).strong());
        if !why.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(why).small().weak()).wrap());
        }
        ui.add_space(8.0);
        body(ui);
        #[cfg(test)]
        overflow::note(ui, room, title);
    });
    ui.add_space(10.0);
}

/// A small on/off choice; true when clicked.
pub fn chip(ui: &mut Ui, on: bool, text: &str) -> bool {
    ui.selectable_label(on, egui::RichText::new(text).small()).clicked()
}

/// A wrapping row of choices of which one or none is `picked`: a click picks
/// one, a click on the picked one lets go of it. True when it changed.
pub fn chips<'a, T: Copy + PartialEq>(ui: &mut Ui, picked: &mut Option<T>, choices: impl IntoIterator<Item = (T, &'a str)>) -> bool {
    let before = *picked;
    ui.horizontal_wrapped(|ui| {
        for (value, name) in choices {
            let on = *picked == Some(value);
            if chip(ui, on, name) {
                *picked = (!on).then_some(value);
            }
        }
    });
    *picked != before
}

/// The handle between two panes, in `rect`; returns how far it was dragged.
fn splitter(ui: &Ui, id: egui::Id, axis: Axis, rect: Rect) -> f32 {
    let pal = crate::theme::palette(ui.ctx());
    let response = ui.interact(rect, id, Sense::drag());
    let active = response.hovered() || response.dragged();
    let (cursor, line, delta) = match axis {
        Axis::Horizontal => (egui::CursorIcon::ResizeHorizontal, [rect.center_top(), rect.center_bottom()], response.drag_delta().x),
        Axis::Vertical => (egui::CursorIcon::ResizeVertical, [rect.left_center(), rect.right_center()], response.drag_delta().y),
    };
    if active {
        ui.ctx().set_cursor_icon(cursor);
    }
    let stroke = if active { egui::Stroke::new(2.0_f32, pal.accent) } else { egui::Stroke::new(1.0_f32, pal.border) };
    ui.painter().line_segment(line, stroke);
    if response.dragged() { delta } else { 0.0 }
}

/// Two panes that fill `ui`, the first taking `share` (0–1) of it; neither
/// gets smaller than `least`. Returns the share after a drag of the handle.
pub fn split<S>(
    ui: &mut Ui,
    salt: &str,
    axis: Axis,
    share: f32,
    least: [f32; 2],
    state: &mut S,
    first: impl FnOnce(&mut S, &mut Ui),
    second: impl FnOnce(&mut S, &mut Ui),
) -> f32 {
    let whole = ui.available_rect_before_wrap();
    let length = match axis {
        Axis::Horizontal => whole.width(),
        Axis::Vertical => whole.height(),
    };
    let room = (length - SPLITTER).max(1.0);
    // (Where there is no room for both, they share what there is.)
    let limit = |size: f32| if least[0] + least[1] >= room { room * least[0] / (least[0] + least[1]) } else { size.clamp(least[0], room - least[1]) };
    let size = limit(room * share);
    let cut = |at: f32| match axis {
        Axis::Horizontal => whole.split_left_right_at_x(whole.left() + at),
        Axis::Vertical => whole.split_top_bottom_at_y(whole.top() + at),
    };
    let (before, after) = (cut(size), cut(size + SPLITTER));
    let handle = before.1.intersect(after.0);
    bounded(ui, (salt, "first"), before.0, |ui| first(state, ui));
    bounded(ui, (salt, "second"), after.1, |ui| second(state, ui));
    let delta = splitter(ui, ui.id().with((salt, "handle")), axis, handle);
    ui.advance_cursor_after_rect(whole);
    if delta == 0.0 { share } else { limit(size + delta) / room }
}

/// How a pane under a list is sized.
#[derive(Clone, Copy, Debug)]
pub struct Footer {
    /// The height its canvas should have.
    pub canvas: f32,
    /// The least its canvas gets.
    pub canvas_min: f32,
    /// What the list keeps at least.
    pub body_min: f32,
}

/// A list (`body`) with a pane (`footer`) under it, filling `ui`. The footer
/// is given its canvas' height and says whether it drew the canvas (not when
/// folded); everything else in it is measured, so rows that wrap in a narrow
/// panel make room for themselves. Returns the canvas height after a drag of
/// the handle.
pub fn body_and_footer<S>(
    ui: &mut Ui,
    salt: &str,
    footer: Footer,
    state: &mut S,
    body: impl FnOnce(&mut S, &mut Ui),
    pane: impl FnOnce(&mut S, &mut Ui, f32) -> bool,
) -> f32 {
    let whole = ui.available_rect_before_wrap();
    let key = ui.id().with((salt, "footer"));
    // The footer without its canvas, and whether that was drawn, as last seen.
    let (around, drawn) = ui.data(|d| d.get_temp::<(f32, bool)>(key)).unwrap_or((90.0, true));
    let most = (whole.height() - SPLITTER - footer.body_min).max(0.0);
    let canvas_most = (most - around).max(footer.canvas_min);
    let canvas = footer.canvas.clamp(footer.canvas_min, canvas_most);
    let height = (around + if drawn { canvas } else { 0.0 }).min(most);
    let (above, below) = whole.split_top_bottom_at_y(whole.bottom() - height);
    let (above, handle) = above.split_top_bottom_at_y(above.bottom() - SPLITTER);

    bounded(ui, (salt, "body"), above, |ui| body(state, ui));
    let (measured, has_canvas) = bounded(ui, (salt, "pane"), below, |ui| {
        // (Scrolls only where the panel is too low for it.)
        let out = egui::ScrollArea::vertical().id_salt(salt).max_height(height).auto_shrink([false, true]).show(ui, |ui| pane(state, ui, canvas));
        (out.content_size.y, out.inner)
    });
    let now = (measured - if has_canvas { canvas } else { 0.0 }, has_canvas);
    if (now.0 - around).abs() > 0.5 || now.1 != drawn {
        ui.data_mut(|d| d.insert_temp(key, now));
        ui.ctx().request_discard("a footer changed its height");
        ui.ctx().request_repaint();
    }
    let delta = if has_canvas { splitter(ui, key.with("handle"), Axis::Vertical, handle) } else { 0.0 };
    ui.advance_cursor_after_rect(whole);
    if delta == 0.0 { footer.canvas } else { (canvas - delta).clamp(footer.canvas_min, canvas_most) }
}

/// Where across the road, -1 to +1 (never "-0.00").
pub fn across(at: f32) -> String {
    format!("{:+.2}", (at * 100.0).round() / 100.0 + 0.0)
}

const DIALOGS: &str = "gx_dialogs";
const CLOSING: &str = "gx_dialog_closing";

/// (Not the title alone: a window's old place is remembered by its id.)
fn dialog_id(title: &'static str) -> egui::Id {
    egui::Id::new(("gx_dialog", title))
}

/// A window that is opened, used and closed again: in the middle at first,
/// without a fold, and Esc closes it (the topmost first; see [`escape`]).
pub fn dialog<'a>(ctx: &egui::Context, title: &'static str, open: &'a mut bool) -> egui::Window<'a> {
    let id = dialog_id(title);
    let frame = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        if d.get_temp::<egui::Id>(egui::Id::new(CLOSING)) == Some(id) {
            d.remove::<egui::Id>(egui::Id::new(CLOSING));
            *open = false;
        }
        if *open {
            let shown = d.get_temp_mut_or_default::<Vec<(egui::Id, u64)>>(egui::Id::new(DIALOGS));
            shown.retain(|(other, _)| *other != id);
            shown.push((id, frame));
        }
    });
    egui::Window::new(title).id(id).open(open).collapsible(false).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center())
}

/// This frame Esc means something in the dialog `title` itself.
pub fn keeps_escape(ctx: &egui::Context, title: &'static str) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<(egui::Id, u64)>>(egui::Id::new(DIALOGS)).retain(|(id, _)| *id != dialog_id(title)));
}

/// Called first in every frame: Esc goes to the topmost dialog, if there is
/// one, and to nothing behind it.
pub fn escape(ctx: &egui::Context) {
    if !ctx.input(|i| i.key_pressed(egui::Key::Escape)) || egui::Popup::is_any_open(ctx) {
        return;
    }
    let now = ctx.cumulative_pass_nr();
    let shown = ctx.data(|d| d.get_temp::<Vec<(egui::Id, u64)>>(egui::Id::new(DIALOGS))).unwrap_or_default();
    let shown = |id: egui::Id| shown.iter().any(|(other, at)| *other == id && at + 2 > now);
    let top = ctx.memory(|m| m.layer_ids().filter(|layer| shown(layer.id)).last());
    if let Some(top) = top {
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(CLOSING), top.id));
    }
}

/// A panel's row of tabs, set small and close so that they stay on one line.
pub fn tabs<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.spacing_mut().button_padding.x = 5.0;
        ui.style_mut().override_text_style = Some(egui::TextStyle::Small);
        ui.horizontal_wrapped(add).inner
    })
    .inner
}

/// One cell of a form's grid whose controls go on to a second line when
/// they do not fit. (A wrapped row straight in a grid starts at the cell's
/// middle and runs over the row below.)
pub fn cell<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| ui.horizontal_wrapped(add).inner).inner
}

/// `count` tiles of `size` in rows that wrap at the panel's edge. `tile` is
/// called with the rectangle of each one that is on screen.
pub fn tiles(ui: &mut Ui, count: usize, size: Vec2, mut tile: impl FnMut(&mut Ui, usize, Rect)) {
    let gap = 4.0;
    let columns = columns(ui.available_width(), size.x, gap);
    let step = size + Vec2::splat(gap);
    let rows = count.div_ceil(columns);
    // (The width asked for is the width there is: a grid cannot widen a panel.)
    let (_, area) = ui.allocate_space(vec2(ui.available_width(), (rows as f32 * step.y - gap).max(0.0)));
    let clip = ui.clip_rect();
    for index in 0..count {
        let min: Pos2 = area.min + vec2((index % columns) as f32 * step.x, (index / columns) as f32 * step.y);
        let rect = Rect::from_min_size(min, size);
        if rect.intersects(clip) {
            tile(ui, index, rect);
        }
    }
}

fn columns(width: f32, tile: f32, gap: f32) -> usize {
    (((width + gap) / (tile + gap)).floor() as usize).max(1)
}

/// How far the wheel turned over a canvas that zooms with it; the page the
/// canvas lies on then stays where it is.
pub fn wheel(ui: &Ui, canvas: &egui::Response) -> f32 {
    if !canvas.hovered() {
        return 0.0;
    }
    ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y))
}

/// A checkerboard, for what is behind transparent pixels.
pub fn checkerboard(painter: &egui::Painter, rect: Rect) {
    const CELL: f32 = 10.0;
    painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(38, 40, 48));
    let (columns, rows) = ((rect.width() / CELL).ceil() as usize, (rect.height() / CELL).ceil() as usize);
    for row in 0..rows {
        for column in (row % 2..columns).step_by(2) {
            let min = rect.min + vec2(column as f32, row as f32) * CELL;
            painter.rect_filled(Rect::from_min_max(min, (min + Vec2::splat(CELL)).min(rect.max)), 0.0, egui::Color32::from_rgb(56, 60, 70));
        }
    }
}

/// The smallest rectangle of `aspect` (width over height) round the middle of
/// `rect` that covers it all.
pub fn cover(rect: Rect, aspect: f32) -> Rect {
    let size = if rect.width() > rect.height() * aspect { egui::vec2(rect.width(), rect.width() / aspect) } else { egui::vec2(rect.height() * aspect, rect.height()) };
    Rect::from_center_size(rect.center(), size)
}

/// The largest rectangle of `aspect` (width over height) in the middle of `rect`.
pub fn fit(rect: Rect, aspect: f32) -> Rect {
    let room = rect.size().max(Vec2::splat(1.0));
    let size = if aspect >= room.x / room.y { vec2(room.x, (room.x / aspect).max(1.0)) } else { vec2((room.y * aspect).max(1.0), room.y) };
    Rect::from_center_size(rect.center(), size)
}

/// All of a texture.
pub const WHOLE: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

/// What did not fit, for the tests that try every panel at every size.
#[cfg(test)]
pub mod overflow {
    use super::*;

    fn key() -> egui::Id {
        egui::Id::new("gx_kit_overflow")
    }

    pub(super) fn note(ui: &Ui, rect: Rect, what: &str) {
        let over = ui.min_rect().right() - rect.right();
        if over > 1.0 {
            ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Vec<(String, f32)>>(key()).push((format!("{what} {:?} in {rect:?}", ui.id()), over)));
        }
    }

    /// What has overflowed since this was last asked.
    pub fn take(ctx: &egui::Context) -> Vec<(String, f32)> {
        ctx.data_mut(|d| d.remove_temp(key())).unwrap_or_default()
    }
}

/// Lines of help at the top of a 3D view, painted: a widget there would take
/// the view's clicks. What is under it is still seen.
pub fn view_note(painter: &egui::Painter, rect: egui::Rect, lines: Vec<(String, egui::FontId, egui::Color32)>) {
    let pal = crate::theme::palette(painter.ctx());
    let widest = (rect.width() - 40.0).max(80.0);
    let galleys: Vec<_> = lines.into_iter().map(|(text, font, color)| painter.layout(text, font, color, widest)).collect();
    let width = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
    let height: f32 = galleys.iter().map(|g| g.size().y + 2.0).sum();
    let mut at = rect.center_top() + egui::vec2(-width / 2.0, 14.0);
    painter.rect_filled(egui::Rect::from_min_size(at, egui::vec2(width, height)).expand(6.0), pal.corners(), pal.shade.gamma_multiply(0.7));
    for galley in galleys {
        let down = galley.size().y + 2.0;
        painter.galley(at, galley, pal.muted);
        at.y += down;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_closes_the_topmost_dialog_and_nothing_behind_it() {
        let ctx = egui::Context::default();
        let mut open = [true, false, true];
        let press = |open: &mut [bool; 3], key: bool, hold: bool| {
            let event = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
            let mut left = false;
            let input = egui::RawInput { events: if key { vec![event] } else { vec![] }, ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                escape(ctx);
                left = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                for (open, title) in open.iter_mut().zip(["One", "Two", "Three"]) {
                    if *open {
                        dialog(ctx, title, open).show(ctx, |ui| ui.label(title));
                    }
                }
                if hold {
                    keeps_escape(ctx, "Three");
                    keeps_escape(ctx, "One");
                }
            });
            left
        };
        press(&mut open, false, false);
        // (Opened last: on top.)
        open[1] = true;
        press(&mut open, false, false);
        assert!(!press(&mut open, true, false));
        assert_eq!(open, [true, false, true]);
        press(&mut open, false, true);
        assert!(press(&mut open, true, true), "a dialog that needs it gets it");
        assert_eq!(open, [true, false, true]);
        press(&mut open, false, false);
        press(&mut open, true, false);
        press(&mut open, true, false);
        assert_eq!(open, [false; 3]);
        press(&mut open, false, false);
        assert!(press(&mut open, true, false), "no dialog: it goes to the tools");
    }


    #[test]
    fn words_of_a_choice_can_be_read_under_the_pointer() {
        for app_theme in crate::theme::AppTheme::ALL {
            let ctx = egui::Context::default();
            crate::theme::apply_theme(&ctx, app_theme);
            let (mut on, mut at) = (true, egui::Pos2::ZERO);
            let mut seen = Vec::new();
            for _ in 0..3 {
                let input = egui::RawInput { events: vec![egui::Event::PointerMoved(at)], ..Default::default() };
                let output = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let before = ui.visuals().widgets.hovered.fg_stroke;
                        let response = ui.check(&mut on, "words");
                        at = response.rect.center();
                        seen.push(response.hovered());
                        assert_eq!(ui.visuals().widgets.hovered.fg_stroke, before, "buttons keep theirs");
                    });
                });
                let back = ctx.style().visuals.panel_fill;
                for shape in &output.shapes {
                    if let egui::Shape::Text(text) = &shape.shape {
                        let color = text.override_text_color.unwrap_or(text.fallback_color);
                        let far = (0..3).map(|k| color[k].abs_diff(back[k])).max().unwrap();
                        assert!(far > 100, "{app_theme:?}: {color:?} on {back:?}");
                    }
                }
            }
            assert_eq!(seen.last(), Some(&true), "the pointer is on it");
        }
    }

    /// egui's own checkbox and radio lose their words under the pointer.
    #[test]
    fn every_choice_is_one_of_ours() {
        fn look(folder: &std::path::Path) {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    look(&path);
                } else if path.file_name().is_some_and(|name| name != "kit.rs") {
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    for own in [".checkbox(", ".radio(", ".radio_value("] {
                        assert!(!text.contains(own), "{}: {own}: use kit::Choices", path.display());
                    }
                }
            }
        }
        look(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
    }

    /// Run `add` in a right side panel of a 1000×`height` window, `frames` times.
    fn in_panel(height: f32, frames: usize, mut add: impl FnMut(&mut Ui)) -> (egui::Context, f32) {
        let ctx = egui::Context::default();
        let mut width = 0.0;
        for _ in 0..frames {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, height))), ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                width = egui::SidePanel::right("p").default_width(300.0).show(ctx, |ui| add(ui)).response.rect.width();
            });
        }
        (ctx, width)
    }

    #[test]
    fn a_row_that_does_not_wrap_cannot_widen_a_filled_panel() {
        let wide = |ui: &mut Ui| {
            ui.allocate_space(vec2(900.0, 10.0));
        };
        let (_, grown) = in_panel(600.0, 4, wide);
        let (ctx, kept) = in_panel(600.0, 4, |ui| fill(ui, "x", wide));
        assert!(grown > 800.0 && kept < 330.0, "{grown} {kept}");
        assert!(!overflow::take(&ctx).is_empty(), "and the tests hear of it");
    }

    #[test]
    fn tiles_wrap_inside_the_panel_and_only_visible_ones_are_drawn() {
        let mut drawn = Vec::new();
        let (_, width) = in_panel(400.0, 3, |ui| {
            drawn.clear();
            let edge = ui.max_rect().right();
            egui::ScrollArea::vertical().show(ui, |ui| {
                tiles(ui, 400, vec2(56.0, 70.0), |_, index, rect| {
                    assert!(rect.right() <= edge + 0.5, "{rect:?} past {edge}");
                    drawn.push(index);
                });
            });
        });
        assert!(width < 330.0, "{width}");
        assert!(drawn.len() > 10 && drawn.len() < 60, "{} of 400 drawn", drawn.len());
        assert_eq!((columns(300.0, 56.0, 4.0), columns(10.0, 56.0, 4.0)), (5, 1));
    }

    #[test]
    fn a_footer_makes_room_for_what_it_holds_at_any_height() {
        for height in [240.0, 400.0, 900.0] {
            let (mut body, mut pane) = (Rect::NOTHING, Rect::NOTHING);
            in_panel(height, 4, |ui| {
                let footer = Footer { canvas: 130.0, canvas_min: 60.0, body_min: 60.0 };
                body_and_footer(ui, "f", footer, &mut (&mut body, &mut pane), |s, ui| *s.0 = ui.max_rect(), |s, ui, canvas| {
                    // Seven rows around the canvas: more than any guess.
                    ui.allocate_space(vec2(100.0, canvas));
                    for _ in 0..7 {
                        ui.label("a row");
                    }
                    *s.1 = ui.min_rect();
                    true
                });
            });
            assert!(body.bottom() <= pane.top() && body.height() >= 59.0, "{height}: {body:?} over {pane:?}");
            if height > 300.0 {
                assert!(pane.bottom() <= height, "{height}: {pane:?} ends below the window");
            }
        }
    }

    #[test]
    fn a_split_keeps_both_panes_usable() {
        for (share, height) in [(0.0, 500.0), (1.0, 500.0), (0.5, 60.0)] {
            let mut heights = (0.0, 0.0);
            in_panel(height, 1, |ui| {
                split(ui, "s", Axis::Vertical, share, [80.0, 100.0], &mut heights, |h, ui| h.0 = ui.max_rect().height(), |h, ui| h.1 = ui.max_rect().height());
            });
            assert!(heights.0 > 10.0 && heights.1 > 10.0, "{share} {height}: {heights:?}");
            assert!(height < 200.0 || (heights.0 >= 79.0 && heights.1 >= 99.0), "{share} {height}: {heights:?}");
        }
    }

    #[test]
    fn a_wrapped_cell_pushes_the_row_below_down() {
        let (mut first, mut below) = (Rect::NOTHING, Rect::NOTHING);
        in_panel(400.0, 4, |ui| {
            egui::Grid::new("g").num_columns(2).show(ui, |ui| {
                ui.label("Fog");
                first = cell(ui, |ui| {
                    for name in ["a long choice", "another long choice", "and one more of them"] {
                        let _ = ui.button(name);
                    }
                    ui.min_rect()
                });
                ui.end_row();
                ui.label("Tint");
                below = ui.button("below").rect;
                ui.end_row();
            });
        });
        assert!(first.height() > 30.0, "it wrapped: {first:?}");
        assert!(below.top() >= first.bottom(), "{below:?} under {first:?}");
    }

    #[test]
    fn a_picture_keeps_its_shape() {
        let room = Rect::from_min_size(Pos2::ZERO, vec2(200.0, 100.0));
        assert_eq!(fit(room, 1.0).size(), vec2(100.0, 100.0));
        assert_eq!(fit(room, 4.0).size(), vec2(200.0, 50.0));
        assert_eq!(fit(room, 0.5).size(), vec2(50.0, 100.0));
    }
}
