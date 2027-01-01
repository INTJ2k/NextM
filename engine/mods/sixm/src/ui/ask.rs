//! A question of FasterMP's own over the game: may something a server's
//! script asked for be opened outside it (`discord.invite`), or may its page
//! reach the internet (`RequestNuiNetwork`)? Drawn here,
//! never by a page, and answered with the player's own mouse (Esc says no):
//! nothing a page or a script can press.

use sixm_egui::egui::{self, Color32, RichText, Stroke, vec2};

use super::browser::{INK, CYAN, LINE2, MUTE};

/// Draws it in the middle of the screen: `title` with `note` under it, and Yes
/// and No. The answer, once one was clicked. Neither can be pressed until
/// `armed`, so a click meant for what was there before answers nothing.
pub fn show(ui: &egui::Ui, title: &str, note: &str, armed: bool) -> Option<bool> {
    let context = ui.ctx();
    // Everything behind it darker, so it is seen whose question this is.
    context
        .layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("sixm-ask-shade")))
        .rect_filled(ui.max_rect(), 0.0, Color32::from_black_alpha(150));
    let mut answer = None;
    egui::Area::new(egui::Id::unique("sixm-ask"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(context, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgb(17, 20, 24))
                .stroke(Stroke::new(1.0, LINE2))
                .corner_radius(8)
                .inner_margin(egui::Margin::same(22))
                .show(ui, |ui| {
                    ui.set_width(460.0);
                    ui.label(RichText::new("NextM").size(13.0).color(CYAN).strong());
                    ui.add_space(4.0);
                    ui.label(RichText::new(title).size(20.0).color(INK));
                    ui.add_space(4.0);
                    ui.label(RichText::new(note).size(14.0).color(MUTE));
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        for (text, yes) in [("Yes", true), ("No", false)] {
                            let button = egui::Button::new(RichText::new(text).size(16.0)).min_size(vec2(110.0, 34.0));
                            if ui.add_enabled(armed, button).clicked() {
                                answer = Some(yes);
                            }
                        }
                    });
                });
        });
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    const TITLE: &str = "Open discord.gg/abc in your browser?";

    struct Screen {
        context: egui::Context,
        time: f64,
    }
    impl Screen {
        fn frame(&mut self, events: Vec<egui::Event>, armed: bool) -> (Option<bool>, egui::FullOutput) {
            self.time += 0.02;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1920.0, 1080.0))),
                time: Some(self.time),
                events,
                focused: true,
                ..Default::default()
            };
            let mut answer = None;
            let mut out = self.context.run_ui(raw, |ui| answer = show(ui, TITLE, "The server asks.", armed));
            out.textures_delta.clear();
            (answer, out)
        }
    }
    fn find(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.size() / 2.0),
            egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, text)),
            _ => None,
        }
    }

    #[test]
    fn only_a_click_once_armed_answers() {
        let mut screen = Screen { context: egui::Context::default(), time: 0.0 };
        for _ in 0..3 {
            assert_eq!(screen.frame(vec![], true).0, None, "nothing answers by itself");
        }
        let (_, out) = screen.frame(vec![], true);
        let place = |text| out.shapes.iter().find_map(|s| find(&s.shape, text)).expect(text);
        assert!(place(TITLE).y < place("Yes").y, "the address is above the buttons");
        let mut click = |at, pressed_armed, let_go_armed| {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            screen.frame(vec![egui::Event::PointerMoved(at)], pressed_armed);
            let first = screen.frame(vec![button(true)], pressed_armed).0;
            first.or(screen.frame(vec![button(false)], let_go_armed).0)
        };
        let (yes, no) = (place("Yes"), place("No"));
        assert_eq!(click(yes, false, false), None, "too early");
        assert_eq!(click(yes, false, true), None, "pressed before it was armed");
        assert_eq!(click(egui::pos2(5.0, 5.0), true, true), None, "beside it");
        assert_eq!(click(yes, true, true), Some(true));
        assert_eq!(click(no, true, true), Some(false));
        // Enter and Space say nothing: a script can time the question to them.
        for key in [egui::Key::Enter, egui::Key::Space] {
            let press = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
            assert_eq!(screen.frame(vec![press], true).0, None);
        }
    }
}
