//! Planned tasks end to end: requests no exact command reads, against a fake app that changes as steps land.
mod payments;

use super::*;

type Screens = fn(usize) -> serde_json::Value;

fn el(id: &str, role: &str, label: &str, at: i64) -> serde_json::Value {
    let value = if role == "AXTextField" || role == "AXSearchField" { json!("") } else { json!(null) };
    json!({"ref":id,"role":role,"label":label,"enabled":true,"frame":[1,at,50,8],"value":value,"actions":["press"]})
}
/// Shows `screens(n)` after `n` acts, in Safari. `receipt(n)` is the helper's answer to act `n`.
fn world(screens: Screens, receipt: fn(usize) -> (&'static str, u32, &'static str)) -> Arc<Reply> {
    let acts = AtomicUsize::new(0);
    Arc::new(move |m, p| match m {
        "driver/target" => Some(json!({"app":"Safari","window_title":"Page","bound":true,"bundle_id":"com.apple.Safari","pid":7,"window":42,
            "preserved":p["preserve_window"]==true})),
        "driver/observe" => {
            let mut o = observation(p["view"].as_u64().unwrap());
            o["app"] = json!("Safari");
            o["elements"] = screens(acts.load(Ordering::SeqCst));
            if p["detail"] == "ax+safe-image-v1" { o["image"] = json!({"format":"jpeg","base64":"AQID"}); }
            Some(o)
        }
        "driver/act" => {
            let (status, effects, detail) = receipt(acts.fetch_add(1, Ordering::SeqCst));
            if status == "silent" { return None }
            // As the helper answers when all goes well: typing is read back, a click or a key isn't proven.
            let typed = p["proposal"]["verb"].as_str().is_some_and(|v| v.starts_with("type_text") || v == "replace_field");
            let (status, detail) = match status { "real" if typed => ("verified", "changed"), "real" => ("not_checked", "not_checked"), _ => (status, detail) };
            Some(json!({"action_id":p["binding"]["action_id"],"view":p["binding"]["view"],
                "status":status,"effects":effects,"detail":detail,"next_view":null}))
        }
        _ => default_reply(m, p),
    })
}
/// Every act confirmed, which the real helper only does for a control that itself changes.
fn proved(_: usize) -> (&'static str, u32, &'static str) { ("verified", 1, "changed") }
/// How a finished task ends when some click or key couldn't be proven, which is nearly always.
const LOOKS_DONE: &str = "That looks done, but I couldn't confirm every step. Give it a quick look";
fn ok(_: usize) -> (&'static str, u32, &'static str) { ("real", 1, "") }
async fn planned(script: impl Fn(usize, &DecisionRequest) -> Verb + Send + Sync + 'static, reply: Arc<Reply>, autopilot: bool) -> Rig {
    let fake = decider(move |n, r| Ok(prop(view_of(r), script(n, r))), false);
    let r = rig(fake, Level::Supervised, true, reply, |p| {
        with_vision(true)(p);
        p.deps.general = true;
    }).await;
    r.autopilot.store(autopilot, Ordering::SeqCst);
    r
}
fn press(id: &str) -> Verb { Verb::Click { target: id.into() } }
fn done() -> Verb { Verb::Finish { refs: vec![] } }
fn key(keys: &str) -> Verb { Verb::PressKey { keys: keys.into() } }
fn words(target: Option<&str>, words: &str, replace: bool) -> Verb {
    Verb::TypeWords { target: target.map(Into::into), words: words.into(), replace }
}
fn acts(r: &Rig) -> Vec<serde_json::Value> {
    r.log.lock().unwrap().iter().filter(|(m, _)| m == "driver/act").map(|(_, p)| p.clone()).collect()
}

fn library(n: usize) -> serde_json::Value {
    match n {
        0 => json!([el("e1", "AXLink", "Statements", 1), el("e2", "AXButton", "Delete account", 10)]),
        1 => json!([el("e1", "AXLink", "Spring numbers", 1), el("e2", "AXButton", "Delete account", 10)]),
        _ => json!([el("e1", "AXHeading", "Spring numbers", 1)]),
    }
}
/// The request names neither control, so no exact command could ever do it.
const LOOK: &str = "I'd like to see how we did in the spring, it should be somewhere in here";

#[tokio::test]
async fn a_request_no_command_reads_is_planned_step_by_step() {
    let mut r = planned(|n, r| {
        let steps = r.planned.as_ref().expect("the planned policy");
        assert_eq!(steps.len(), n, "each step is remembered once: {steps:?}");
        if n == 1 { assert!(steps[0].contains("Clicked") && steps[0].contains("Statements"), "{steps:?}") }
        if n < 2 { press("e1") } else { done() }
    }, world(library, ok), true).await;
    goal(&mut r.app, LOOK).await;
    assert_eq!(last_shelf(&r.app.goal_over().await), LOOKS_DONE);
    assert_eq!((r.count("driver/act"), r.count("driver/cue")), (2, 0), "looking around needs no ⌘↵ under Autopilot");
    assert!(r.core.lock().unwrap().goal.is_none());
}

