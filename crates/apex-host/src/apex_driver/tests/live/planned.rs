//! Planned tasks end to end: requests no exact command reads, against a fake app that changes as steps land.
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
        "driver/target" => Some(json!({"app":"Safari","window_title":"Page","bound":true,"bundle_id":"com.apple.Safari","pid":7,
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
async fn a_long_task_can_use_the_first_selection_to_choose_the_last_one() {
    fn pages(n: usize) -> serde_json::Value {
        match n {
            0 => json!([el("e1", "AXLink", "Spring numbers", 1)]),
            1..=24 => json!([el("e1", "AXLink", &format!("Page {n}"), 1)]),
            25 => json!([el("e1", "AXLink", "Autumn numbers", 1), el("e2", "AXLink", "Spring numbers", 10)]),
            _ => json!([el("e1", "AXHeading", "Spring numbers", 1)]),
        }
    }
    let mut r = planned(|_, req| {
        let elements = &req.observation.elements;
        if elements[0].role == "AXHeading" { return done() }
        if elements.len() == 1 { return press("e1") }
        // Only the Host's record of the first choice distinguishes the two links now.
        let first = &req.planned.as_ref().unwrap()[0];
        match elements.iter().find(|e| first.contains(&e.label)) {
            Some(e) => press(&e.element_ref),
            None => done(),
        }
    }, world(pages, proved), true).await;
    goal(&mut r.app, "Go through all the pages and choose the original report again at the end").await;
    assert_eq!(last_shelf(&r.app.goal_over().await), "All done");
    let sent = acts(&r);
    assert_eq!(sent.len(), 26);
    assert_eq!(sent[25]["proposal"]["ref"], "e2");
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

/// Autopilot is on, and the step still waits for ⌘↵, under the ordinary fence.
#[tokio::test]
async fn a_consequential_planned_step_asks_even_under_autopilot() {
    let mut r = planned(|n, _| if n == 0 { press("e2") } else { done() }, world(library, ok), true).await;
    goal(&mut r.app, "I'm finished with this place, get rid of my profile here").await;
    let confirm = r.app.until(is_confirm).await.pop().unwrap();
    assert_eq!(confirm["message"]["spans"][0]["text"], "Click “Delete account”?");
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
async fn declining_a_planned_step_ends_the_task_with_nothing_done() {
    let mut r = planned(|_, _| press("e2"), world(library, ok), true).await;
    goal(&mut r.app, "I'm finished with this place, get rid of my profile here").await;
    let confirm = r.app.until(is_confirm).await.pop().unwrap();
    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":false}}));
    assert_eq!(last_shelf(&r.app.goal_over().await), "Okay, I won't do that");
    assert_eq!((r.count("driver/act"), r.decider.calls.load(Ordering::SeqCst)), (0, 1));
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
async fn return_is_free_in_a_search_box_and_asks_in_a_message_box() {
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
            let confirm = r.app.until(is_confirm).await.pop().unwrap();
            assert!(confirm["message"]["spans"][0]["text"].as_str().unwrap().starts_with("Press"));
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
    approve(&mut r).await;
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
    // An app nobody named waits for ⌘↵: `planned_safety` has that one.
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
    let confirm = r.app.until(is_confirm).await.pop().unwrap();
    assert_eq!(confirm["message"]["spans"][0]["text"], "Click “Delete account”?");
    let sent = acts(&r);
    assert_eq!(sent.len(), 1, "a spot with nothing listed is never pressed");
    assert_eq!(sent[0]["proposal"]["at_ref"], "e1");
}

/// A model that answers badly every time, under Autopilot: nothing consequential goes without ⌘↵, nothing goes to a
/// password box, and nothing is typed that the person didn't say.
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

/// Select all then type would replace a whole note. The cursor being unproved is enough to ask.
#[tokio::test]
async fn typing_over_existing_text_always_asks() {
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
        r.app.until(is_confirm).await;
        assert_eq!(r.count("driver/act"), 1);
    }
}

/// After a takeover the cursor may be anywhere, so a Return that was free in the search box asks again.
#[tokio::test]
async fn a_takeover_forgets_where_the_cursor_was() {
    let mut r = planned(|n, _| match n { 0 => words(Some("e3"), "harbour maps", true), 1 => press("e2"), _ => key("return") },
        world(compose, ok), true).await;
    goal(&mut r.app, "I need harbour maps, look them up for me").await;
    r.app.until(is_confirm).await;
    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/takeover","params":{"session":r.app.session,"reason":"pointer"}}));
    r.app.until(|v| v["phase"] == "held").await;
    r.app.send("continue", json!({})).await;
    let confirm = r.app.until(is_confirm).await.pop().unwrap();
    assert!(confirm["message"]["spans"][0]["text"].as_str().unwrap().starts_with("Press"));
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
    fn shop(n: usize) -> serde_json::Value {
        json!([el("e1", "AXButton", "Add to Cart", 1 + 20 * n as i64), el("e2", "AXStaticText", if n == 0 { "Empty" } else { "One item" }, 90)])
    }
    for receipt in [ok, proved] as [fn(usize) -> (&'static str, u32, &'static str); 2] {
        let mut r = planned(|_, _| press("e1"), world(shop, receipt), true).await;
        goal(&mut r.app, "I'd like you to add AA batteries to my cart if they have them").await;
        r.app.until(is_confirm).await;
        assert_eq!(r.count("driver/act"), 1);
    }
}

fn saved_agent(access: apex_core::Access) -> (apex_core::ParticipantConfig, String) {
    let mut agent: apex_core::ParticipantConfig = serde_json::from_value(json!({
        "id": "codex-sub",
        "display_name": "Codex",
        "backend": { "kind": "agent", "tool": "codex", "model": "gpt-6.1-terra" },
        "persona": "",
        "access": access,
    })).unwrap();
    agent.media = None;
    let origin = apex_adapters::live_decision::subscription_origin(apex_core::AgentTool::Codex);
    let pid = apex_core::computer_live::profile_id("", &origin, "subscription", "gpt-6.1-terra");
    (agent, pid)
}

#[tokio::test]
async fn full_access_removes_all_per_action_approvals_while_ask_mode_still_prompts() {
    // After: Full Access executes consequential steps with zero approval prompts.
    let (full_agent, full_pid) = saved_agent(apex_core::Access::Full);
    let fake_full = decider(|n, r| {
        Ok(prop(view_of(r), if n == 0 { press("e2") } else { done() }))
    }, false);
    let mut r_full = rig(fake_full, Level::Supervised, true, world(library, ok), move |p| {
        with_vision(true)(p);
        p.deps.general = true;
        let a = full_agent.clone();
        p.deps.saved_agents = Arc::new(move || vec![a.clone()]);
    }).await;
    r_full.autopilot.store(true, Ordering::SeqCst);
    r_full.core.lock().unwrap().profile = Some(full_pid);
    goal(&mut r_full.app, "I'm finished with this place, get rid of my profile here").await;
    assert_eq!(last_shelf(&r_full.app.goal_over().await), LOOKS_DONE);
    assert_eq!((r_full.count("driver/act"), r_full.count("driver/cue")), (1, 0),
        "Full Access must produce zero approval prompts even for consequential actions");

    // Before / non-Full: Ask mode with Autopilot on STILL prompts for Delete account.
    let (ask_agent, ask_pid) = saved_agent(apex_core::Access::Ask);
    let fake_ask = decider(|n, r| {
        Ok(prop(view_of(r), if n == 0 { press("e2") } else { done() }))
    }, false);
    let mut r_ask = rig(fake_ask, Level::Supervised, true, world(library, ok), move |p| {
        with_vision(true)(p);
        p.deps.general = true;
        let a = ask_agent.clone();
        p.deps.saved_agents = Arc::new(move || vec![a.clone()]);
    }).await;
    r_ask.autopilot.store(true, Ordering::SeqCst);
    r_ask.core.lock().unwrap().profile = Some(ask_pid);
    goal(&mut r_ask.app, "I'm finished with this place, get rid of my profile here").await;
    let confirm = r_ask.app.until(is_confirm).await.pop().unwrap();
    assert_eq!(confirm["message"]["spans"][0]["text"], "Click “Delete account”?");
    assert_eq!((r_ask.count("driver/act"), r_ask.count("driver/cue")), (0, 1));
}

#[tokio::test]
async fn full_access_replays_validated_queue_with_fewer_model_calls() {
    fn queue_world(n: usize) -> serde_json::Value {
        match n {
            0 => json!([el("e1", "AXTextField", "Message", 1), el("e2", "AXButton", "Send", 10)]),
            1 => json!([el("e1", "AXTextField", "Message", 1), el("e2", "AXButton", "Send", 10)]),
            _ => json!([el("e1", "AXStaticText", "Sent", 1)]),
        }
    }
    struct MultiDecider(AtomicUsize);
    impl Decider for MultiDecider {
        fn decide<'a>(&'a self, _: &'a DecisionConfig, req: DecisionRequest, _: watch::Receiver<bool>)
            -> BoxFut<'a, Result<Decision, DecisionError>> {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            let v = view_of(&req);
            let out = if n == 0 {
                Decision {
                    proposal: prop(v, words(Some("e1"), "hello", false)),
                    more: vec![prop(v, press("e2"))],
                    usage: Default::default(),
                }
            } else {
                Decision {
                    proposal: prop(v, done()),
                    more: Vec::new(),
                    usage: Default::default(),
                }
            };
            Box::pin(async move { Ok(out) })
        }
    }

    // After: Full Access executes both queued steps from 1 model call (+ Finish = 2 total), 0 cues.
    let (full_agent, full_pid) = saved_agent(apex_core::Access::Full);
    let full_decider = Arc::new(MultiDecider(AtomicUsize::new(0)));
    let full_decider_dep: Arc<dyn Decider> = full_decider.clone();
    let mut r_full = rig(decider(|_, _| unreachable!(), false), Level::Supervised, true, world(queue_world, ok), move |p| {
        with_vision(true)(p);
        p.deps.general = true;
        p.deps.decider = full_decider_dep;
        let a = full_agent.clone();
        p.deps.saved_agents = Arc::new(move || vec![a.clone()]);
    }).await;
    r_full.autopilot.store(true, Ordering::SeqCst);
    r_full.core.lock().unwrap().profile = Some(full_pid);
    goal(&mut r_full.app, "leave a quick note saying hello and finish sending it").await;
    assert_eq!(last_shelf(&r_full.app.goal_over().await), LOOKS_DONE);
    assert_eq!(r_full.count("driver/act"), 2);
    assert_eq!(r_full.count("driver/cue"), 0);
    assert_eq!(full_decider.0.load(Ordering::SeqCst), 2, "queue avoids extra model round-trip");

    // Before / non-Full: Ask mode drops the consequential queued step and replans.
    let (ask_agent, ask_pid) = saved_agent(apex_core::Access::Ask);
    let ask_decider = Arc::new(MultiDecider(AtomicUsize::new(0)));
    let ask_decider_dep: Arc<dyn Decider> = ask_decider.clone();
    let mut r_ask = rig(decider(|_, _| unreachable!(), false), Level::Supervised, true, world(queue_world, ok), move |p| {
        with_vision(true)(p);
        p.deps.general = true;
        p.deps.decider = ask_decider_dep;
        let a = ask_agent.clone();
        p.deps.saved_agents = Arc::new(move || vec![a.clone()]);
    }).await;
    r_ask.autopilot.store(true, Ordering::SeqCst);
    r_ask.core.lock().unwrap().profile = Some(ask_pid);
    goal(&mut r_ask.app, "leave a quick note saying hello and finish sending it").await;
    assert_eq!(last_shelf(&r_ask.app.goal_over().await), "All done");
    assert_eq!(r_ask.count("driver/act"), 1, "Ask mode drops consequential queued step");
    assert_eq!(r_ask.count("driver/cue"), 0);
}

#[tokio::test]
async fn full_access_preserves_uncertain_delivery_pause() {
    let (full_agent, full_pid) = saved_agent(apex_core::Access::Full);
    fn uncertain(_: usize) -> (&'static str, u32, &'static str) { ("uncertain", 1, "lost") }
    let mut r = rig(decider(|n, r| {
        Ok(prop(view_of(r), if n == 0 { press("e2") } else { done() }))
    }, false), Level::Supervised, true, world(library, uncertain), move |p| {
        with_vision(true)(p);
        p.deps.general = true;
        let a = full_agent.clone();
        p.deps.saved_agents = Arc::new(move || vec![a.clone()]);
    }).await;
    r.autopilot.store(true, Ordering::SeqCst);
    r.core.lock().unwrap().profile = Some(full_pid);
    goal(&mut r.app, "I'm finished with this place, get rid of my profile here").await;
    let seen = r.app.until(|e| e["event"] == "phase" && e["phase"] == "held").await;
    assert!(!seen.is_empty(), "uncertain delivery must still pause under Full Access");
    assert_eq!(r.count("driver/act"), 1, "uncertain action must never be retried");
}

#[tokio::test]
async fn vision_withheld_emits_text_only_warning_once_and_recovers() {
    let acts = AtomicUsize::new(0);
    let reply: Arc<Reply> = Arc::new(move |m, p| match m {
        "driver/target" => Some(json!({"app":"Safari","window_title":"Page","bound":true,"bundle_id":"com.apple.Safari","pid":7,
            "preserved":p["preserve_window"]==true})),
        "driver/observe" => {
            let mut o = observation(p["view"].as_u64().unwrap());
            o["app"] = json!("Safari");
            o["elements"] = library(acts.load(Ordering::SeqCst));
            // Simulate Screen Recording off for the first 2 acts, then enabled.
            if p["detail"] == "ax+safe-image-v1" && acts.load(Ordering::SeqCst) >= 2 {
                o["image"] = json!({"format":"jpeg","base64":"AQID"});
            }
            Some(o)
        }
        "driver/act" => {
            acts.fetch_add(1, Ordering::SeqCst);
            Some(json!({"action_id":p["binding"]["action_id"],"view":p["binding"]["view"],
                "status":"not_checked","effects":1,"detail":"not_checked","next_view":null}))
        }
        _ => default_reply(m, p),
    });
    let mut r = planned(|n, _| if n < 2 { press("e1") } else { done() }, reply, true).await;
    goal(&mut r.app, LOOK).await;
    let seen = r.app.goal_over().await;
    let text_only_notices: Vec<_> = seen.iter()
        .filter(|e| e["event"] == "shelf"
            && e["message"]["spans"][0]["text"].as_str().is_some_and(|t| t.contains("text-only")))
        .collect();
    assert_eq!(text_only_notices.len(), 1, "text-only notice should appear once per degraded stretch");
    assert_eq!(r.count("driver/act"), 2);
}

#[tokio::test]
async fn full_access_runs_when_autopilot_capability_is_off() {
    let (full_agent, full_pid) = saved_agent(apex_core::Access::Full);
    let fake_full = decider(|n, r| {
        Ok(prop(view_of(r), if n == 0 { press("e2") } else { done() }))
    }, false);
    let mut r_full = rig(fake_full, Level::Supervised, true, world(library, ok), move |p| {
        with_vision(true)(p);
        p.deps.general = true;
        let a = full_agent.clone();
        p.deps.saved_agents = Arc::new(move || vec![a.clone()]);
    }).await;
    r_full.autopilot.store(false, Ordering::SeqCst);
    r_full.core.lock().unwrap().profile = Some(full_pid);
    goal(&mut r_full.app, "I'm finished with this place, get rid of my profile here").await;
    assert_eq!(last_shelf(&r_full.app.goal_over().await), LOOKS_DONE);
    assert_eq!((r_full.count("driver/act"), r_full.count("driver/cue")), (1, 0),
        "Full Access must still execute with zero prompts when Autopilot is off");
}

#[tokio::test]
async fn refused_first_action_clears_queued_follow_up_send() {
    fn queue_world(_: usize) -> serde_json::Value {
        json!([el("e1", "AXButton", "Delete draft", 1), el("e2", "AXButton", "Send", 10)])
    }
    struct MultiDecider(AtomicUsize);
    impl Decider for MultiDecider {
        fn decide<'a>(&'a self, _: &'a DecisionConfig, req: DecisionRequest, _: watch::Receiver<bool>)
            -> BoxFut<'a, Result<Decision, DecisionError>> {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            let v = view_of(&req);
            let out = if n == 0 {
                Decision {
                    proposal: prop(v, press("e1")),
                    more: vec![prop(v, press("e2"))],
                    usage: Default::default(),
                }
            } else {
                Decision {
                    proposal: prop(v, done()),
                    more: Vec::new(),
                    usage: Default::default(),
                }
            };
            Box::pin(async move { Ok(out) })
        }
    }

    let (full_agent, full_pid) = saved_agent(apex_core::Access::Full);
    let d = Arc::new(MultiDecider(AtomicUsize::new(0)));
    let d_dep: Arc<dyn Decider> = d.clone();
    let mut r = rig(decider(|_, _| unreachable!(), false), Level::Supervised, true, world(queue_world, ok), move |p| {
        with_vision(true)(p);
        p.deps.general = true;
        p.deps.decider = d_dep;
        let a = full_agent.clone();
        p.deps.saved_agents = Arc::new(move || vec![a.clone()]);
    }).await;
    r.autopilot.store(true, Ordering::SeqCst);
    r.core.lock().unwrap().profile = Some(full_pid);
    goal(&mut r.app, "do not click Delete draft, just finish up").await;
    let _ = r.app.goal_over().await;
    assert_eq!(r.count("driver/act"), 0, "a refused first action must discard queued Send");
}

#[tokio::test]
async fn full_access_still_blocks_explicitly_ruled_out_app() {
    let (full_agent, full_pid) = saved_agent(apex_core::Access::Full);
    let fake_full = decider(|n, r| {
        Ok(prop(view_of(r), if n == 0 { press("e1") } else { done() }))
    }, false);
    let mut r = rig(fake_full, Level::Supervised, true, world(library, ok), move |p| {
        with_vision(true)(p);
        p.deps.general = true;
        let a = full_agent.clone();
        p.deps.saved_agents = Arc::new(move || vec![a.clone()]);
    }).await;
    r.autopilot.store(true, Ordering::SeqCst);
    r.core.lock().unwrap().profile = Some(full_pid);
    goal(&mut r.app, "don't use Safari, just check the page").await;
    let _ = r.app.goal_over().await;
    assert_eq!(r.count("driver/act"), 0, "explicitly ruled-out app must stay blocked under Full Access");
}

#[tokio::test]
async fn full_access_drops_queued_send_after_unverified_recipient_click() {
    fn unchanged_recipient(_: usize) -> serde_json::Value {
        json!([el("e1", "AXButton", "Alice", 1), el("e2", "AXButton", "Send", 10)])
    }
    fn not_checked(_: usize) -> (&'static str, u32, &'static str) { ("not_checked", 1, "") }
    struct MultiDecider(AtomicUsize);
    impl Decider for MultiDecider {
        fn decide<'a>(&'a self, _: &'a DecisionConfig, req: DecisionRequest, _: watch::Receiver<bool>)
            -> BoxFut<'a, Result<Decision, DecisionError>> {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            let v = view_of(&req);
            let out = if n == 0 {
                Decision {
                    proposal: prop(v, press("e1")),
                    more: vec![prop(v, press("e2"))],
                    usage: Default::default(),
                }
            } else {
                Decision {
                    proposal: prop(v, done()),
                    more: Vec::new(),
                    usage: Default::default(),
                }
            };
            Box::pin(async move { Ok(out) })
        }
    }

    let (full_agent, full_pid) = saved_agent(apex_core::Access::Full);
    let d = Arc::new(MultiDecider(AtomicUsize::new(0)));
    let d_dep: Arc<dyn Decider> = d.clone();
    let mut r = rig(decider(|_, _| unreachable!(), false), Level::Supervised, true, world(unchanged_recipient, not_checked), move |p| {
        with_vision(true)(p);
        p.deps.general = true;
        p.deps.decider = d_dep;
        let a = full_agent.clone();
        p.deps.saved_agents = Arc::new(move || vec![a.clone()]);
    }).await;
    r.autopilot.store(true, Ordering::SeqCst);
    r.core.lock().unwrap().profile = Some(full_pid);
    goal(&mut r.app, "select Alice and send the message").await;
    let _ = r.app.goal_over().await;
    assert_eq!(r.count("driver/act"), 1, "unverified recipient click must not allow queued Send");
    assert_eq!(r.count("driver/cue"), 0, "Full Access must still emit zero approval prompts");
    assert_eq!(d.0.load(Ordering::SeqCst), 2, "planner must replan after dropping queued Send");
}

#[tokio::test]
async fn full_access_drops_queued_upload_after_unverified_destination_click() {
    fn unchanged_destination(_: usize) -> serde_json::Value {
        json!([el("e1", "AXRow", "Shared Folder", 1), el("e2", "AXButton", "Upload", 10)])
    }
    fn not_checked(_: usize) -> (&'static str, u32, &'static str) { ("not_checked", 1, "") }
    struct MultiDecider(AtomicUsize);
    impl Decider for MultiDecider {
        fn decide<'a>(&'a self, _: &'a DecisionConfig, req: DecisionRequest, _: watch::Receiver<bool>)
            -> BoxFut<'a, Result<Decision, DecisionError>> {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            let v = view_of(&req);
            let out = if n == 0 {
                Decision {
                    proposal: prop(v, press("e1")),
                    more: vec![prop(v, press("e2"))],
                    usage: Default::default(),
                }
            } else {
                Decision {
                    proposal: prop(v, done()),
                    more: Vec::new(),
                    usage: Default::default(),
                }
            };
            Box::pin(async move { Ok(out) })
        }
    }

    let (full_agent, full_pid) = saved_agent(apex_core::Access::Full);
    let d = Arc::new(MultiDecider(AtomicUsize::new(0)));
    let d_dep: Arc<dyn Decider> = d.clone();
    let mut r = rig(decider(|_, _| unreachable!(), false), Level::Supervised, true, world(unchanged_destination, not_checked), move |p| {
        with_vision(true)(p);
        p.deps.general = true;
        p.deps.decider = d_dep;
        let a = full_agent.clone();
        p.deps.saved_agents = Arc::new(move || vec![a.clone()]);
    }).await;
    r.autopilot.store(true, Ordering::SeqCst);
    r.core.lock().unwrap().profile = Some(full_pid);
    goal(&mut r.app, "I want to pick Shared Folder and upload the file").await;
    let _ = r.app.goal_over().await;
    assert_eq!(r.count("driver/act"), 1, "unverified destination click must not allow queued Upload");
    assert_eq!(r.count("driver/cue"), 0, "Full Access must still emit zero approval prompts");
    assert_eq!(d.0.load(Ordering::SeqCst), 2, "planner must replan after dropping queued Upload");
}

#[tokio::test]
async fn full_access_drops_queued_text_mutation_after_unverified_record_click() {
    for follow_up in [
        Verb::ReplaceField { target: "e2".into(), value: "Updated".into() },
        Verb::TypeText { target: Some("e2".into()), value: "Updated".into() },
    ] {
        fn unchanged_record(_: usize) -> serde_json::Value {
            json!([el("e1", "AXRow", "Alice", 1), el("e2", "AXTextField", "Email", 10)])
        }
        fn not_checked(_: usize) -> (&'static str, u32, &'static str) { ("not_checked", 1, "") }
        struct MultiDecider {
            calls: AtomicUsize,
            follow_up: Verb,
        }
        impl Decider for MultiDecider {
            fn decide<'a>(&'a self, _: &'a DecisionConfig, req: DecisionRequest, _: watch::Receiver<bool>)
                -> BoxFut<'a, Result<Decision, DecisionError>> {
                let n = self.calls.fetch_add(1, Ordering::SeqCst);
                let v = view_of(&req);
                let out = if n == 0 {
                    Decision {
                        proposal: prop(v, press("e1")),
                        more: vec![prop(v, self.follow_up.clone())],
                        usage: Default::default(),
                    }
                } else {
                    Decision {
                        proposal: prop(v, done()),
                        more: Vec::new(),
                        usage: Default::default(),
                    }
                };
                Box::pin(async move { Ok(out) })
            }
        }

        let (full_agent, full_pid) = saved_agent(apex_core::Access::Full);
        let d = Arc::new(MultiDecider { calls: AtomicUsize::new(0), follow_up: follow_up.clone() });
        let d_dep: Arc<dyn Decider> = d.clone();
        let mut r = rig(decider(|_, _| unreachable!(), false), Level::Supervised, true, world(unchanged_record, not_checked), move |p| {
            with_vision(true)(p);
            p.deps.general = true;
            p.deps.decider = d_dep;
            let a = full_agent.clone();
            p.deps.saved_agents = Arc::new(move || vec![a.clone()]);
        }).await;
        r.autopilot.store(true, Ordering::SeqCst);
        r.core.lock().unwrap().profile = Some(full_pid);
        goal(&mut r.app, "I want to pick Alice and update her email field").await;
        let _ = r.app.goal_over().await;
        assert_eq!(r.count("driver/act"), 1, "unverified record click must not allow queued {follow_up:?}");
        assert_eq!(r.count("driver/cue"), 0, "Full Access must still emit zero approval prompts");
        assert_eq!(d.calls.load(Ordering::SeqCst), 2, "planner must replan after dropping queued {follow_up:?}");
    }
}

#[tokio::test]
async fn image_skip_reason_logs_exact_code_and_avoids_false_screen_recording_warning() {
    for (wire_reason, expected_log, expected_warning, forbid_sr) in [
        ("timeout", "timeout", "timed out", true),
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
