//! Planned tasks across one display, end to end: a fake Mac with several windows, one of them bound, that changes
//! as the Host switches windows and acts.
use super::*;
use serde_json::Value;

/// (app, bundle, pid, window, title, element labels). Bound at start: System Settings.
const WINDOWS: [(&str, &str, u32, u32, &str, &[&str]); 3] = [
    ("Finder", "com.apple.finder", 101, 11, "Finder test", &["report old.txt", "report new.txt", "notes.txt"]),
    ("System Settings", "com.apple.systempreferences", 102, 22, "General", &["About", "Storage"]),
    ("Font Book", "com.apple.FontBook", 103, 33, "All Fonts", &["Helvetica", "Menlo"]),
];
const FINDER: usize = 0;
const SETTINGS: usize = 1;
const FONTS: usize = 2;

#[derive(Default)]
struct Mac {
    bound: usize,
    minimized: bool,
    /// The window the last cue named, brought forward by `driver/navigate`.
    cued: Option<usize>,
    clicked: Vec<(usize, String)>,
    looks: i64,
    /// Every look shows a ticking clock.
    repaints: bool,
    /// Every look shows the controls somewhere else.
    drifts: bool,
    renamed: bool,
    cover_after_first: bool,
    /// The first act is refused as stale.
    stale_once: bool,
    /// The first click opens another page in its window.
    opens: bool,
    /// No window can be bound until one is chosen from the list.
    nowhere: bool,
    /// This window is under another one until it is brought forward.
    covered: Option<usize>,
    /// Bringing a window forward changes nothing: something stays on top.
    stays_covered: bool,
}

impl Mac {
    fn elements(&self) -> Vec<Value> {
        let shift = if self.drifts { self.looks % 5 * 3 } else { 0 };
        let mut list: Vec<Value> = WINDOWS[self.bound].5.iter().enumerate()
            .map(|(i, label)| json!({"ref":format!("e{}", i + 1),"role":"AXRow","label":label,"enabled":true,
                "frame":[1, 1 + 12 * i as i64 + shift, 50, 8],"value":null,"actions":["press"]}))
            .collect();
        if self.renamed { list[1]["label"] = json!("other.txt"); }
        for (i, (_, label)) in self.clicked.iter().filter(|(w, _)| *w == self.bound).enumerate() {
            list.push(json!({"ref":format!("e{}", 20 + i),"role":"AXStaticText","label":format!("Selected {label}"),
                "enabled":true,"frame":[1,70,50,8],"value":null,"actions":[]}));
        }
        if self.repaints {
            list.push(json!({"ref":"e40","role":"AXStaticText","label":format!("Updated {}", self.looks),
                "enabled":true,"frame":[1,90,50,8],"value":null,"actions":[]}));
        }
        list
    }
    fn title(&self) -> String {
        let title = WINDOWS[self.bound].4;
        if self.opens && !self.clicked.is_empty() { format!("{title} details") } else { title.into() }
    }
    fn answer(&mut self, method: &str, p: &Value) -> Option<Value> {
        Some(match method {
            "driver/desktop" => {
                let windows: Vec<Value> = WINDOWS.iter().enumerate()
                    .map(|(i, w)| json!({"id":format!("w{}", i + 1),"app":w.0,"bundle_id":w.1,"pid":w.2,"window":w.3,
                        "title":w.4,"minimized":i == FONTS && self.minimized,"bound":i == self.bound}))
                    .collect();
                json!({"windows":windows,"apps":["Finder","System Settings","Font Book"],"image":null})
            }
            "driver/idle" => json!({"idle_ms":3000,"front":true}),
            "driver/target" => {
                if let Some(i) = WINDOWS.iter().position(|w| p["window"] == w.3) { self.bound = i; self.nowhere = false }
                if self.nowhere { return Some(json!({"__error":"target_gone"})) }
                let w = WINDOWS[self.bound];
                json!({"app":w.0,"window_title":self.title(),"bound":true,"bundle_id":w.1,"pid":w.2,"window":w.3,
                    "preserved":p["preserve_window"] == true})
            }
            "driver/cue" => {
                let asked = &p["navigation"];
                if let Some(i) = WINDOWS.iter().position(|w| asked["window"] == w.3 && asked["pid"] == w.2 && asked["app_bundle"] == w.1) {
                    self.cued = Some(i)
                }
                if p["autopilot"] == true { json!({"pending":false,"prepared":true}) } else { json!({"pending":p["pending"]}) }
            }
            "driver/navigate" => {
                if let Some(i) = self.cued.take() {
                    self.bound = i;
                    if self.covered == Some(i) && !self.stays_covered { self.covered = None }
                    if i == FONTS { self.minimized = false }
                }
                json!({"action_id":p["action_id"],"accepted":true,"frontmost":true})
            }
            "driver/observe" => {
                self.looks += 1;
                let mut o = observation(p["view"].as_u64().unwrap());
                o["app"] = json!(WINDOWS[self.bound].0);
                o["window_title"] = json!(self.title());
                if self.covered == Some(self.bound) {
                    (o["withheld"], o["elements"]) = (json!("occluded"), json!([]));
                    return Some(o);
                }
                o["elements"] = json!(self.elements());
                if p["detail"] == "ax+safe-image-v1" { o["image"] = json!({"format":"jpeg","base64":"AQID"}) }
                o
            }
            "driver/act" => {
                let stale = std::mem::take(&mut self.stale_once);
                if !stale {
                    let at = p["proposal"]["ref"].as_str().and_then(|r| r.strip_prefix('e')).and_then(|n| n.parse::<usize>().ok());
                    if let Some(label) = at.and_then(|n| WINDOWS[self.bound].5.get(n.wrapping_sub(1))) {
                        self.clicked.push((self.bound, label.to_string()));
                        if self.cover_after_first && self.clicked.len() == 1 { self.covered = Some(self.bound) }
                    }
                }
                let (status, effects, detail) = if stale { ("stale", 0, "frame_changed") } else { ("not_checked", 1, "not_checked") };
                json!({"action_id":p["binding"]["action_id"],"view":p["binding"]["view"],
                    "status":status,"effects":effects,"detail":detail,"next_view":null})
            }
            _ => return default_reply(method, p),
        })
    }
}

