//! The target's actions as the mod's own panel, where the game's list menu
//! does not open ([`crate::list_menu`]): the rows on the dark card the
//! notices use, right of the screen's middle, the chosen one marked with the
//! cyan bar, and the keys under them. Drawn with egui as the notices and the
//! captured NUI pages are; it takes no input (the target's keys stay with
//! `target`).

use sixm_egui::egui::{self, Color32, FontId, Rect, Stroke, vec2};

use super::browser::{INK, CYAN, LINE, MUTE, SOFT};

/// What the panel shows.
#[derive(Clone, Debug, PartialEq)]
pub struct TargetList {
    pub rows: Vec<String>,
    pub selected: usize,
}

const TEXT: f32 = 14.0;
const SMALL: f32 = 12.0;
const ROW: f32 = 30.0;
const PAD: f32 = 10.0;
const ROUND: f32 = 8.0;
const PANEL: Color32 = Color32::from_rgba_premultiplied(24, 17, 44, 240);
const CHOSEN: Color32 = Color32::from_rgb(40, 43, 72);

/// The keys under the rows: the keycaps, then what they do.
const KEYS: [(&[&str], &str); 2] = [(&["Wheel", "Tab"], "choose"), (&["F", "Enter"], "pick")];

/// Where a panel `size` big goes: its left edge a little right of the
/// screen's middle, its middle at the middle's height, always on the screen.
pub fn place(screen: Rect, size: egui::Vec2) -> Rect {
    let margin = 16.0;
    let left = (screen.center().x + screen.width() * 0.08).min(screen.right() - margin - size.x).max(screen.left() + margin);
    let top = (screen.center().y - size.y / 2.0).max(screen.top() + margin);
    Rect::from_min_size(egui::pos2(left, top), size).round()
}

pub fn paint(ui: &egui::Ui, list: &TargetList) {
    if list.rows.is_empty() {
        return;
    }
    let painter = ui.painter();
    let screen = ui.max_rect();
    let text = FontId::proportional(TEXT);
    let small = FontId::proportional(SMALL);
    let widest = (screen.width() * 0.3).clamp(220.0, 380.0);
    let galleys: Vec<_> = list
        .rows
        .iter()
        .map(|r| painter.layout(r.clone(), text.clone(), INK, widest - 2.0 * PAD - 40.0))
        .collect();
    // The keys' line: each cap's text and 14 around it, each word and 16.
    let keys_line: f32 = KEYS
        .iter()
        .map(|(caps, what)| {
            caps.iter().map(|c| painter.layout_no_wrap((*c).to_owned(), small.clone(), SOFT).size().x + 14.0).sum::<f32>()
                + painter.layout_no_wrap((*what).to_owned(), small.clone(), MUTE).size().x
                + 16.0
        })
        .sum();
    // A row: its inset, its text, the index on its right.
    let width = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max) + 64.0;
    let width = width.max(keys_line) + 2.0 * PAD;
    let width = width.clamp(200.0, widest);
    let rows_h: f32 = galleys.iter().map(|g| g.size().y.max(TEXT) + ROW - TEXT).sum();
    let height = PAD + rows_h + PAD + 28.0;
    let rect = place(screen, vec2(width, height));
    let shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(110) };
    painter.add(shadow.as_shape(rect, ROUND));
    painter.rect_filled(rect, ROUND, PANEL);
    painter.rect_stroke(rect, ROUND, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
    let selected = list.selected.min(list.rows.len() - 1);
    let mut y = rect.top() + PAD;
    for (i, galley) in galleys.into_iter().enumerate() {
        let h = galley.size().y.max(TEXT) + ROW - TEXT;
        let row = Rect::from_min_size(egui::pos2(rect.left() + 6.0, y), vec2(rect.width() - 12.0, h));
        if i == selected {
            painter.rect_filled(row, 5.0, CHOSEN);
            let bar = Rect::from_min_size(row.min + vec2(0.0, 5.0), vec2(3.0, h - 10.0));
            painter.rect_filled(bar, 2.0, CYAN);
        }
        let colour = if i == selected { INK } else { SOFT };
        let at = egui::pos2(row.left() + 12.0, row.center().y - galley.size().y / 2.0);
        painter.galley(at, galley, colour);
        let index = format!("{}/{}", i + 1, list.rows.len());
        painter.text(egui::pos2(row.right() - 8.0, row.center().y), egui::Align2::RIGHT_CENTER, index, small.clone(), MUTE);
        y += h;
    }
    // The keys.
    let line = Rect::from_min_max(egui::pos2(rect.left() + PAD, y + PAD / 2.0), egui::pos2(rect.right() - PAD, y + PAD / 2.0 + 1.0));
    painter.rect_filled(line, 0.0, LINE);
    let mut x = rect.left() + PAD;
    let mid = y + PAD / 2.0 + 15.0;
    for (caps, what) in KEYS {
        for cap in caps {
            let g = painter.layout_no_wrap((*cap).to_owned(), small.clone(), SOFT);
            let r = Rect::from_min_size(egui::pos2(x, mid - 9.0), vec2(g.size().x + 10.0, 18.0));
            painter.rect_stroke(r, 4.0, Stroke::new(1.0, MUTE), egui::StrokeKind::Inside);
            painter.galley(egui::pos2(r.left() + 5.0, mid - g.size().y / 2.0), g, SOFT);
            x = r.right() + 4.0;
        }
        let g = painter.layout_no_wrap((*what).to_owned(), small.clone(), MUTE);
        let w = g.size().x;
        painter.galley(egui::pos2(x + 2.0, mid - g.size().y / 2.0), g, MUTE);
        x += w + 14.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_stays_right_of_the_middle_and_on_the_screen() {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1920.0, 1080.0));
        let at = place(screen, vec2(260.0, 120.0));
        assert!(at.left() > 960.0 && at.right() < 1920.0);
        assert!((at.center().y - 540.0).abs() <= 1.0);
        let small = Rect::from_min_size(egui::Pos2::ZERO, vec2(640.0, 360.0));
        let big = place(small, vec2(380.0, 500.0));
        assert!(big.left() >= 16.0 && big.top() >= 16.0, "{big:?}");
    }
}