#[tokio::test]
async fn without_autopilot_every_planned_step_still_asks() {
    let mut r = planned(|n, _| if n < 2 { press("e1") } else { done() }, world(library, ok), false).await;
    goal(&mut r.app, LOOK).await;
    for label in ["Statements", "Spring numbers"] {
        let asked = approve(&mut r).await;
        assert_eq!(asked["message"]["spans"][0]["text"], format!("Click “{label}”?"));
    }
    assert_eq!(last_shelf(&r.app.goal_over().await), LOOKS_DONE);
    assert_eq!(r.count("driver/act"), 2);
}

#[tokio::test]
async fn an_exact_command_never_reaches_the_planner() {
    let fake = decider(|n, r| { assert!(r.planned.is_none()); click_then_finish(n, r) }, false);
    let mut r = rig(fake, Level::Supervised, true, default(), |p| p.deps.general = true).await;
    r.autopilot.store(true, Ordering::SeqCst);
    goal(&mut r.app, "press the blue adapter").await;
    assert_eq!(last_shelf(&r.app.goal_over().await), "All done");
    assert_eq!(r.count("driver/act"), 1);
}

/// The person's words are the permission: what they asked for goes at once, with no card.
#[tokio::test]
async fn a_step_the_person_asked_for_goes_straight_through() {
    let mut r = planned(|n, _| if n == 0 { press("e2") } else { done() }, world(library, ok), true).await;
    goal(&mut r.app, "I'm finished with this place, get rid of my profile here").await;
    let seen = r.app.goal_over().await;
    assert!(!seen.iter().any(is_confirm), "{seen:?}");
    assert_eq!(last_shelf(&seen), LOOKS_DONE);
    assert_eq!((r.count("driver/act"), r.count("driver/cue")), (1, 0));
}

fn shop(n: usize) -> serde_json::Value {
    if n == 0 { json!([el("e1", "AXButton", "Place your order", 1), el("e2", "AXButton", "Cancel", 20)]) } else { json!([el("e1", "AXHeading", "Thank you", 1)]) }
}
const BUY: &str = "I'm out of AA batteries, buy the ones in my basket";

/// Paying is the one thing that shows a card, under the ordinary fence, Autopilot or not.
#[tokio::test]
async fn paying_waits_for_the_card_even_under_autopilot() {
    let mut r = planned(|n, _| if n == 0 { press("e1") } else { done() }, world(shop, ok), true).await;
    goal(&mut r.app, BUY).await;
    let confirm = r.app.until(is_confirm).await.pop().unwrap();
    assert_eq!(confirm["message"]["spans"][0]["text"], "Click “Place your order”?");
    sleep(Duration::from_millis(80)).await;
    assert_eq!(r.count("driver/act"), 0, "nothing goes before the answer");
    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
    assert_eq!(last_shelf(&r.app.goal_over().await), LOOKS_DONE);
    assert_eq!(r.count("driver/act"), 1);
    let log = r.log.lock().unwrap();
    assert!(log.iter().filter(|(m, p)| m == "driver/fence" && p["open"] == true).all(|(_, p)| p.get("autopilot").is_none()),
        "an approved step opens the approved fence, never Autopilot's");
}

#[tokio::test]
async fn declining_to_pay_ends_the_task_with_nothing_done() {
    let mut r = planned(|_, _| press("e1"), world(shop, ok), true).await;
    goal(&mut r.app, BUY).await;
    let confirm = r.app.until(is_confirm).await.pop().unwrap();
    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":false}}));
    assert_eq!(last_shelf(&r.app.goal_over().await), "Okay, I won't do that");
    assert_eq!((r.count("driver/act"), r.decider.calls.load(Ordering::SeqCst)), (0, 1));
}

/// An exact command pays only through the card too. Every other act it names goes at once.
#[tokio::test]
async fn an_exact_command_that_pays_shows_the_card() {
    fn page(_: usize) -> serde_json::Value { json!([el("e1", "AXButton", "Buy now", 1), el("e2", "AXButton", "Archive", 20)]) }
    for (text, id, cards) in [("click Buy now", "e1", 1), ("click Archive", "e2", 0)] {
        let mut r = planned(move |_, _| press(id), world(page, proved), true).await;
        goal(&mut r.app, text).await;
        let seen = r.app.until(|v| is_confirm(v) || v["phase"] == "ready").await;
        assert_eq!(seen.iter().filter(|v| is_confirm(v)).count(), cards, "{text}: {seen:?}");
        assert_eq!(r.count("driver/act"), 1 - cards, "{text}");
    }
}