type Script = dyn Fn(usize, &DecisionRequest) -> Vec<Verb> + Send + Sync;
/// A model that may answer with several steps, and may think long enough to be interrupted.
struct Planner {
    script: Box<Script>,
    calls: AtomicUsize,
    /// This call (from 0) doesn't answer until it is cancelled or two seconds pass.
    slow: Option<usize>,
    /// Goal and step history of every request.
    seen: StdMutex<Vec<String>>,
}
impl Decider for Planner {
    fn decide<'a>(&'a self, _c: &'a DecisionConfig, request: DecisionRequest, mut cancel: watch::Receiver<bool>)
        -> BoxFut<'a, Result<Decision, DecisionError>> {
        Box::pin(async move {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            self.seen.lock().unwrap().push(format!("{}\n{:?}", request.goal, request.planned));
            if self.slow == Some(n) {
                tokio::select! {
                    _ = cancel.wait_for(|c| *c) => return Err(DecisionError::Cancelled),
                    _ = sleep(Duration::from_secs(2)) => {}
                }
            }
            let mut steps = (self.script)(n, &request).into_iter().map(|v| prop(view_of(&request), v));
            let proposal = steps.next().expect("a step");
            Ok(Decision { proposal, more: steps.collect(), usage: Default::default() })
        })
    }
}

type Desk = Arc<StdMutex<Mac>>;
async fn start(set: impl FnOnce(&mut Mac), slow: Option<usize>,
    script: impl Fn(usize, &DecisionRequest) -> Vec<Verb> + Send + Sync + 'static) -> (Rig, Desk, Arc<Planner>) {
    start_voice("off", set, slow, script).await
}

