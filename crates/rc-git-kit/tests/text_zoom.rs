//! The text zoom level: steps, bounds, and the snap a saved value gets.

use rc_git_kit::text_zoom::{MAX, MIN, STEP, TextZoom};

#[test]
fn actual_size_is_the_default_and_scales_by_one() {
    assert_eq!(TextZoom::default(), TextZoom::ACTUAL_SIZE);
    assert_eq!(TextZoom::ACTUAL_SIZE.percent(), 100);
    assert!((TextZoom::ACTUAL_SIZE.scale() - 1.).abs() < f32::EPSILON);
}

#[test]
fn each_step_moves_ten_percent() {
    let larger = TextZoom::ACTUAL_SIZE.zoomed_in();
    assert_eq!(larger.percent(), 100 + STEP);
    assert!((larger.scale() - 1.1).abs() < 1e-6);
    assert_eq!(TextZoom::ACTUAL_SIZE.zoomed_out().percent(), 100 - STEP);
    assert_eq!(larger.zoomed_out(), TextZoom::ACTUAL_SIZE);
}

#[test]
fn zoom_stops_at_the_bounds() {
    let mut zoom = TextZoom::ACTUAL_SIZE;
    for _ in 0..50 {
        zoom = zoom.zoomed_in();
    }
    assert_eq!(zoom.percent(), MAX);
    assert_eq!(zoom.zoomed_in().percent(), MAX);
    for _ in 0..50 {
        zoom = zoom.zoomed_out();
    }
    assert_eq!(zoom.percent(), MIN);
    assert_eq!(zoom.zoomed_out().percent(), MIN);
}

#[test]
fn from_percent_clamps_and_snaps_to_a_step() {
    assert_eq!(TextZoom::from_percent(-20).percent(), MIN);
    assert_eq!(TextZoom::from_percent(10_000).percent(), MAX);
    assert_eq!(TextZoom::from_percent(114).percent(), 110);
    assert_eq!(TextZoom::from_percent(115).percent(), 120);
    assert_eq!(TextZoom::from_percent(150).percent(), 150);
}