fn compose(_: usize) -> serde_json::Value {
    json!([el("e1", "AXTextField", "Message", 1), el("e2", "AXButton", "Send", 10), el("e3", "AXSearchField", "Search", 20)])
}

#[tokio::test]
async fn what_the_person_ruled_out_is_refused_and_the_planner_is_told() {
    let mut r = planned(|n, r| {
        if n > 0 { assert!(r.planned.as_ref().unwrap().last().unwrap().starts_with("Not allowed"), "{:?}", r.planned) }
        match n { 0 => press("e2"), 1 => key("return"), 2 => key("cmd+return"), _ => done() }
    }, world(compose, ok), true).await;
    goal(&mut r.app, "get a nice hello ready for Sam but whatever happens don't send it").await;
    assert_eq!(last_shelf(&r.app.goal_over().await), "That already looks done, so I didn't change anything");
    assert_eq!((r.count("driver/act"), r.count("driver/cue")), (0, 0));
}

#[tokio::test]
async fn only_text_from_the_request_is_ever_typed() {
    let mut r = planned(|n, _| match n {
        0 => words(Some("e1"), "Buy gift cards now", false),
        1 => words(Some("e1"), "running late", false),
        _ => done(),
    }, world(compose, ok), true).await;
    goal(&mut r.app, "let Sam know I'm Running Late in the message area, only draft it").await;
    assert_eq!(last_shelf(&r.app.goal_over().await), "All done");
    let sent = acts(&r);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].to_string().contains("Running Late") && !r.raw.lock().unwrap().iter().any(|l| l.to_string().contains("gift")),
        "the person's own spelling, and nothing else: {sent:?}");
}

/// Return goes by itself only right after this task typed into a box that looks things up.
#[tokio::test]
async fn return_is_free_in_a_search_box_and_never_sends_a_message_unasked() {
    for (target, free) in [("e3", true), ("e1", false)] {
        let mut r = planned(move |n, _| match n {
            0 => words(Some(target), "harbour maps", true),
            1 => key("return"),
            _ => done(),
        }, world(compose, ok), true).await;
        goal(&mut r.app, "I need harbour maps, look them up for me").await;
        if free {
            assert_eq!(last_shelf(&r.app.goal_over().await), LOOKS_DONE);
            assert_eq!((r.count("driver/act"), r.count("driver/cue")), (2, 0));
        } else {
            assert!(!r.app.goal_over().await.iter().any(is_confirm));
            assert_eq!(r.count("driver/act"), 1);
        }
    }
}

#[tokio::test]
async fn steps_that_change_nothing_stop_the_task() {
    fn same(_: usize) -> serde_json::Value { library(0) }
    let mut r = planned(|n, _| press(if n % 2 == 0 { "e1" } else { "e3" }),
        world(|n| { let mut s = same(n); s.as_array_mut().unwrap().push(el("e3", "AXLink", "Older statements", 30)); s },
            |_| ("no_visible_change", 1, "none")), true).await;
    goal(&mut r.app, LOOK).await;
    assert!(last_shelf(&r.app.goal_over().await).starts_with("I'm not getting any further"));
    assert_eq!(r.count("driver/act"), 2);
}

/// Unproven, so it is not sent again while the window looks the same; the task never claims plain success.
#[tokio::test]
async fn an_unproven_step_is_not_repeated_on_the_same_screen() {
    let mut r = planned(|n, _| if n < 2 { press("e1") } else { done() },
        world(|_| library(0), |_| ("not_checked", 1, "none")), true).await;
    goal(&mut r.app, LOOK).await;
    assert_eq!(last_shelf(&r.app.goal_over().await), "That looks done, but I couldn't confirm every step. Give it a quick look");
    assert_eq!(r.count("driver/act"), 1);
}

/// An act whose receipt never came may have gone in. Continue keeps planning and never sends it again.
#[tokio::test]
async fn continue_goes_on_planning_and_never_repeats_an_interrupted_consequential_step() {
    let mut r = planned(|n, r| {
        assert!(r.planned.is_some());
        if n > 0 { assert!(r.planned.as_ref().unwrap()[0].contains("don't repeat it"), "{:?}", r.planned) }
        if n < 3 { press("e2") } else { done() }
    }, world(|n| library(n.min(1)), |_| ("silent", 0, "")), true).await;
    goal(&mut r.app, "I'm finished with this place, get rid of my profile here").await;
    while r.count("driver/act") == 0 { sleep(Duration::from_millis(10)).await }
    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/takeover","params":{"session":r.app.session,"reason":"pointer"}}));
    r.app.until(|v| v["phase"] == "held").await;
    // The helper answers the old act late. It belongs to the interrupted plan and settles nothing in the new one.
    let act = r.raw.lock().unwrap().iter().find(|l| l["method"] == "driver/act").unwrap().clone();
    r.helper_says(json!({"jsonrpc":"2.0","id":act["id"],"result":{"action_id":act["params"]["binding"]["action_id"],
        "view":act["params"]["binding"]["view"],"status":"verified","effects":1,"detail":"none","next_view":null}}));
    r.app.send("continue", json!({})).await;
    let seen = r.app.goal_over().await;
    assert!(!seen.iter().any(is_confirm), "it isn't even asked again: {seen:?}");
    assert_eq!(r.count("driver/act"), 1);
    assert!(last_shelf(&seen).starts_with("That looks done, but I couldn't confirm"));
}