async fn start_voice(voice: &str, set: impl FnOnce(&mut Mac), slow: Option<usize>,
    script: impl Fn(usize, &DecisionRequest) -> Vec<Verb> + Send + Sync + 'static) -> (Rig, Desk, Arc<Planner>) {
    let mut mac = Mac { bound: SETTINGS, minimized: true, ..Default::default() };
    set(&mut mac);
    let mac = Arc::new(StdMutex::new(mac));
    let planner = Arc::new(Planner { script: Box::new(script), calls: 0.into(), slow, seen: Default::default() });
    let (helper_mac, model_of) = (mac.clone(), planner.clone());
    let reply: Arc<Reply> = Arc::new(move |m, p| helper_mac.lock().unwrap().answer(m, p));
    let r = rig_voice(decider(click_then_finish, false), Level::Supervised, true, reply, move |p| {
        with_vision(true)(p);
        p.deps.general = true;
        p.deps.decider = model_of;
    }, voice, false).await;
    r.autopilot.store(true, Ordering::SeqCst);
    (r, mac, planner)
}

fn press(n: usize) -> Verb { Verb::Click { target: format!("e{n}") } }
fn done() -> Verb { Verb::Finish { refs: vec![] } }
/// The id of an app's window, read from the list the model was shown.
fn switch(r: &DecisionRequest, app: &str) -> Verb {
    let list = r.desktop.as_ref().expect("the planner sees the windows");
    let found = list["windows"].as_array().unwrap().iter().find(|w| w["app"] == app).expect("listed");
    Verb::SwitchWindow { window: found["id"].as_str().unwrap().into() }
}
/// The sentence a finished task ends on.
fn is_end(v: &Value) -> bool {
    v["event"] == "shelf" && v["message"]["spans"][0]["text"].as_str()
        .is_some_and(|t| t.starts_with("That looks done") || t == "All done")
}
fn clicked(mac: &Desk) -> Vec<(usize, String)> { mac.lock().unwrap().clicked.clone() }
fn hit(window: usize, label: &str) -> (usize, String) { (window, label.to_string()) }
/// Reads to the task's ending and checks there is no second one.
async fn ends_once(r: &mut Rig) {
    r.app.until(is_end).await;
    let after = r.app.quiet().await;
    assert!(!after.iter().any(is_end), "one ending: {after:?}");
}
async fn until_calls(planner: &Planner, n: usize) {
    timeout(Duration::from_secs(3), async {
        while planner.calls.load(Ordering::SeqCst) < n { sleep(Duration::from_millis(10)).await }
    }).await.expect("the model was asked");
}

#[tokio::test]
async fn a_task_switches_to_another_window_and_works_there() {
    let (mut r, mac, _) = start(|_| {}, None, |n, r| match n {
        0 => vec![switch(r, "Finder")],
        1 => vec![press(3)],
        _ => vec![done()],
    }).await;
    goal(&mut r.app, "I want my notes.txt picked out over in Finder").await;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")]);
}

#[tokio::test]
async fn a_task_can_start_with_no_window_to_work_in() {
    let (mut r, mac, _) = start(|m| m.nowhere = true, None, |n, r| match n {
        0 => { assert!(r.observation.elements.is_empty()); vec![press(1)] }
        1 => vec![switch(r, "Font Book")],
        2 => vec![press(2)],
        _ => vec![done()],
    }).await;
    goal(&mut r.app, "I'd like to look at Menlo over in Font Book").await;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FONTS, "Menlo")]);
}

/// Live on 2026-12-21: naming an app whose window was behind a full-size one ended the task at once with "Something is
/// covering that window".
#[tokio::test]
async fn a_covered_window_is_brought_forward_and_used() {
    let (mut r, mac, planner) = start(|m| { m.bound = FINDER; m.covered = Some(FINDER) }, None,
        |n, _| if n == 0 { vec![press(3)] } else { vec![done()] }).await;
    goal(&mut r.app, "I want my notes.txt picked out over in Finder").await;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")]);
    assert_eq!(planner.calls.load(Ordering::SeqCst), 2, "bringing it forward costs no model call");
}

#[tokio::test]
async fn an_exact_command_in_a_covered_window_is_done_once() {
    let (mut r, mac, _) = start(|m| { m.bound = FINDER; m.covered = Some(FINDER) }, None,
        |n, _| if n == 0 { vec![press(3)] } else { vec![done()] }).await;
    goal(&mut r.app, "Click notes.txt").await;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")]);
    assert_eq!(r.count("driver/act"), 1);
}

