//! Number fields with a way back: double-click one to put back the value
//! it had before its last change (a drag, typing, or the arrow keys).

use eframe::egui;

/// Add the number field `widget` makes of `value`; a double-click on it
/// puts back what `value` was before its last change (and ends the typing
/// that the first click started). The response is `changed` then.
pub fn resettable<T: egui::emath::Numeric>(ui: &mut egui::Ui, value: &mut T, widget: impl for<'a> FnOnce(&'a mut T) -> egui::DragValue<'a>) -> egui::Response {
    let pre = value.to_f64();
    let mut response = ui.add(widget(value));
    let id = response.id;
    let (before_key, session_key) = (id.with("gx_before"), id.with("gx_changing"));
    let now = value.to_f64();
    // One change runs while the field is dragged or typed into.
    let changing = ui.data(|d| d.get_temp::<bool>(session_key)).unwrap_or(false);
    if now != pre && !changing {
        ui.data_mut(|d| d.insert_temp(before_key, pre));
    }
    let busy = response.dragged() || response.has_focus();
    ui.data_mut(|d| d.insert_temp(session_key, busy && (changing || now != pre)));
    let double = response.double_clicked() || (response.contains_pointer() && ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary)));
    if double && let Some(before) = ui.data(|d| d.get_temp::<f64>(before_key)) {
        *value = T::from_f64(before);
        ui.data_mut(|d| {
            // The field's own text would be read back when it lets go.
            d.remove_temp::<String>(id);
            d.remove_temp::<f64>(before_key);
            d.insert_temp(session_key, false);
        });
        ui.memory_mut(|m| m.surrender_focus(id));
        response.mark_changed();
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, value: &mut f32, events: Vec<egui::Event>) -> egui::Rect {
        let mut rect = egui::Rect::NOTHING;
        let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), ..Default::default() };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                rect = resettable(ui, value, |v| egui::DragValue::new(v).speed(1.0)).rect;
            });
        });
        rect
    }

    fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
    }

    #[test]
    fn a_double_click_puts_back_the_value_before_the_last_change() {
        let ctx = egui::Context::default();
        let mut value = 280.0_f32;
        let rect = frame(&ctx, &mut value, vec![]);
        let at = rect.center();
        // Dragged from 280 to 300.
        frame(&ctx, &mut value, vec![egui::Event::PointerMoved(at), press(at, true)]);
        for k in 1..=4 {
            frame(&ctx, &mut value, vec![egui::Event::PointerMoved(at + egui::vec2(5.0 * k as f32, 0.0))]);
        }
        frame(&ctx, &mut value, vec![press(at + egui::vec2(20.0, 0.0), false)]);
        assert!(value > 290.0, "dragged: {value}");
        frame(&ctx, &mut value, vec![]);
        // Double-click: back to 280, and it stays there.
        frame(&ctx, &mut value, vec![egui::Event::PointerMoved(at), press(at, true), press(at, false)]);
        frame(&ctx, &mut value, vec![press(at, true), press(at, false)]);
        for _ in 0..3 {
            frame(&ctx, &mut value, vec![]);
        }
        assert_eq!(value, 280.0);
    }
}