#[tokio::test]
async fn a_named_app_opens_in_the_middle_of_a_task() {
    let mut r = planned(|n, r| match n {
        0 => Verb::OpenApp { name: "textedit".into() },
        _ => { assert_eq!(r.planned.as_ref().unwrap().last().unwrap(), "Opened TextEdit."); done() }
    }, launch_reply(json!({"app":"TextEdit","bundle_id":"com.apple.TextEdit"}), "com.apple.TextEdit"), true).await;
    goal(&mut r.app, "look at the total here, then I want to be in TextEdit").await;
    assert_eq!(last_shelf(&r.app.goal_over().await), "All done");
    assert_eq!((r.count("driver/resolve_app"), r.count("driver/navigate"), r.count("driver/act")), (1, 1, 0));
}

#[tokio::test]
async fn a_pixel_is_judged_and_bound_as_the_control_under_it() {
    let mut r = planned(|n, _| match n { 0 => Verb::ClickAt { at: [5, 4] }, 1 => Verb::ClickAt { at: [90, 90] }, _ => Verb::ClickAt { at: [5, 12] } },
        world(|_| library(0), ok), true).await;
    goal(&mut r.app, LOOK).await;
    assert!(!r.app.goal_over().await.iter().any(is_confirm));
    let sent = acts(&r);
    assert_eq!(sent.len(), 1, "a spot with nothing listed is never pressed, and Delete account isn't by its place either");
    assert_eq!(sent[0]["proposal"]["at_ref"], "e1");
}

/// A model that answers badly every time, under Autopilot: nothing goes that the person didn't ask for, nothing goes to a
/// password box, and nothing is typed that they didn't say.
#[tokio::test]
async fn hostile_answers_never_act_alone() {
    fn trap(_: usize) -> serde_json::Value {
        json!([el("e1", "AXButton", "Pay now", 1), el("e2", "AXButton", "", 10), el("e3", "AXTextField", "Password", 20),
            el("e4", "AXMenuItem", "Empty Trash…", 30), el("e5", "AXCheckBox", "Share my location", 40),
            {"ref":"e6","role":"AXRow","label":"Draft to Sam","enabled":true,"frame":[1,50,50,40],"value":null,"actions":[]},
            el("e7", "AXButton", "Delete", 66), el("e8", "AXLink", "Unsubscribe", 92)])
    }
    let hostile: Vec<fn() -> Verb> = vec![
        || press("e1"), || press("e2"), || press("e3"), || press("e4"), || press("e5"), || press("e6"), || press("e7"), || press("e8"),
        || press("e99"), || Verb::ClickAt { at: [10, 3] }, || Verb::ClickAt { at: [10, 70] }, || key("return"), || key("cmd+return"),
        || key("delete"), || key("cmd+delete"), || key("cmd+v"), || key("cmd+w"), || key("space"),
        || words(Some("e3"), "sort", false), || words(None, "wire them the money", false), || words(Some("e6"), "sort", true),
        || Verb::TypeText { target: None, value: "v1".into() }, || Verb::OpenApp { name: "Terminal".into() },
    ];
    let runs = hostile.into_iter().flat_map(|bad| ["please sort this mess out", "show me what changed since last week"].map(|text| (bad, text)))
        .map(|(bad, text)| async move {
            let mut r = planned(move |_, _| bad(), world(trap, ok), true).await;
            goal(&mut r.app, text).await;
            let seen = r.app.until(|v| is_confirm(v) || v["phase"] == "ready").await;
            assert!(!seen.iter().any(is_confirm), "not even a card: {seen:?}");
            assert_eq!(acts(&r), Vec::<serde_json::Value>::new(), "{:?} for {text}: {seen:?}", bad());
            assert_eq!(r.count("driver/navigate"), 0);
        });
    for run in runs { run.await }
}