#[tokio::test]
async fn a_window_covered_partway_is_brought_back() {
    let (mut r, mac, _) = start(|m| { m.bound = FINDER; m.cover_after_first = true }, None,
        |n, _| match n { 0 => vec![press(1)], 1 => vec![press(3)], _ => vec![done()] }).await;
    goal(&mut r.app, "I want report old.txt and then notes.txt picked out").await;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FINDER, "report old.txt"), hit(FINDER, "notes.txt")]);
}

#[tokio::test]
async fn a_window_that_stays_covered_ends_the_task_and_says_so() {
    let (mut r, mac, planner) = start(|m| { m.bound = FINDER; m.covered = Some(FINDER); m.stays_covered = true }, None, |_, _| vec![press(1)]).await;
    goal(&mut r.app, "I want my notes.txt picked out over in Finder").await;
    let seen = r.app.goal_over().await;
    assert!(last_shelf(&seen).contains("covering"), "{seen:?}");
    assert!(r.count("driver/navigate") <= 3, "a bounded number of tries");
    assert!(clicked(&mac).is_empty());
    assert_eq!(planner.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_minimized_window_is_restored_and_used() {
    let (mut r, mac, planner) = start(|_| {}, None, |n, r| match n {
        0 => vec![switch(r, "Font Book")],
        1 => vec![press(1)],
        _ => vec![done()],
    }).await;
    goal(&mut r.app, "I'd like to have Helvetica showing in Font Book").await;
    ends_once(&mut r).await;
    assert!(!mac.lock().unwrap().minimized, "{:?}", planner.seen.lock().unwrap());
    assert_eq!(clicked(&mac), [hit(FONTS, "Helvetica")]);
}

#[tokio::test]
async fn an_unclear_request_asks_and_the_reply_is_used() {
    let (mut r, mac, planner) = start(|m| m.bound = FINDER, None, |n, _| match n {
        0 => vec![Verb::AskPerson { question: "Which report do you mean, the old one or the new one?".into() }],
        1 => vec![press(1)],
        _ => vec![done()],
    }).await;
    goal(&mut r.app, "I need the report picked out, you know the one").await;
    r.app.until(|v| v.to_string().contains("Which report do you mean")).await;
    r.app.quiet().await;
    assert_eq!(r.count("driver/act"), 0, "nothing is done while it asks");
    r.app.send("goal", json!({"text":"the old one","source":"typed"})).await;
    ends_once(&mut r).await;
    let seen = planner.seen.lock().unwrap();
    assert!(seen[1].contains("You asked") && seen[1].contains("the old one"), "{}", seen[1]);
    assert_eq!(clicked(&mac), [hit(FINDER, "report old.txt")]);
}

#[tokio::test]
async fn a_missing_thing_is_named_and_nothing_is_done() {
    let (mut r, _, _) = start(|m| m.bound = FINDER, None, |_, _| vec![Verb::NotFound { what: "Budget 2027.pdf".into() }]).await;
    goal(&mut r.app, "I'd like to see Budget 2027.pdf, it should be in here").await;
    let seen = r.app.goal_over().await;
    assert!(last_shelf(&seen).contains("Budget 2027.pdf"), "{seen:?}");
    assert_eq!(r.count("driver/act"), 0);
}

fn frame(r: &Rig, generation: u64, revision: u64) {
    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
        "params":{"session":r.app.session,"generation":generation,"revision":revision}}));
}

async fn until_request(r: &Rig, n: usize) {
    timeout(Duration::from_secs(3), async {
        while r.decider.calls.load(Ordering::SeqCst) < n { sleep(Duration::from_millis(5)).await }
    }).await.expect("the model was asked");
}

