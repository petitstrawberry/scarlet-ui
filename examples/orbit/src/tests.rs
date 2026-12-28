use crate::{
    catalog::{BODIES, SATURN, SUN},
    compare::METRICS,
    math::{Camera, Random, add, dot, length, sub},
    model::{Command, Model, Star, Voyage, WINDOW},
    scene::{self, Scene, Shot},
    widgets::{duration, grouped},
    world::{World, date},
};
use scarlet_ui::prelude::Size;
use std::time::Duration;

const FRAME: Duration = Duration::from_millis(16);

#[test]
fn numbers_are_easy_to_read() {
    assert_eq!(grouped(1_392_700.0, 0), "1 392 700");
    assert_eq!(grouped(-65.0, 0), "−65");
    assert_eq!(grouped(-0.001, 2), "0.00");
    assert_eq!(duration(0.5), "30 s");
    assert_eq!(duration(60.0 * 24.0 * 400.0), "400 days");
    assert_eq!(date(0.0), "01 JAN 2027");
    assert_eq!(date(364.0), "31 DEC 2027");
}

#[test]
fn links_in_the_stories_lead_somewhere_else() {
    for (id, body) in BODIES.iter().enumerate() {
        for link in body.story.split("(body:").skip(1) {
            let to: usize = link.split(')').next().unwrap().parse().unwrap();
            assert!(to < BODIES.len() && to != id, "{}", body.name);
        }
    }
}

#[test]
fn comparison_gives_every_body_its_own_place() {
    for metric in &METRICS {
        let mut ranks = metric.ranks();
        for body in 0..BODIES.len() {
            assert!((0.0..=1.0).contains(&metric.part(body)), "{} {body}", metric.name);
            if ranks[body] == 0 {
                assert_eq!(metric.part(body), 1.0);
            }
        }
        ranks.sort();
        assert!(ranks.into_iter().eq(0..BODIES.len()));
    }
}

/// From everywhere to everywhere, without passing through anything.
#[test]
fn flights_end_at_their_goal_and_hit_nothing() {
    for from in 0..BODIES.len() {
        for to in (0..BODIES.len()).filter(|to| *to != from) {
            let mut world = World::new(WINDOW);
            for (from, to) in [(None, from), (Some(from), to)] {
                let frames = world.fly_to(to, from).as_millis() / FRAME.as_millis() + 120;
                for _ in 0..frames {
                    let (shot, _) = world.tick(FRAME);
                    for body in 0..BODIES.len() {
                        let away = length(sub(shot.camera.eye, scene::position(body, shot.days, shot.nova)));
                        assert!(away > scene::radius(body, shot.nova), "{from:?} to {to} through {body}");
                    }
                }
            }
            let (shot, hud) = world.tick(FRAME);
            assert_eq!(shot.focus, Some(to));
            assert!(hud.flight.is_none_or(|flight| flight.opacity < 0.05));
            let (at, _) = shot.project(scene::position(to, shot.days, 0.0)).expect("in front of the camera");
            assert!((0.0..1360.0).contains(&at[0]) && (0.0..860.0).contains(&at[1]), "{from} to {to}: {at:?}");
        }
    }
}

/// A canvas takes 240 draws. More would show nothing at all.
#[test]
fn every_picture_stays_within_the_limits_of_the_canvas() {
    let mut world = World::new(WINDOW);
    let mut scene = Scene::new();
    world.route = (0..BODIES.len()).collect();
    let mut most = 0;
    let mut look = |world: &mut World, frames: usize| {
        for i in 0..frames {
            let (shot, _) = world.tick(FRAME);
            if i % 12 == 0 {
                scene.frame(&shot);
                most = most.max(scene.draws);
            }
        }
    };
    world.reveal();
    look(&mut world, 200);
    world.look_at(Some(SATURN));
    look(&mut world, 200);
    world.fly_to(SUN, Some(SATURN));
    look(&mut world, 400);
    world.explode();
    look(&mut world, 500);
    world.rewind();
    look(&mut world, 300);
    assert!((20..=240).contains(&most), "{most}");
}