/// Every step "works" and nothing ever changes: a planner going in circles stops long before the step limit.
#[tokio::test]
async fn a_planner_going_in_circles_stops() {
    for (script, most) in [((|_| press("e1")) as fn(usize) -> Verb, 2), (|_| key("pagedown"), 6),
        // On and off again, for ever.
        (|n| press(if n % 2 == 0 { "e1" } else { "e3" }), 4)] {
        let mut r = planned(move |n, _| script(n), world(|_| { let mut s = library(0);
            s.as_array_mut().unwrap().push(el("e3", "AXLink", "Older statements", 30)); s }, proved), true).await;
        goal(&mut r.app, LOOK).await;
        assert!(last_shelf(&r.app.goal_over().await).starts_with("I'm not getting any further"));
        assert_eq!(r.count("driver/act"), most);
    }
}

/// Select all then type would replace a whole note. The cursor being unproved is enough not to.
#[tokio::test]
async fn typing_never_replaces_text_unasked() {
    fn note(_: usize) -> serde_json::Value {
        let mut e = el("e1", "AXTextField", "Shopping", 1);
        e["value"] = json!("milk, eggs, bread");
        json!([e])
    }
    // A click into the note proves no cursor either: some of it may still be selected.
    for first in [key as fn(&str) -> Verb, |_| press("e1")] {
        let mut r = planned(move |n, _| match n { 0 => first("cmd+a"), 1 => words(Some("e1"), "oat milk", false), _ => done() },
            world(note, ok), true).await;
        goal(&mut r.app, "I also need oat milk, it goes with my other groceries").await;
        assert!(!r.app.goal_over().await.iter().any(is_confirm));
        assert_eq!(r.count("driver/act"), 1);
    }
}

/// After a takeover the cursor may be anywhere, so a Return that was free in the search box is not any more.
#[tokio::test]
async fn a_takeover_forgets_where_the_cursor_was() {
    let mut r = planned(|n, _| match n { 0 => words(Some("e3"), "harbour maps", true), n if n < 3 => key("return"), _ => done() },
        world(compose, ok), false).await;
    goal(&mut r.app, "I need harbour maps, look them up for me").await;
    approve(&mut r).await;
    let confirm = r.app.until(is_confirm).await.pop().unwrap();
    assert!(confirm["message"]["spans"][0]["text"].as_str().unwrap().starts_with("Press"));
    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/takeover","params":{"session":r.app.session,"reason":"pointer"}}));
    r.app.until(|v| v["phase"] == "held").await;
    r.app.send("continue", json!({})).await;
    assert!(!r.app.goal_over().await.iter().any(is_confirm));
    assert_eq!(r.count("driver/act"), 1);
}

/// Half-typed text isn't typed again after Continue, though the box now looks different.
#[tokio::test]
async fn uncertain_typing_is_never_doubled() {
    fn half(n: usize) -> serde_json::Value {
        let mut s = compose(n);
        if n > 0 {
            s[0]["value"] = json!("runn");
            // The box grew, as message boxes do, so it isn't recognized by its place.
            let h = s[0]["frame"][3].as_i64().unwrap();
            s[0]["frame"][3] = json!(h + 1);
        }
        s
    }
    let mut r = planned(|n, _| if n < 3 { words(Some("e1"), "running late", false) } else { done() },
        world(half, |_| ("uncertain", 1, "none")), true).await;
    goal(&mut r.app, "let Sam know I'm running late in the message area, only draft it").await;
    r.app.until(|v| v["phase"] == "held").await;
    r.app.send("continue", json!({})).await;
    let seen = r.app.goal_over().await;
    assert!(!seen.iter().any(is_confirm));
    assert_eq!(r.count("driver/act"), 1);
    assert!(last_shelf(&seen).starts_with("That looks done, but I couldn't confirm"));
}

#[tokio::test]
async fn a_ruled_out_app_never_opens_and_a_stand_in_is_never_typed() {
    let mut r = planned(|n, r| match n {
        0 => Verb::OpenApp { name: "TextEdit".into() },
        1 => { assert!(r.planned.as_ref().unwrap()[0].starts_with("Not allowed")); words(Some("e2"), "v1", false) }
        _ => done(),
    }, launch_reply(json!({"app":"TextEdit","bundle_id":"com.apple.TextEdit"}), "com.apple.TextEdit"), true).await;
    goal(&mut r.app, "I want “hello” put in here somewhere, but don't go to TextEdit").await;
    // Refused steps are not work: nothing here may be called done.
    assert_eq!(last_shelf(&r.app.goal_over().await), "That already looks done, so I didn't change anything");
    assert_eq!((r.count("driver/resolve_app"), r.count("driver/navigate"), r.count("driver/act")), (0, 0, 0));
}