async fn held_task(voice: &str, script: impl Fn(usize, &DecisionRequest) -> Proposal + Send + Sync + 'static)
    -> (Rig, Desk, Arc<tokio::sync::Semaphore>) {
    let mac = Arc::new(StdMutex::new(Mac { bound: FINDER, repaints: true, ..Default::default() }));
    let helper = mac.clone();
    let hold = Arc::new(tokio::sync::Semaphore::new(0));
    let model = holding_decider(move |n, req| Ok(script(n, req)), hold.clone());
    let mut r = rig_voice(model, Level::Supervised, true,
        Arc::new(move |m, p| {
            let mut reply = helper.lock().unwrap().answer(m, p)?;
            if m == "driver/act" && reply["effects"] == 1 {
                reply["status"] = json!("verified");
                reply["detail"] = json!("selection_changed");
            }
            Some(reply)
        }), |p| {
            with_vision(true)(p);
            p.deps.general = true;
        }, voice, false).await;
    r.autopilot.store(true, Ordering::SeqCst);
    frame(&r, 1, 1);
    if voice == "live" {
        r.app.send("voice_token", json!({"route":"gemini_live"})).await;
        assert!(r.app.next().await.get("token").is_some());
        r.app.send("onset", json!({"epoch":0,"utterance":1})).await;
        r.app.until(|v| v["phase"] == "listening").await;
        r.app.send("goal", json!({"text":"I want my notes.txt picked out in here","source":"speech","epoch":0,"utterance":1})).await;
    } else {
        goal(&mut r.app, "I want my notes.txt picked out in here").await;
    }
    until_request(&r, 1).await;
    (r, mac, hold)
}

#[tokio::test]
async fn a_repaint_during_planning_retries_without_pixels_and_rechecks_before_clicking() {
    let (mut r, mac, hold) = held_task("off", |n, req| {
        let view = view_of(req);
        match n {
            0 => click(view, "e1"), // Cancelled before it answers.
            1 => {
                assert!(!req.allow_image && req.observation.image.is_none() && req.desktop_image.is_none());
                assert!(req.observation.elements.iter().any(|e| e.label == format!("Updated {view}")));
                click(view, "e3")
            }
            _ => {
                assert!(req.allow_image, "vision returns after a verified act");
                finish(view)
            }
        }
    }).await;
    let initial = mac.lock().unwrap().looks;
    frame(&r, 1, 2);
    until_request(&r, 2).await;
    frame(&r, 1, 3);
    // Both decisions saw a repaint while pending. Only the second can survive it.
    sleep(Duration::from_millis(80)).await;
    assert_eq!(r.decider.calls.load(Ordering::SeqCst), 2);
    assert_eq!(r.count("driver/act"), 0);
    hold.add_permits(1);
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")]);
    let log = r.log.lock().unwrap();
    let images: Vec<_> = log.iter().filter(|(m, _)| m == "driver/desktop").map(|(_, p)| p["image"].clone()).collect();
    assert_eq!(images[..2], [true, false]);
    let act = log.iter().find(|(m, _)| m == "driver/act").unwrap();
    assert_eq!(act.1["binding"]["view"], initial + 2, "dispatch uses a fresh look after the retry");
}

#[tokio::test]
async fn moving_focus_or_a_replaced_control_drops_the_retry_without_restoring_pixels() {
    for keyboard in [true, false] {
        let (mut r, mac, hold) = held_task("off", move |n, req| {
            let view = view_of(req);
            match n {
                0 => click(view, "e1"),
                1 if keyboard => press_key(view, "return"),
                1 => click(view, "e2"),
                2 => {
                    assert!(!req.allow_image);
                    assert!(req.planned.as_ref().unwrap().iter().any(|s| s.contains("changed before that step")));
                    click(view, "e3")
                }
                _ => finish(view),
            }
        }).await;
        // A unique label can follow a moving row, but a different label at the same ref must fail.
        mac.lock().unwrap().renamed = !keyboard;
        frame(&r, 1, 2);
        until_request(&r, 2).await;
        mac.lock().unwrap().renamed = false;
        frame(&r, 1, 3);
        sleep(Duration::from_millis(80)).await;
        hold.add_permits(1);
        ends_once(&mut r).await;
        assert_eq!(r.count("driver/act"), 1);
        assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")]);
    }
}

#[tokio::test]
async fn a_finish_from_before_a_repaint_needs_matching_evidence() {
    let (mut r, mac, hold) = held_task("off", |n, req| {
        let view = view_of(req);
        match n {
            0 | 1 => finish(view),
            2 => {
                assert!(!req.allow_image);
                click(view, "e3")
            }
            _ => finish(view),
        }
    }).await;
    frame(&r, 1, 2);
    until_request(&r, 2).await;
    // The AX list changes between the model's observation and its finish.
    frame(&r, 1, 3);
    sleep(Duration::from_millis(80)).await;
    hold.add_permits(1);
    let _ = r.app.goal_over().await;
    assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")]);
}

#[tokio::test]
async fn live_repaint_and_new_window_both_need_a_new_picture() {
    for voice in ["live", "off"] {
        let (mut r, mac, hold) = held_task(voice, |n, req| {
            assert!(req.allow_image);
            if n == 0 { click(view_of(req), "e1") } else if n < 3 { click(view_of(req), "e3") } else { finish(view_of(req)) }
        }).await;
        let initial = r.count("driver/observe");
        frame(&r, 1, 2);
        until_request(&r, 2).await;
        frame(&r, 2, 1);
        until_request(&r, 3).await;
        hold.add_permits(1);
        ends_once(&mut r).await;
        assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")]);
        let log = r.log.lock().unwrap();
        let details: Vec<_> = log.iter().filter(|(m, _)| m == "driver/observe").map(|(_, p)| p["detail"] != "ax").collect();
        assert_eq!(details[initial - 1..initial + 2], [true, voice == "live", true]);
    }
}

#[tokio::test]
async fn a_rejected_coordinate_keeps_the_retry_pixel_free() {
    let (mut r, mac, planner) = start(|m| m.bound = FINDER, Some(1), |n, req| {
        vec![match n {
            0 => press(1),
            1 => press(2),
            2 => {
                assert!(!req.allow_image);
                assert_eq!(req.last_receipt.as_ref().unwrap().view + 2, view_of(req), "a cancellation must preserve the receipt");
                Verb::ClickAt { at: [5, 15] }
            }
            3 => {
                assert!(!req.allow_image);
                assert!(req.planned.as_ref().unwrap().iter().any(|s| s.contains("no picture")));
                press(3)
            }
            _ => done(),
        }]
    }).await;
    frame(&r, 1, 1);
    goal(&mut r.app, "I want report old.txt and then notes.txt picked out").await;
    until_calls(&planner, 2).await;
    frame(&r, 1, 2);
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FINDER, "report old.txt"), hit(FINDER, "notes.txt")]);
}

