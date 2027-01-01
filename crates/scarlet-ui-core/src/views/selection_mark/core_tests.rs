use super::*;

const FRAME: Duration = Duration::from_millis(16);

fn look() -> Look {
    Look {
        fill: Color::WHITE,
        gel: Color::RED,
        radius: 5.0,
        inset: Size::ZERO,
        growth: Size::new(6.0, 6.0),
        strength: 0.5,
    }
}

/// Three items of different sizes side by side, 10 apart.
fn row() -> [Rect; 3] {
    [
        Rect::from_xywh(0.0, 10.0, 40.0, 20.0),
        Rect::from_xywh(50.0, 5.0, 60.0, 30.0),
        Rect::from_xywh(120.0, 0.0, 100.0, 40.0),
    ]
}

fn items(places: &[Rect]) -> Vec<(bool, Vec<usize>)> {
    (lanes(places).into_iter())
        .map(|lane| (lane.is_column, lane.items))
        .collect()
}

fn rect(core: &MarkCore, places: &[Rect], selected: Option<usize>) -> Rect {
    core.shape(places, selected, &look()).expect("a mark").rect
}

fn run(core: &mut MarkCore, places: &[Rect], selected: Option<usize>) -> usize {
    let mut frames = 0;
    while core.is_moving() {
        core.advance(FRAME, places, selected);
        frames += 1;
        assert!(frames < 100, "it settles");
    }
    frames
}

#[test]
fn items_are_put_into_rows_or_one_column() {
    let place = |x: f32, y: f32| Rect::from_xywh(x, y, 40.0, 20.0);
    assert!(items(&[]).is_empty());
    assert_eq!(items(&[place(0.0, 0.0)]), [(false, alloc::vec![0])]);
    assert_eq!(items(&row()), [(false, alloc::vec![0, 1, 2])]);
    let column = [place(0.0, 60.0), place(0.0, 0.0), place(5.0, 30.0)];
    assert_eq!(items(&column), [(true, alloc::vec![1, 2, 0])]);
    let flow = [place(0.0, 0.0), place(50.0, 0.0), place(0.0, 30.0)];
    assert_eq!(
        items(&flow),
        [(false, alloc::vec![0, 1]), (false, alloc::vec![2])]
    );
    let nothing = [place(0.0, 0.0), Rect::from_xywh(50.0, 0.0, 0.0, 20.0)];
    assert_eq!(items(&nothing), [(false, alloc::vec![0])]);
    // Written from right to left.
    let mirrored = [place(100.0, 0.0), place(50.0, 0.0), place(0.0, 0.0)];
    assert_eq!(items(&mirrored), [(false, alloc::vec![2, 1, 0])]);
}

#[test]
fn a_resting_mark_is_its_item_and_keeps_nothing() {
    let (core, places) = (MarkCore::default(), row());
    for (index, place) in places.iter().enumerate() {
        let shape = core.shape(&places[..], Some(index), &look()).unwrap();
        assert_eq!((shape.rect, shape.radius), (*place, 5.0));
    }
    assert_eq!(core.shape(&places[..], None, &look()), None);
    assert_eq!(core.shape(&places[..], Some(7), &look()), None);
    assert!(!core.is_moving() && !core.shows_lens(&look()));
    assert_eq!(core.changed_bounds(&places[..], None, &look()), None);
}

#[test]
fn a_held_mark_is_under_the_pointer_and_takes_the_size_of_what_is_there() {
    let (mut core, places) = (MarkCore::default(), row());
    core.press(&places[..], Some(0), 0, Point::new(20.0, 20.0));
    core.begin(&places[..], Some(0));
    assert!(rect(&core, &places, Some(0)).size.height > 20.0, "at once");
    assert!(!core.drag(&places[..], Point::new(23.0, 20.0)));
    run(&mut core, &places, Some(0));
    assert_eq!(
        rect(&core, &places, Some(0)).center().x,
        20.0,
        "no drag yet"
    );
    assert_eq!(
        rect(&core, &places, Some(0)).size,
        Size::new(46.0, 26.0),
        "it has grown"
    );

    // The middle between two items has a size between theirs.
    let mut last = 26.0;
    for x in (30..=170).step_by(5) {
        core.drag(&places[..], Point::new(x as f32, 300.0));
        run(&mut core, &places, Some(0));
        let mark = rect(&core, &places, Some(0));
        assert!((mark.center().x - x as f32).abs() < 0.1, "{mark:?} {x}");
        assert!(mark.size.height >= last, "{mark:?}");
        last = mark.size.height;
    }
    // It stays between the first and the last middle.
    for (x, middle, item) in [(900.0, 170.0, 2), (-50.0, 20.0, 0)] {
        core.drag(&places[..], Point::new(x, 20.0));
        run(&mut core, &places, Some(0));
        let mark = rect(&core, &places, Some(0));
        assert!((mark.center().x - middle).abs() < 0.1, "{mark:?}");
        assert_eq!(core.held, Some(item));
    }
    assert!(core.shows_lens(&look()));
    assert_eq!(core.release(), Some(0));
    run(&mut core, &places, Some(0));
    assert!(core.is_at_rest() && !core.shows_lens(&look()));
}