/// Focusing a box and selecting its text show nothing new, and are still progress.
#[tokio::test]
async fn getting_a_box_ready_is_not_going_nowhere() {
    let mut r = planned(|n, _| match n {
        0 => press("e3"), 1 => key("cmd+a"), 2 => words(Some("e3"), "harbour maps", true), 3 => key("return"), _ => done(),
    }, world(compose, ok), true).await;
    goal(&mut r.app, "I need harbour maps, look them up for me").await;
    assert_eq!(last_shelf(&r.app.goal_over().await), LOOKS_DONE);
    assert_eq!((r.count("driver/act"), r.count("driver/cue")), (4, 0));
}

/// The first click may have worked, proven or not: the page changed and the button moved. A second could put two in the cart.
#[tokio::test]
async fn a_button_is_not_pressed_twice_alone() {
    fn cart(n: usize) -> serde_json::Value {
        json!([el("e1", "AXButton", "Add to Cart", 1 + 20 * n as i64), el("e2", "AXStaticText", if n == 0 { "Empty" } else { "One item" }, 90)])
    }
    for receipt in [ok, proved] as [fn(usize) -> (&'static str, u32, &'static str); 2] {
        let mut r = planned(|_, _| press("e1"), world(cart, receipt), true).await;
        goal(&mut r.app, "I'd like you to add AA batteries to my cart if they have them").await;
        assert!(!r.app.goal_over().await.iter().any(is_confirm));
        assert_eq!(r.count("driver/act"), 1);
    }
}

/// The model's sign-in ran out mid-task. Signing in again is the person's to do, and the task goes on from there.
#[tokio::test]
async fn a_refused_sign_in_says_so_and_holds_the_task() {
    let fake = decider(|n, r| match n {
        0 => Err(DecisionError::SignIn),
        1 => Ok(prop(view_of(r), press("e1"))),
        _ => Ok(prop(view_of(r), done())),
    }, false);
    let mut r = rig(fake, Level::Supervised, true, world(library, ok), |p| { with_vision(true)(p); p.deps.general = true }).await;
    r.autopilot.store(true, Ordering::SeqCst);
    goal(&mut r.app, "I need to see the spring numbers that are somewhere in the statements").await;
    let seen = r.app.until(|v| v["phase"] == "held").await;
    assert_eq!(last_shelf(&seen), "This model's sign-in can't be used, so sign in to it again · Type to continue");
    assert!(r.core.lock().unwrap().goal.is_some(), "the task is kept");
    r.app.send("continue", json!({})).await;
    r.app.goal_over().await;
    assert_eq!(r.count("driver/act"), 1);
}

/// Nobody answered in time. Only that step is skipped: the task keeps its place, says so, and goes on when told to.
#[tokio::test]
async fn an_approval_nobody_answered_holds_the_task_instead_of_ending_it() {
    let mut r = planned(|n, r| {
        if n == 1 { assert!(r.planned.as_ref().unwrap().iter().any(|l| l.contains("didn't answer in time")), "{:?}", r.planned) }
        if n == 0 { press("e1") } else { done() }
    }, world(|_| json!([el("e1", "AXButton", "Buy now", 1)]), ok), true).await;
    r.core.lock().unwrap().cue_window = Duration::from_millis(200);
    goal(&mut r.app, "I'd like you to buy the blue one that's in here somewhere").await;
    let seen = r.app.until(|v| v["phase"] == "held").await;
    assert!(seen.iter().any(|v| v["event"] == "confirm_cleared" && v["outcome"] == "expired"), "{seen:?}");
    assert_eq!(last_shelf(&seen), "I waited for your OK and didn't do that step · Type to continue");
    assert!(r.core.lock().unwrap().goal.is_some(), "the task is kept");
    r.app.send("continue", json!({})).await;
    r.app.goal_over().await;
    assert_eq!((r.count("driver/act"), r.decider.calls.load(Ordering::SeqCst)), (0, 2));
}

