//! The Groova cats are drawn at the widget's scale. No avatar uploads or image URLs.
use crate::jam::{Mood, Profile};
use crate::theme;
use egui::{Color32, Rect, Shape, Stroke, Ui, vec2};

pub(super) const COLORS: [Color32; 8] = [
    Color32::from_rgb(189, 251, 97), Color32::from_rgb(255, 149, 192),
    Color32::from_rgb(146, 203, 255), Color32::from_rgb(196, 163, 255),
    Color32::from_rgb(255, 198, 104), Color32::from_rgb(101, 233, 208),
    Color32::from_rgb(255, 135, 117), Color32::from_rgb(244, 235, 213),
];

pub(super) fn paint(ui: &Ui, rect: Rect, profile: &Profile, mood: Option<Mood>, playing: bool) {
    if !ui.is_rect_visible(rect) { return; }
    let p = ui.painter();
    let beat = if playing && !theme::anim_off() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
        (ui.input(|i| i.time) * 10.0).sin() as f32
    } else { 0.0 };
    let scale = rect.width() / 100.0;
    let center = rect.center() + vec2(0.0, 3.5 * beat * scale);
    let (sin, cos) = (-0.12 + beat * 0.13).sin_cos();
    let at = |x: f32, y: f32| center + vec2(x * cos - y * sin, x * sin + y * cos) * scale;
    let color = COLORS.get(profile.color as usize).copied().unwrap_or(COLORS[0]);
    let ink = Color32::from_rgb(23, 22, 32);
    let cream = Color32::from_rgb(255, 249, 232);
    let pink = Color32::from_rgb(255, 132, 167);
    let (fur, eyes) = match profile.cat {
        1 => (cream, ink),
        2 => (Color32::from_rgb(247, 155, 69), ink),
        3 => (Color32::from_rgb(98, 91, 126), cream),
        _ => (ink, cream),
    };
    let dot = |x, y, r: f32, c| { p.circle_filled(at(x, y), r * scale, c); };
    let poly = |points: &[(f32, f32)], c| {
        p.add(Shape::convex_polygon(points.iter().map(|&(x,y)| at(x,y)).collect(), c, Stroke::NONE));
    };
    p.circle_filled(rect.center(), 50.0 * scale, color);
    p.circle_stroke(at(0.0, 1.0), 35.0 * scale, Stroke::new(5.0 * scale, ink));
    for side in [-1.0, 1.0] {
        poly(&[(side * 30.0, -31.0), (side * 5.0, -16.0), (side * 30.0, 5.0)], fur);
        poly(&[(side * 26.0, -24.0), (side * 15.0, -15.0), (side * 26.0, -5.0)], pink);
    }
    dot(0.0, 6.0, 29.0, fur);
    if profile.cat == 2 {
        for x in [-8.0, 0.0, 8.0] {
            poly(&[(x - 3.0, -20.0), (x + 3.0, -20.0), (x, -9.0)], Color32::from_rgb(179, 84, 37));
        }
    } else if profile.cat == 3 {
        dot(0.0, 17.0, 11.0, ink);
    }
    for side in [-1.0, 1.0] {
        let x = 12.0 * side;
        let cup = Rect::from_center_size(at(35.0 * side, 6.0), vec2(15.0, 27.0) * scale);
        p.rect_filled(cup, 7.0 * scale, ink);
        p.rect_filled(cup.shrink(3.0 * scale), 5.0 * scale, color);
        match mood {
            Some(Mood::Love) => {
                dot(x - 3.0, 1.0, 4.5, pink);
                dot(x + 3.0, 1.0, 4.5, pink);
                poly(&[(x - 7.0, 3.0), (x, 11.0), (x + 7.0, 3.0)], pink);
            }
            Some(Mood::Wow) => {
                dot(x, 3.0, 6.0, cream);
                dot(x, 3.0, 3.5, ink);
            }
            Some(Mood::Happy) => {
                p.add(Shape::line(vec![at(x - 5.0, 6.0), at(x, 0.0), at(x + 5.0, 6.0)], Stroke::new(4.0 * scale, eyes)));
            }
            None if playing => {
                p.add(Shape::line(vec![at(x - 5.0, 2.0), at(x, 6.0), at(x + 5.0, 2.0)], Stroke::new(3.5 * scale, eyes)));
            }
            None => dot(x, 3.0, 3.8, eyes),
        }
        dot(18.0 * side, 12.0, 3.0, pink);
    }
    if mood == Some(Mood::Wow) {
        dot(0.0, 16.0, 5.0, eyes);
    } else {
        poly(&[(-8.0, 13.0), (8.0, 13.0), (3.0, 20.0), (-3.0, 20.0)], eyes);
        dot(0.0, 19.0, 3.4, pink);
    }
}