#[test]
fn a_rewound_star_is_as_it_was() {
    let mut world = World::new(WINDOW);
    world.explode();
    for _ in 0..600 {
        world.tick(FRAME);
    }
    assert!(world.tick(FRAME).0.nova > 0.99);
    world.rewind();
    for _ in 0..400 {
        world.tick(FRAME);
    }
    assert_eq!(world.tick(FRAME).0.nova, 0.0);
}

#[test]
fn the_flight_plan_can_be_changed_until_the_launch() {
    let model = Model::new();
    let bodies = || model.route.get().iter().map(|stop| stop.body).collect::<Vec<_>>();
    [3, 4, 5].into_iter().for_each(|body| model.add_stop(body));
    let ids: Vec<_> = model.route.get().iter().map(|stop| stop.id).collect();
    model.move_stop(ids[2], ids[0]);
    assert_eq!(bodies(), [5, 3, 4]);
    model.remove_stop(ids[0]);
    assert_eq!(bodies(), [5, 4]);
    model.launch();
    assert_eq!(model.voyage.get(), Voyage::Leg { index: 0, arrived: false });
    model.add_stop(6);
    assert_eq!(bodies(), [5, 4]);
    model.next_leg();
    assert_eq!(model.voyage.get(), Voyage::Leg { index: 1, arrived: false });
    model.back();
    assert_eq!(model.voyage.get(), Voyage::Idle);
}

#[test]
fn search_and_keys_reach_what_they_name() {
    let model = Model::new();
    model.open_palette(true);
    model.query.set("sat".into());
    assert_eq!(model.matches()[0], Command::Visit(SATURN));
    model.run_selected();
    assert_eq!((model.selected.get(), model.palette.get()), (Some(SATURN), false));
    model.run(Command::Compare);
    model.step(-1);
    assert_eq!(model.metric.get(), METRICS.len() - 1);
    model.back();
    assert_eq!((model.table.get(), model.selected.get()), (false, Some(SATURN)));
    assert_eq!(model.star.get(), Star::Calm);
}

#[test]
fn an_outline_touches_the_sphere_all_around() {
    let shot = |distance: f32, shift: [f32; 2]| Shot {
        camera: Camera::new([0.0; 3], 0.7, 0.3, 0.0, distance, 0.70, 1.6, shift),
        size: [1360.0, 850.0],
        days: 0.0,
        seconds: 0.0,
        nova: 0.0,
        warp: 0.0,
        focus: None,
        orbits: false,
        asteroids: false,
        route: Vec::new(),
    };
    for (distance, center) in [(1.55, [0.0; 3]), (3.2, [0.0; 3]), (9.0, [0.0; 3]), (9.0, [0.0, 1.5, 0.0])] {
        for shift in [[0.0; 2], [0.12, -0.2]] {
            let shot = shot(distance, shift);
            let (middle, radius, _) = shot.outline(center, 1.0).unwrap();
            // The farthest that any point which can be seen is from the middle.
            let mut random = Random(9);
            let widest = (0..60_000)
                .map(|_| add(center, random.direction()))
                .filter(|p| dot(sub(*p, center), sub(shot.camera.eye, *p)) >= 0.0)
                .filter_map(|p| shot.project(p))
                .map(|(p, _)| ((p[0] - middle[0]).powi(2) + (p[1] - middle[1]).powi(2)).sqrt())
                .fold(0.0, f32::max);
            assert!((widest / radius - 1.0).abs() < 0.02, "{widest} but {radius} from {distance}");
        }
    }
}

#[test]
fn the_picture_has_the_size_of_the_window_from_the_start() {
    let model = Model::new();
    let pictured = || {
        let shot = model.tick(Duration::from_millis(16), (0, 0));
        Size::new(shot.size[0], shot.size[1])
    };
    assert_eq!(pictured(), model.size.get());
    for size in [WINDOW, Size::new(900.0, 700.0), WINDOW] {
        model.resize(size);
        assert_eq!((pictured(), model.size.get()), (size, size));
    }
}