#[tokio::test]
async fn a_window_that_repaints_on_every_look_still_gets_done() {
    let (mut r, mac, _) = start(|m| { m.bound = FINDER; m.repaints = true }, None,
        |n, _| if n == 0 { vec![press(3)] } else { vec![done()] }).await;
    goal(&mut r.app, "I want my notes.txt picked out in here").await;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")]);
}

#[tokio::test]
async fn a_moved_or_stale_step_is_aimed_again_and_never_ends_the_task() {
    for (drifts, stale_once) in [(true, false), (false, true)] {
        let (mut r, mac, _) = start(move |m| { m.bound = FINDER; m.drifts = drifts; m.stale_once = stale_once }, None,
            // Asks for the click again after a refusal, and finishes once it shows as selected.
            |_, r: &DecisionRequest| {
                let selected = r.observation.elements.iter().any(|e| e.label.starts_with("Selected"));
                vec![if selected { done() } else { press(3) }]
            }).await;
        goal(&mut r.app, "I want my notes.txt picked out in here").await;
        ends_once(&mut r).await;
        assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")], "drifts={drifts} stale={stale_once}");
    }
}

#[tokio::test]
async fn two_steps_in_one_reply_cost_one_model_call() {
    let (mut r, mac, planner) = start(|m| m.bound = FINDER, None,
        |n, _| if n == 0 { vec![press(1), press(3)] } else { vec![done()] }).await;
    goal(&mut r.app, "I want report old.txt and then notes.txt picked out").await;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FINDER, "report old.txt"), hit(FINDER, "notes.txt")]);
    assert_eq!(planner.calls.load(Ordering::SeqCst), 2, "one for both steps, one to finish");
}

