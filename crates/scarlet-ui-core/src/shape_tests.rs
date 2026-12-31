use super::*;
use crate::geometry::Size;

const BOUNDS: Rect = Rect::from_xywh(10.0, 20.0, 60.0, 40.0);

#[test]
fn shapes_fit_their_bounds() {
    let (rect, radius) = Circle.outline(BOUNDS).at(Point::new(1.0, 2.0));
    assert_eq!(rect, Rect::from_xywh(21.0, 22.0, 40.0, 40.0));
    assert!(radius >= 20.0 && radius.is_finite());
    let (rect, radius) = Capsule.outline(BOUNDS).at(Point::ZERO);
    assert_eq!(rect, BOUNDS);
    assert!(radius >= 20.0 && radius.is_finite());
    let rounded = |radius| {
        RoundedRectangle::new(radius)
            .outline(BOUNDS)
            .at(Point::ZERO)
    };
    assert_eq!(rounded(8.0), (BOUNDS, 8.0));
    for none in [0.0, -4.0, f32::NAN, f32::NEG_INFINITY] {
        assert_eq!(rounded(none), (BOUNDS, 0.0));
    }
}

#[test]
fn a_circle_contains_what_is_within_its_radius() {
    let square = Rect::from_xywh(10.0, 20.0, 40.0, 40.0);
    let outline = Circle.outline(square);
    let round = RoundedRectangle::new(20.0).outline(square);
    for y in 0..100 {
        for x in 0..100 {
            let point = Point::new(5.25 + x as f32 / 2.0, 15.25 + y as f32 / 2.0);
            let (dx, dy) = (point.x - 30.0, point.y - 40.0);
            let is_inside = dx * dx + dy * dy <= 400.0;
            assert_eq!(outline.contains(point), is_inside, "{point:?}");
            assert_eq!(round.contains(point), is_inside, "{point:?}");
        }
    }
}

#[test]
fn only_the_corners_of_other_shapes_are_left_out() {
    let ends = Capsule.outline(BOUNDS);
    for (x, y, is_inside) in [
        (10.5, 40.0, true),
        (69.5, 40.0, true),
        (30.0, 20.0, true),
        (12.0, 22.0, false),
        (68.0, 58.0, false),
        (70.0, 40.0, false),
    ] {
        assert_eq!(ends.contains(Point::new(x, y)), is_inside, "{x}, {y}");
    }
    let sharp = RoundedRectangle::new(0.0).outline(BOUNDS);
    assert!(sharp.contains(Point::new(10.0, 20.0)));
    assert!(!sharp.contains(Point::new(70.0, 30.0)));
}

#[test]
fn a_shape_without_an_area_contains_nothing() {
    let empty = |rect: Rect| {
        for outline in [
            Circle.outline(rect),
            Capsule.outline(rect),
            RoundedRectangle::new(4.0).outline(rect),
            Outline::rounded_rect(rect, f32::INFINITY),
        ] {
            assert!(!outline.contains(rect.origin));
            assert!(!outline.contains(Point::ZERO));
            assert_eq!(outline.at(Point::ZERO), (Rect::zero(), 0.0));
        }
    };
    empty(Rect::zero());
    empty(Rect::from_xywh(0.0, 0.0, 30.0, 0.0));
    empty(Rect::from_xywh(0.0, 0.0, -5.0, 10.0));
    empty(Rect::new(Point::ZERO, Size::new(f32::NAN, 10.0)));
    empty(Rect::new(Point::ZERO, Size::new(f32::INFINITY, 10.0)));
    empty(Rect::from_xywh(f32::NAN, 0.0, 10.0, 10.0));
}
