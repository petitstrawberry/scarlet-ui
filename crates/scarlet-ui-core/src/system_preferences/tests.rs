use super::*;
use crate::environment::Values;

#[test]
fn nothing_is_known_until_the_platform_tells_it() {
    assert_eq!(SystemPreferences::current(), SystemPreferences::default());
    assert!(!ReduceMotion::current());
    let before = generation();
    update_system_preferences(|preferences| preferences.first_weekday = None);
    assert_eq!(generation(), before, "this is no change");

    update_system_preferences(|preferences| preferences.reduces_motion = Some(true));
    update_system_preferences(|preferences| preferences.languages = alloc::vec!["ja-JP".into()]);
    assert_eq!(generation(), before + 2);
    let current = SystemPreferences::current();
    assert_eq!(current.reduces_motion, Some(true));
    assert_eq!(current.languages, ["ja-JP"]);
    assert!(ReduceMotion::current());
    update_system_preferences(|preferences| preferences.reduces_motion = None);
    assert!(!ReduceMotion::current());
}

#[test]
fn a_view_can_decide_about_motion_for_itself() {
    let inside = |reduces| Values::default().with_reduced_motion(reduces);
    for system in [false, true] {
        update_system_preferences(|preferences| preferences.reduces_motion = Some(system));
        for wanted in [false, true] {
            {
                let _environment = inside(wanted).enter();
                assert_eq!(ReduceMotion::current(), wanted);
            }
            {
                let _environment = inside(wanted).enter_for_motion();
                assert_eq!(ReduceMotion::current(), wanted);
            }
            // The closest one counts, also where the outer one is in effect.
            let _outer = inside(!wanted).enter();
            let _inner = inside(wanted).enter_for_motion();
            assert_eq!(ReduceMotion::current(), wanted);
        }
        assert_eq!(ReduceMotion::current(), system, "it is over");
        let _environment = Values::default().enter_for_motion();
        assert_eq!(ReduceMotion::current(), system);
    }
}

#[test]
fn a_language_is_found_with_and_without_its_region() {
    let mut preferences = SystemPreferences::default();
    assert_eq!(preferences.language_of(&["en"]), None);
    preferences.languages = ["pt-BR", "EN-us", "ja"].map(String::from).into();
    assert_eq!(preferences.language_of(&["ja", "en", "pt"]), Some(2));
    assert_eq!(preferences.language_of(&["ja", "en-GB", "en-US"]), Some(2));
    assert_eq!(preferences.language_of(&["ja", "en-GB"]), Some(1));
    assert_eq!(preferences.language_of(&["pt-PT", "pt-BR"]), Some(1));
    assert_eq!(preferences.language_of(&["de", "fr"]), None);
}