#[tokio::test]
async fn a_second_step_is_dropped_when_the_window_changed() {
    let (mut r, mac, planner) = start(|m| { m.bound = FINDER; m.opens = true }, None,
        |n, _| if n == 0 { vec![press(1), press(3)] } else { vec![done()] }).await;
    goal(&mut r.app, "I want report old.txt and then notes.txt picked out").await;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FINDER, "report old.txt")]);
    assert_eq!(planner.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_pointer_takeover_resumes_by_itself_once_the_person_is_idle() {
    let (mut r, mac, planner) = start(|m| m.bound = FINDER, Some(1),
        |n, _| if n == 0 { vec![press(3)] } else { vec![done()] }).await;
    goal(&mut r.app, "I want my notes.txt picked out in here").await;
    until_calls(&planner, 2).await;
    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/takeover","params":{"session":r.app.session,"reason":"pointer"}}));
    r.app.until(|v| v["phase"] == "held").await;
    // No Continue is sent.
    ends_once(&mut r).await;
    assert!(r.count("driver/idle") >= 1);
    assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")]);
}

#[tokio::test]
async fn live_speech_interrupts_an_outstanding_click_before_the_final_correction() {
    let (mut r, mac, planner) = start_voice("live", |m| m.bound = FINDER, Some(0), |n, _| match n {
        0 => vec![press(1)],
        1 => vec![press(3)],
        _ => vec![done()],
    }).await;
    r.app.send("voice_token", json!({"route":"gemini_live"})).await;
    assert!(r.app.next().await.get("token").is_some());
    r.app.send("onset", json!({"epoch":0,"utterance":1})).await;
    r.app.until(|v| v["phase"] == "listening").await;
    r.app.send("goal", json!({"text":"I want report old.txt picked out in here","source":"speech","epoch":0,"utterance":1})).await;
    until_calls(&planner, 1).await;
    let before = r.count("driver/observe");
    r.app.send("onset", json!({"epoch":0,"utterance":2})).await;
    r.app.until(|v| v["phase"] == "listening").await;
    assert!(clicked(&mac).is_empty());
    assert_eq!(r.count("driver/act"), 0);
    r.app.send("goal", json!({"text":"actually notes.txt instead","source":"speech","epoch":0,"utterance":2})).await;
    ends_once(&mut r).await;
    assert!(r.count("driver/observe") > before);
    assert!(planner.seen.lock().unwrap()[1].contains("notes.txt instead"));
    assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")]);
}

#[tokio::test]
async fn a_correction_joins_the_same_task() {
    let (mut r, mac, planner) = start(|m| m.bound = FINDER, Some(1), |n, _| match n {
        0 => vec![press(1)],
        2 => vec![press(3)],
        _ => vec![done()],
    }).await;
    goal(&mut r.app, "I want report old.txt picked out in here").await;
    until_calls(&planner, 2).await;
    r.app.send("goal", json!({"text":"and notes.txt as well","source":"typed"})).await;
    ends_once(&mut r).await;
    let seen = planner.seen.lock().unwrap();
    let after = &seen[2];
    assert!(after.contains("report old.txt") && after.contains("notes.txt as well"), "both are seen: {after}");
    assert!(after.contains("Clicked"), "the history is kept: {after}");
    assert_eq!(clicked(&mac), [hit(FINDER, "report old.txt"), hit(FINDER, "notes.txt")]);
}

#[tokio::test]
async fn finishing_after_a_correction_ends_once() {
    let (mut r, _, planner) = start(|m| m.bound = FINDER, Some(1),
        |n, _| if n == 0 { vec![press(3)] } else { vec![done()] }).await;
    goal(&mut r.app, "I want my notes.txt picked out in here").await;
    until_calls(&planner, 2).await;
    r.app.send("goal", json!({"text":"that is all I need","source":"typed"})).await;
    ends_once(&mut r).await;
    assert_eq!(r.count("driver/act"), 1);
    assert!(r.core.lock().unwrap().goal.is_none());
}