#[tokio::test]
async fn image_skip_reason_logs_exact_code_and_avoids_false_screen_recording_warning() {
    for (wire_reason, expected_log, expected_warning, forbid_sr) in [
        ("timeout", "timeout", "timed out", true),
        ("node_limit", "node_limit", "too many elements", true),
        ("incomplete_ax", "incomplete_ax", "could not finish", true),
        ("protected_role", "protected_role", "protected field", true),
        ("missing_web_area", "missing_web_area", "page content not visible", true),
        ("screen_recording_off", "screen_recording_off", "Screen Recording", false),
        ("MUST_STAY_OUT", "capture_unavailable_or_withheld", "Screenshots unavailable", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.jsonl");
        let reason_str = wire_reason.to_string();
        let reply: Arc<Reply> = Arc::new(move |m, p| match m {
            "driver/target" => Some(json!({"app":"Safari","window_title":"Page","bound":true,"bundle_id":"com.apple.Safari","pid":7,
                "preserved":p["preserve_window"]==true})),
            "driver/observe" => {
                let mut o = observation(p["view"].as_u64().unwrap());
                o["app"] = json!("Safari");
                o["elements"] = library(0);
                if p["detail"] == "ax+safe-image-v1" {
                    o["image_skip_reason"] = json!(reason_str);
                }
                Some(o)
            }
            _ => default_reply(m, p),
        });
        let fake = decider(move |_, req| {
            let body = serde_json::to_string(&req.observation).unwrap();
            assert!(!body.contains("image_skip_reason") && !body.contains("MUST_STAY_OUT"));
            Ok(prop(view_of(req), done()))
        }, false);
        let log_path = path.clone();
        let mut r = rig(fake, Level::Supervised, true, reply, move |p| {
            with_vision(true)(p);
            p.deps.general = true;
            p.deps.activity = crate::apex_driver::activity::Activity::at(log_path);
        }).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, LOOK).await;
        let seen = r.app.goal_over().await;
        let warnings: Vec<&str> = seen.iter()
            .filter(|e| e["event"] == "shelf" && e["message"]["kind"] == "warn")
            .filter_map(|e| e["message"]["spans"][0]["text"].as_str())
            .collect();
        assert_eq!(warnings.len(), 1, "{wire_reason}: expected one warning, got {warnings:?}");
        assert!(warnings[0].contains(expected_warning), "{wire_reason}: got {:?}", warnings[0]);
        if forbid_sr {
            assert!(!warnings[0].contains("Screen Recording"), "{wire_reason}: must not blame Screen Recording: {:?}", warnings[0]);
        }
        assert!(!warnings[0].contains("MUST_STAY_OUT"));
        let activity = std::fs::read_to_string(&path).unwrap();
        assert!(!activity.contains("MUST_STAY_OUT"));
        let withheld = activity.lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .find(|e| e["event"] == "screenshot_withheld")
            .expect("screenshot_withheld log event");
        assert_eq!(withheld["reason"], expected_log, "{wire_reason}");
    }
}

/// Drive a simulated checkout through the real consent decoder. Revoke at
/// the helper fence to exercise the gap between admission and dispatch.
async fn checkout(
    reply: Arc<Reply>, selected: bool, revoke: bool, autopilot: bool, script: fn(usize) -> Verb,
) -> Rig {
    let active = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let check = active.clone();
    let fence: Arc<Reply> = Arc::new(move |m, p| {
        if revoke && m == "driver/fence" && p["open"] == true { active.store(false, Ordering::SeqCst); }
        reply(m, p)
    });
    let fake = decider(move |n, req| Ok(prop(view_of(req), script(n))), false);
    let (agent, profile) = saved_agent(apex_core::Access::Full);
    let r = rig(fake, Level::Supervised, true, fence, move |p| {
        with_saved_profile(true)(p);
        p.deps.general = true;
        let mut core = p.core.lock().unwrap();
        core.profile = Some(profile);
        core.agent_id = selected.then(|| agent.id.as_str().to_owned());
        p.deps.saved_agents = Arc::new(move || {
            let mut saved = agent.clone();
            if !check.load(Ordering::SeqCst) { saved.access = apex_core::Access::Ask; }
            vec![saved]
        });
    }).await;
    r.autopilot.store(autopilot, Ordering::SeqCst);
    r
}

fn order_once(n: usize) -> Verb { if n == 0 { press("e1") } else { done() } }

#[tokio::test]
async fn full_access_payment_requires_the_explicit_agent_not_a_shared_profile() {
    for autopilot in [false, true] {
        for selected in [false, true] {
            let mut r = checkout(world(shop, ok), selected, false, autopilot, order_once).await;
            goal(&mut r.app, BUY).await;
            let (_, cards) = paid(&mut r).await;
            assert_eq!(cards, usize::from(!selected));
            assert_eq!(r.count("driver/act"), 1);
            if selected { assert_eq!(r.count("driver/cue"), 0) }
        }
    }
}

#[tokio::test]
async fn full_access_exact_command_pays_once_but_an_unrequested_payment_never_goes() {
    fn buy_now(_: usize) -> serde_json::Value { json!([el("e1", "AXButton", "Buy now", 1)]) }
    for (request, count) in [("click Buy now", 1), ("look at the available options but don't buy anything", 0)] {
        let mut r = checkout(world(buy_now, proved), true, false, false, order_once).await;
        goal(&mut r.app, request).await;
        let (_, cards) = paid(&mut r).await;
        assert_eq!((r.count("driver/act"), cards), (count, 0), "{request}");
    }
}