#[test]
fn a_mark_appears_in_another_row_and_slides_along_its_own() {
    let place = |x: f32, y: f32| Rect::from_xywh(x, y, 40.0, 20.0);
    let places = [place(0.0, 0.0), place(50.0, 0.0), place(0.0, 30.0)];
    let mut core = MarkCore::default();
    core.selection_changed(&places[..], Some(0), Some(1));
    core.begin(&places[..], Some(1));
    let on_the_way = rect(&core, &places, Some(1)).center().x;
    assert!(on_the_way > 20.0 && on_the_way < 60.0, "{on_the_way}");
    run(&mut core, &places, Some(1));
    core.selection_changed(&places[..], Some(1), Some(2));
    core.begin(&places[..], Some(2));
    assert_eq!(rect(&core, &places, Some(2)).center(), places[2].center());
    run(&mut core, &places, Some(2));

    // Held, it changes the row a little after the middle between them.
    core.press(&places[..], Some(2), 0, Point::new(20.0, 10.0));
    run(&mut core, &places, Some(2));
    core.drag(&places[..], Point::new(20.0, 27.0));
    assert_eq!(core.held, Some(0));
    core.drag(&places[..], Point::new(20.0, 33.0));
    assert_eq!(core.held, Some(2));
    core.drag(&places[..], Point::new(20.0, 24.0));
    assert_eq!(core.held, Some(2), "but not back at once");
    core.release();
    run(&mut core, &places, Some(2));

    // Let go without a choice in another row, it is back at once.
    core.press(&places[..], Some(2), 1, Point::new(70.0, 10.0));
    run(&mut core, &places, Some(2));
    core.drop_press();
    core.begin(&places[..], Some(2));
    assert_eq!(rect(&core, &places, Some(2)).center(), places[2].center());
}

#[test]
fn a_column_is_followed_up_and_down() {
    let place = |y: f32| Rect::from_xywh(10.0, y, 160.0, 34.0);
    let places = [place(0.0), place(38.0), place(76.0)];
    let mut core = MarkCore::default();
    core.press(&places[..], Some(0), 0, Point::new(90.0, 17.0));
    core.drag(&places[..], Point::new(90.0, 60.0));
    let mut narrowest = f32::MAX;
    for _ in 0..80 {
        core.advance(FRAME, &places[..], Some(0));
        narrowest = narrowest.min(rect(&core, &places, Some(0)).size.width);
    }
    assert!(narrowest > 160.0 - 10.0, "its ends stay: {narrowest}");
    let mark = rect(&core, &places, Some(0));
    assert!((mark.center().y - 60.0).abs() < 0.1);
    assert_eq!(mark.center().x, 90.0);
    assert_eq!(core.release(), Some(1));
}

#[test]
fn where_nothing_is_chosen_a_mark_comes_and_goes_in_place() {
    let (mut core, places) = (MarkCore::default(), row());
    core.press(&places[..], None, 1, Point::new(80.0, 20.0));
    core.begin(&places[..], None);
    let shape = core.shape(&places[..], None, &look()).expect("it appears");
    assert!(shape.presence > 0.0 && shape.presence < 1.0);
    run(&mut core, &places, None);
    core.release();
    while core.is_moving() {
        core.advance(FRAME, &places[..], None);
        if let Some(shape) = core.shape(&places[..], None, &look()) {
            assert_eq!(shape.rect.center().x, 80.0, "it does not fly away");
        }
    }
    assert_eq!(core.shape(&places[..], None, &look()), None);
}

#[test]
fn a_press_that_became_a_scroll_is_gone_sooner_than_a_tap() {
    let highest = |is_dropped: bool| {
        let (mut core, places) = (MarkCore::default(), row());
        core.press(&places[..], Some(0), 0, Point::new(20.0, 20.0));
        core.begin(&places[..], Some(0));
        if is_dropped {
            core.drop_press();
        } else {
            core.release();
        }
        let mut highest = 0.0f32;
        while core.is_moving() {
            core.advance(FRAME, &places[..], Some(0));
            highest = highest.max(rect(&core, &places, Some(0)).size.height);
        }
        highest
    };
    let (tap, dropped) = (highest(false), highest(true));
    assert!(tap > 22.0, "{tap}");
    assert!(dropped < tap - 1.0, "{dropped} {tap}");
}

#[test]
fn a_hold_goes_on_with_its_item_or_the_closest_one() {
    let (mut core, places) = (MarkCore::default(), row());
    core.press(&places[..], Some(0), 2, Point::new(170.0, 20.0));
    core.items_changed(&places[..2], |_| None);
    assert_eq!(core.held, Some(1));
    core.items_changed(&places[..2], |index| Some(1 - index));
    assert_eq!(core.release(), Some(0));
    core.press(&places[..], Some(0), 2, Point::new(170.0, 20.0));
    core.items_changed(&places[..0], |_| None);
    assert_eq!(core.release(), None);
}

#[test]
fn the_damage_covers_the_last_frame_as_well() {
    let (mut core, places) = (MarkCore::default(), row());
    core.press(&places[..], Some(0), 2, Point::new(170.0, 20.0));
    run(&mut core, &places, Some(0));
    let shape = core.shape(&places[..], Some(0), &look());
    let mut ctx = PaintContext::new();
    core.paint_below(&mut ctx, Point::ZERO, &places[..], shape.as_ref(), &look());
    let before = shape.unwrap().rect;
    core.finish();
    let all = core
        .changed_bounds(&places[..], None, &look())
        .expect("a trace");
    assert_eq!(union(all, before), all);
    let now = core.shape(&places[..], Some(0), &look());
    let mut ctx = PaintContext::new();
    core.paint_below(&mut ctx, Point::ZERO, &places[..], now.as_ref(), &look());
    core.paint_above(&mut ctx, Point::ZERO, now.as_ref(), &look());
    assert_eq!(ctx.commands().len(), 1, "one filled rectangle at rest");
    assert_eq!(
        core.changed_bounds(&places[..], now.as_ref(), &look()),
        None
    );
}
