use super::*;
use crate::accessibility::AccessibilityLive;
use crate::views::{Toast, ToastTone};

fn shown(host: &Host) -> Vec<String> {
    let nodes = host.tree().nodes;
    let toasts = nodes
        .iter()
        .filter(|node| node.properties.live != AccessibilityLive::Off);
    toasts.map(|node| node.properties.label.clone()).collect()
}

fn wait(host: &mut Host, ms: u64) {
    crate::schedule::test_clock::advance(Duration::from_millis(ms));
    crate::schedule::run_due();
    host.settle();
}

fn everywhere(clicks: &Log) -> impl View + Clone + use<> {
    Rectangle::new()
        .frame(WIDTH as f32, HEIGHT as f32)
        .on_click(log(clicks, "below"))
}

fn host(toasts: &State<Vec<Toast>>, below: &Log) -> Host {
    // Only `wait` lets time pass.
    crate::schedule::test_clock::advance(Duration::ZERO);
    Host::new(everywhere(below).toasts(toasts.clone()))
}

#[test]
fn toasts_stack_up_and_go_one_after_the_other() {
    let toasts = state(Vec::new());
    let mut host = host(&toasts, &Log::default());
    let empty = host.screen.clone();
    let ms = Duration::from_millis;
    toasts.set(vec![Toast::success("Saved").duration(ms(60))]);
    host.settle();
    assert_eq!(shown(&host), ["Saved"]);
    let first = host.find(AccessibilityRole::Group, "Saved").bounds;
    assert!((first.center().x - WIDTH as f32 / 2.0).abs() < 1.0);
    assert!((HEIGHT as f32 - first.bottom() - MARGIN).abs() < 1.0);
    toasts.update(|list| list.push(Toast::error("Lost").duration(Duration::MAX)));
    host.settle();
    assert_eq!(shown(&host), ["Saved", "Lost"]);
    let node = host.find(AccessibilityRole::Group, "Lost");
    assert_eq!(node.properties.live, AccessibilityLive::Assertive);
    assert!(host.find(AccessibilityRole::Group, "Saved").bounds.bottom() < node.bounds.top());
    wait(&mut host, 80);
    assert_eq!(shown(&host), ["Lost"]);
    assert_eq!(toasts.get().len(), 1, "it is taken out of the list");
    wait(&mut host, 80);
    host.click("Close");
    assert!(shown(&host).is_empty() && toasts.get().is_empty());
    host.settle();
    assert!(host.screen == empty);
}

#[test]
fn an_action_closes_its_toast_and_runs_once() {
    let (toasts, calls) = (state(Vec::new()), Log::default());
    let mut host = host(&toasts, &calls);
    let undo = log(&calls, "undo");
    toasts.set(vec![Toast::new("Deleted").action("Undo", undo)]);
    host.settle();
    host.click("Undo");
    assert_eq!(*calls.borrow(), ["undo"]);
    assert!(toasts.get().is_empty());
}

#[test]
fn a_toast_waits_while_the_pointer_is_on_it() {
    let toasts = state(vec![
        Toast::new("Read me").duration(Duration::from_millis(400)),
    ]);
    let mut host = host(&toasts, &Log::default());
    host.settle();
    let center = host
        .find(AccessibilityRole::Group, "Read me")
        .bounds
        .center();
    host.click_at(center.x as i32, center.y as i32);
    wait(&mut host, 450);
    assert_eq!(shown(&host), ["Read me"]);
    let away = MouseEvent::Moved { x: 5, y: 5 };
    host.pipeline.handle_event(&Event::Mouse(away));
    wait(&mut host, 60);
    assert_eq!(shown(&host), ["Read me"], "still a little longer");
    wait(&mut host, 2000);
    assert!(shown(&host).is_empty());
}

#[test]
fn only_the_toasts_themselves_take_clicks_and_they_are_above_a_sheet() {
    let (toasts, calls, open) = (
        state(vec![Toast::new("Hello")]),
        Log::default(),
        state(false),
    );
    let content = everywhere(&calls)
        .toasts(toasts.clone())
        .sheet(open.clone(), sheet_content);
    let mut host = Host::new(content);
    host.settle();
    let toast = host.find(AccessibilityRole::Group, "Hello").bounds;
    host.click_at(toast.left() as i32 - 5, toast.center().y as i32);
    assert_eq!(*calls.borrow(), ["below"]);
    host.click_at(toast.center().x as i32, toast.center().y as i32);
    assert_eq!(calls.borrow().len(), 1);
    open.set(true);
    host.settle();
    let undo = Toast::warning("Again").action("Undo", log(&calls, "undo"));
    toasts.set(vec![undo]);
    host.settle();
    host.click("Undo");
    assert!(open.get(), "that was not a click outside the sheet");
    assert_eq!(calls.borrow().last(), Some(&"undo"));
}

#[test]
fn a_long_message_wraps_and_a_neutral_one_has_no_mark() {
    let long = "A long message that says much more than would fit into a single line of a toast";
    let toasts = state(vec![
        Toast::new(long).tone(ToastTone::Neutral),
        Toast::new("Short"),
    ]);
    let mut host = host(&toasts, &Log::default());
    host.settle();
    let bounds = |label| host.find(AccessibilityRole::Group, label).bounds;
    assert!(bounds(long).size.height > bounds("Short").size.height + 10.0);
    assert!(bounds(long).size.width < WIDTH as f32);
}

#[test]
fn a_kept_toast_can_be_shown_again() {
    let toasts = state(Vec::new());
    let mut host = host(&toasts, &Log::default());
    let ms = Duration::from_millis;
    let saved = Toast::success("Saved").duration(ms(900));
    let show = |host: &mut Host| {
        toasts.update(|list| list.push(saved.clone()));
        host.settle();
        assert_eq!(shown(host), ["Saved"]);
    };
    show(&mut host);
    wait(&mut host, 950);
    assert!(shown(&host).is_empty() && toasts.get().is_empty());
    // For its whole time, also after it was taken away before that.
    for _ in 0..2 {
        show(&mut host);
        wait(&mut host, 600);
        assert_eq!(shown(&host), ["Saved"]);
        toasts.set(Vec::new());
        host.settle();
        assert!(shown(&host).is_empty());
    }
    show(&mut host);
    wait(&mut host, 600);
    assert_eq!(shown(&host), ["Saved"]);
    wait(&mut host, 600);
    assert!(shown(&host).is_empty() && toasts.get().is_empty());
}

#[test]
fn an_action_can_show_its_toast_again() {
    let toasts = state(Vec::new());
    let mut host = host(&toasts, &Log::default());
    let kept: Rc<RefCell<Option<Toast>>> = Rc::default();
    let (list, again) = (toasts.clone(), kept.clone());
    let failed = Toast::error("Failed")
        .duration(Duration::from_millis(900))
        .action("Retry", move || {
            let toast = again.borrow().clone().unwrap();
            list.update(|list| list.push(toast));
        });
    *kept.borrow_mut() = Some(failed.clone());
    toasts.set(vec![failed]);
    host.settle();
    wait(&mut host, 600);
    host.click("Retry");
    let away = MouseEvent::Moved { x: 5, y: 5 };
    host.pipeline.handle_event(&Event::Mouse(away));
    wait(&mut host, 600);
    assert_eq!(shown(&host), ["Failed"], "its time starts anew");
}