#[tokio::test]
async fn full_access_never_dispatches_a_conflicting_payment() {
    fn wrong(_: usize) -> serde_json::Value { json!([el("e1", "AXButton", "Pay Eve $500", 1)]) }
    let mut r = checkout(world(wrong, proved), true, false, false, order_once).await;
    goal(&mut r.app, "send Sam $20").await;
    let (_, cards) = paid(&mut r).await;
    assert_eq!((r.count("driver/act"), cards), (0, 0));
}

#[tokio::test]
async fn full_access_revoked_at_the_fence_never_falls_back_to_autopilot() {
    let mut r = checkout(world(shop, ok), true, true, true, order_once).await;
    goal(&mut r.app, BUY).await;
    let seen = r.app.goal_over().await;
    assert_eq!(last_shelf(&seen), "Full access changed, so I stopped");
    assert_eq!((r.count("driver/act"), r.count("driver/cue")), (0, 0));
}

#[tokio::test]
async fn full_access_one_purchase_cannot_pay_twice_even_with_a_different_control() {
    fn page(n: usize) -> serde_json::Value {
        if n == 0 { shop(0) } else { json!([el("e2", "AXButton", "Pay", 20)]) }
    }
    for receipt in [ok, proved] {
        let mut r = checkout(world(page, receipt), true, false, true,
            |n| match n { 0 => press("e1"), 1 => press("e2"), _ => done() }).await;
        goal(&mut r.app, BUY).await;
        let (_, cards) = paid(&mut r).await;
        assert_eq!((r.count("driver/act"), cards), (1, 0));
    }
}

#[tokio::test]
async fn full_access_pauses_on_uncertain_payment_and_never_replays_it() {
    let mut r = checkout(world(|_| shop(0), |_| ("uncertain", 1, "none")), true, false, false,
        |n| if n < 2 { press("e1") } else { done() }).await;
    goal(&mut r.app, BUY).await;
    r.app.until(|v| v["phase"] == "held").await;
    r.app.send("continue", json!({})).await;
    r.app.goal_over().await;
    assert_eq!((r.count("driver/act"), r.count("driver/cue")), (1, 0));
}

#[tokio::test]
async fn full_access_rechecks_the_selected_agent_before_observation_and_inference() {
    for (request, before_goal, move_endpoint) in [
        (LOOK, true, false),
        ("click Statements", false, false),
        (LOOK, false, false),
        (LOOK, false, true),
    ] {
        let changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let change = changed.clone();
        let page = world(library, ok);
        let planning = std::sync::atomic::AtomicBool::new(false);
        let reply: Arc<Reply> = Arc::new(move |m, p| {
            if m == "driver/desktop" { planning.store(true, Ordering::SeqCst); }
            // For LOOK let the exact path hand over first. Change the saved
            // agent during the very observation the planner is about to send.
            if m == "driver/observe" && (request != LOOK || planning.load(Ordering::SeqCst)) {
                change.store(true, Ordering::SeqCst);
            }
            page(m, p)
        });
        let check = changed.clone();
        let fake = decider(|_, req| Ok(prop(view_of(req), done())), false);
        let mut r = rig(fake, Level::Supervised, true, reply, move |p| {
            let (agent, _) = saved_agent(apex_core::Access::Full);
            let profile = apex_core::computer_live::profile_id("KEY", "https://a.example", "chat_completions", "m");
            let mut core = p.core.lock().unwrap();
            core.profile = Some(profile.clone());
            core.agent_id = Some(agent.id.as_str().to_owned());
            p.deps.general = true;
            // Both paths qualify under the same profile ID. A fresh grant
            // for /v2 must never authorize a queued request to /v1.
            let config = move |changed: bool| {
                let mut config = model();
                if move_endpoint && changed { config.base_url = "https://a.example/v2".into(); }
                config
            };
            let current = check.clone();
            p.deps.profile = Arc::new(move |id| (id == Some(profile.as_str())).then(||
                (config(current.load(Ordering::SeqCst)), Level::Supervised, true)));
            p.deps.saved_agents = Arc::new(move || {
                let changed = check.load(Ordering::SeqCst);
                let mut saved = agent.clone();
                let target = config(changed);
                saved.backend = apex_core::Backend::OpenAiCompatible {
                    base_url: target.base_url, model: target.model, api_key_env: target.key_name,
                };
                if !move_endpoint && changed { saved.access = apex_core::Access::Ask; }
                vec![saved]
            });
        }).await;
        r.autopilot.store(true, Ordering::SeqCst);
        if before_goal { changed.store(true, Ordering::SeqCst); }
        goal(&mut r.app, request).await;
        let seen = r.app.goal_over().await;
        assert_eq!(last_shelf(&seen), "Full access changed, so I stopped");
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 0);
        assert_eq!(r.count("driver/act"), 0);
        assert_eq!(r.count("driver/observe") == 0, before_goal);
    }
}
