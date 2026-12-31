//! Planned tasks across one display, end to end: a fake Mac with several windows, one of them bound, that changes
//! as the Host switches windows and acts.
use super::*;
use serde_json::Value;

/// (app, bundle, pid, window, title, element labels). Bound at start: System Settings.
const WINDOWS: [(&str, &str, u32, u32, &str, &[&str]); 5] = [
    ("Finder", "com.apple.finder", 101, 11, "Finder test", &["report old.txt", "report new.txt", "notes.txt"]),
    ("System Settings", "com.apple.systempreferences", 102, 22, "General", &["About", "Storage"]),
    ("Font Book", "com.apple.FontBook", 103, 33, "All Fonts", &["Helvetica", "Menlo"]),
    ("TextEdit", "com.apple.TextEdit", 104, 44, "report new 2.txt", &["Other document"]),
    ("TextEdit", "com.apple.TextEdit", 104, 55, "report new.txt", &["Requested document"]),
];
const FINDER: usize = 0;
const SETTINGS: usize = 1;
const FONTS: usize = 2;
const SIBLING: usize = 3;
const DOCUMENT: usize = 4;

#[derive(Default)]
struct Mac {
    bound: usize,
    minimized: bool,
    /// The window the last cue named, brought forward by `driver/navigate`.
    cued: Option<usize>,
    clicked: Vec<(usize, String)>,
    /// Keys pressed, and what had been clicked last by then.
    keys: Vec<(String, String)>,
    /// TextEdit windows that appear after the Finder open shortcut, sibling first.
    documents: usize,
    /// The helper says which row is selected: whatever was clicked last, or this one whatever is clicked.
    tells: bool,
    /// The helper sees a click change what was clicked.
    proves: bool,
    stuck_on: Option<&'static str>,
    looks: i64,
    /// Every look shows a ticking clock.
    repaints: bool,
    /// Every look shows the controls somewhere else.
    drifts: bool,
    /// The first act is refused as stale.
    stale_once: bool,
    /// The first click opens another page in its window.
    opens: bool,
    /// No window can be bound until one is chosen from the list.
    nowhere: bool,
    /// This window is under another one until it is brought forward.
    covered: Option<usize>,
    /// The first click leaves its window under another one.
    covers_once: bool,
    /// Bringing a window forward changes nothing: something stays on top.
    stays_covered: bool,
    /// The person touches the mouse until the helper has been asked this many times.
    busy: usize,
    /// They touch it again in every pause: busy when a step is about to go, quiet right after.
    bursts: bool,
    /// This many looks catch the window still drawing.
    unsettled: usize,
    /// They pressed Escape.
    escaped: bool,
    /// They press Escape once, during this request to the helper.
    escapes_during: Option<&'static str>,
    escaped_at: Option<std::time::Instant>,
    /// The helper only says when Escape was last pressed, as it does once something else has happened since.
    forgets: bool,
}

impl Mac {
    fn elements(&self) -> Vec<Value> {
        let shift = if self.drifts { self.looks % 5 * 3 } else { 0 };
        let mut list: Vec<Value> = WINDOWS[self.bound].5.iter().enumerate()
            .map(|(i, label)| json!({"ref":format!("e{}", i + 1),"role":"AXRow","label":label,"enabled":true,
                "frame":[1, 1 + 12 * i as i64 + shift, 50, 8],"value":null,"actions":["press"],"sidebar":self.bound == SETTINGS}))
            .collect();
        if self.tells {
            let last = self.stuck_on.map(str::to_string).or_else(|| self.clicked.last().map(|(_, l)| l.clone()));
            for row in &mut list { if last.as_deref() == row["label"].as_str() { row["selected"] = json!(true) } }
        }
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
        if self.escapes_during == Some(method) { (self.escapes_during, self.escaped_at) = (None, Some(std::time::Instant::now())) }
        Some(match method {
            // An open request can first be checked against installed apps.
            // Unknown names go back to the ordinary desktop planner.
            "driver/resolve_app" => {
                let name = p["name"].as_str().unwrap_or_default();
                match WINDOWS.iter().find(|w| w.0.eq_ignore_ascii_case(name)) {
                    Some(w) => json!({"app": w.0, "bundle_id": w.1}),
                    None => json!({"__error": "app_not_found"}),
                }
            }
            "driver/desktop" => {
                let count = if self.keys.iter().any(|(key, _)| key == "cmd+down") { self.documents } else { 0 };
                let windows: Vec<Value> = WINDOWS.iter().take(SIBLING + count).enumerate()
                    .map(|(i, w)| json!({"id":format!("w{}", i + 1),"app":w.0,"bundle_id":w.1,"pid":w.2,"window":w.3,
                        "title":w.4,"minimized":i == FONTS && self.minimized,"bound":i == self.bound}))
                    .collect();
                json!({"windows":windows,"apps":["Finder","System Settings","Font Book"],"image":null})
            }
            "driver/idle" if self.escaped_at.is_some() => {
                let ms = self.escaped_at.unwrap().elapsed().as_millis() as u64;
                json!({"idle_ms":if self.forgets { 3000 } else { ms },"front":true,"escaped":!self.forgets,"escape_ms":ms})
            }
            "driver/idle" => {
                self.busy = if self.bursts { 1 - self.busy.min(1) } else { self.busy };
                let ms = if self.bursts { if self.busy == 1 { 0 } else { 3000 } } else if self.busy > 0 { self.busy -= 1; 0 } else { 3000 };
                json!({"idle_ms":ms,"front":true,"escaped":false,"escape_ms":if self.escaped { 0 } else { 86_400_000 }})
            }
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
                if self.unsettled > 0 {
                    self.unsettled -= 1;
                    (o["withheld"], o["elements"]) = (json!("incoherent"), json!([]));
                    return Some(o);
                }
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
                    if let Some(keys) = p["proposal"]["keys"].as_str() {
                        self.keys.push((keys.into(), self.clicked.last().map(|(_, l)| l.clone()).unwrap_or_default()));
                    }
                    let at = p["proposal"]["ref"].as_str().and_then(|r| r.strip_prefix('e')).and_then(|n| n.parse::<usize>().ok());
                    if let Some(label) = at.and_then(|n| WINDOWS[self.bound].5.get(n.wrapping_sub(1))) {
                        self.clicked.push((self.bound, label.to_string()));
                        if std::mem::take(&mut self.covers_once) { self.covered = Some(self.bound) }
                    }
                }
                let (status, effects, detail) = if stale { ("stale", 0, "frame_changed") } else if self.proves && p["proposal"]["ref"].is_string() { ("verified", 1, "verified") } else { ("not_checked", 1, "not_checked") };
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
    /// This call (from 0) doesn't answer until it is cancelled or two seconds pass. `usize::MAX`: each takes a moment.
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
            if self.slow == Some(usize::MAX) { sleep(Duration::from_millis(40)).await }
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
/// The next step towards picking two files, from what the model is shown: a look that was thrown away skips nothing.
fn two_files(r: &DecisionRequest) -> Vec<Verb> {
    let picked = |label: &str| r.observation.elements.iter().any(|e| e.label == format!("Selected {label}"));
    vec![if !picked("report old.txt") { press(1) } else if !picked("notes.txt") { press(3) } else { done() }]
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

/// Live on 2026-12-22: a wait left no trace, so the model asked for the same one until the task gave up.
#[tokio::test]
async fn a_wait_is_remembered_and_the_step_after_it_follows_by_itself() {
    let (mut r, mac, planner) = start(|_| {}, None, |n, r| match n {
        0 => vec![switch(r, "Finder")],
        1 => vec![Verb::Wait { predicate: apex_core::computer_live::WaitPredicate::WindowChanged, target: None, seconds: 1 }, press(3)],
        _ => vec![done()],
    }).await;
    let from = std::time::Instant::now();
    goal(&mut r.app, "I want my notes.txt picked out over in Finder").await;
    ends_once(&mut r).await;
    assert!(from.elapsed() >= Duration::from_secs(1));
    assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")]);
    let seen = planner.seen.lock().unwrap();
    assert_eq!(seen.len(), 3, "one answer for the wait and the click");
    assert!(seen[2].contains("Waited 1 second on “Finder test”."), "{}", seen[2]);
}

/// "Open the report" in Finder is a click that selects it and the key that opens it, from one answer of the model.
#[tokio::test]
async fn a_file_is_selected_and_then_opened() {
    let open = |n: usize| Verb::OpenItem { target: format!("e{n}") };
    // With nothing that says what is selected, only a click seen to change the row counts.
    for (tells, proves, stuck_on, opened) in [(false, true, None, true), (false, false, None, false), (true, false, None, true), (true, true, Some("notes.txt"), false)] {
        let (mut r, mac, planner) = start(move |m| { m.bound = FINDER; m.tells = tells; m.proves = proves; m.stuck_on = stuck_on }, None,
            move |n, _| if n == 0 { vec![open(2)] } else { vec![done()] }).await;
        goal(&mut r.app, "I need to see what's in the newer one of the two reports").await;
        ends_once(&mut r).await;
        let mac = mac.lock().unwrap();
        assert_eq!(mac.clicked, [hit(FINDER, "report new.txt")], "{tells} {stuck_on:?}");
        let want: Vec<(String, String)> = if opened { vec![("cmd+down".into(), "report new.txt".into())] } else { vec![] };
        assert_eq!(mac.keys, want, "nothing is opened unless it is what is selected: {tells} {proves} {stuck_on:?}");
        if opened {
            assert_eq!(planner.calls.load(Ordering::SeqCst), 2);
            let history = planner.seen.lock().unwrap();
            assert!(history[1].contains("Asked Finder to open “report new.txt”"), "{history:?}");
            assert!(!history[1].contains("Opened “report new.txt”"), "{history:?}");
        }
    }
    // Ruled out, or not in Finder: nothing is touched.
    for (bound, text) in [(FINDER, "Look around in here but don't open the report"), (FONTS, "I'd like a closer look at Menlo please")] {
        let (mut r, mac, _) = start(move |m| m.bound = bound, None, move |n, _| if n == 0 { vec![open(2)] } else { vec![done()] }).await;
        goal(&mut r.app, text).await;
        r.app.goal_over().await;
        assert!(clicked(&mac).is_empty() && mac.lock().unwrap().keys.is_empty(), "{text}");
    }
}

#[tokio::test]
async fn document_handoff_follows_only_the_new_report_and_discards_finder_steps() {
    for (documents, expected) in [(2, DOCUMENT), (1, FINDER)] {
        let (mut r, mac, planner) = start(|m| { m.tells = true; m.documents = documents }, None, |n, r| match n {
            0 => vec![switch(r, "Finder")],
            // This trailing click belongs to the old Finder view and must never run after opening.
            1 => vec![Verb::OpenItem { target: "e2".into() }, press(3)],
            _ => vec![done()],
        }).await;
        goal(&mut r.app, "In Finder I'd like to see what's in the newer one of the two reports").await;
        ends_once(&mut r).await;
        let mac = mac.lock().unwrap();
        assert_eq!(mac.clicked, [hit(FINDER, "report new.txt")]);
        assert_eq!(mac.keys, [("cmd+down".into(), "report new.txt".into())]);
        assert_eq!(mac.bound, expected);
        let history = planner.seen.lock().unwrap();
        assert_eq!(history[2].contains("opened in “TextEdit”"), expected == DOCUMENT, "{history:?}");
    }
}

#[tokio::test]
async fn document_handoff_also_applies_to_the_finder_shortcut() {
    let (mut r, mac, _) = start(|m| {
        m.bound = FINDER;
        m.tells = true;
        m.stuck_on = Some("report new.txt");
        m.documents = 2;
    }, None, |_, request| match request.planned.as_deref() {
        // The exact-command path can ask first. Only the desktop planner runs a queue.
        Some([]) => vec![Verb::Wait { predicate: apex_core::computer_live::WaitPredicate::WindowChanged, target: None, seconds: 1 },
            Verb::PressKey { keys: "cmd+down".into() }, press(3)],
        _ => vec![done()],
    }).await;
    goal(&mut r.app, "Please open the selected report in Finder").await;
    let events = r.app.goal_over().await;
    assert!(events.iter().any(is_end), "{events:?}");
    assert_eq!(r.count("driver/resolve_app"), 1);
    let mac = mac.lock().unwrap();
    assert!(mac.clicked.is_empty());
    assert_eq!(mac.keys, [("cmd+down".into(), String::new())]);
    assert_eq!(mac.bound, DOCUMENT);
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

/// Live on 2026-12-22: a touch of the mouse while the model was thinking, with no window bound yet, paused the task for
/// good.
#[tokio::test]
async fn a_touch_before_there_is_a_window_only_delays_the_task() {
    let (mut r, mac, _) = start(|m| { m.nowhere = true; m.busy = 3 }, Some(0), |_, r| match r.observation.app.as_str() {
        "Font Book" if r.observation.elements.iter().any(|e| e.label == "Selected Menlo") => vec![done()],
        "Font Book" => vec![press(2)],
        _ => vec![switch(r, "Font Book")],
    }).await;
    goal(&mut r.app, "I'd like to look at Menlo over in Font Book").await;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FONTS, "Menlo")]);
}

#[tokio::test]
async fn escape_before_there_is_a_window_leaves_the_task_held() {
    let (mut r, mac, planner) = start(|m| { m.nowhere = true; m.escaped = true; m.busy = 1 }, Some(0), |_, r| vec![switch(r, "Font Book")]).await;
    goal(&mut r.app, "I'd like to look at Menlo over in Font Book").await;
    r.app.until(|v| v["phase"] == "held").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(planner.calls.load(Ordering::SeqCst), 1);
    assert!(clicked(&mac).is_empty());
}

/// Live on 2026-12-22: one look caught System Settings changing pages, and that ended a task half done.
#[tokio::test]
async fn a_window_that_is_still_drawing_is_looked_at_again() {
    let (mut r, mac, _) = start(|m| { m.bound = FINDER; m.unsettled = 2 }, None, |n, _| vec![if n == 0 { press(3) } else { done() }]).await;
    goal(&mut r.app, "I want my notes.txt picked out over in Finder").await;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FINDER, "notes.txt")]);
    // A window that never settles still ends the task, and says so.
    let (mut r, mac, planner) = start(|m| { m.bound = FINDER; m.unsettled = usize::MAX }, None, |_, _| vec![press(3)]).await;
    goal(&mut r.app, "I want my notes.txt picked out over in Finder").await;
    let seen = r.app.goal_over().await;
    assert!(last_shelf(&seen).contains("changed while I was looking"), "{seen:?}");
    assert!(clicked(&mac).is_empty() && planner.calls.load(Ordering::SeqCst) == 0);
}

/// The same in the middle of a task, where the first step is already done.
#[tokio::test]
async fn a_window_still_drawing_after_a_step_is_looked_at_again() {
    let (mut r, mac, _) = start(|m| m.bound = FINDER, None, |_, r| two_files(r)).await;
    goal(&mut r.app, "I want report old.txt and then notes.txt picked out").await;
    timeout(Duration::from_secs(3), async { while clicked(&mac).is_empty() { sleep(Duration::from_millis(2)).await } }).await.unwrap();
    mac.lock().unwrap().unsettled = 2;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FINDER, "report old.txt"), hit(FINDER, "notes.txt")]);
}

/// One Escape counts whenever it came, even before the look the step was chosen from.
#[tokio::test]
async fn escape_while_the_windows_are_listed_still_holds_the_task() {
    let (mut r, mac, _) = start(|m| { m.nowhere = true; m.escapes_during = Some("driver/desktop") }, Some(0), |_, r| vec![switch(r, "Font Book")]).await;
    goal(&mut r.app, "I'd like to look at Menlo over in Font Book").await;
    r.app.until(|v| v["phase"] == "held").await;
    assert_eq!(mac.lock().unwrap().bound, SETTINGS, "no window was switched to");
    assert!(clicked(&mac).is_empty());
}

/// The helper tells of a takeover only while it watches a window: not while one is opening, nor before planning began.
#[tokio::test]
async fn escape_while_no_window_is_watched_holds_the_task_before_its_next_step() {
    for (during, calls) in [("driver/navigate", 1), ("driver/observe", 0)] {
        let (mut r, mac, planner) = start(|m| m.escapes_during = Some(during), None, |n, r| match n {
            0 => vec![switch(r, "Font Book")],
            1 => vec![press(2)],
            _ => vec![done()],
        }).await;
        goal(&mut r.app, "I'd like to look at Menlo over in Font Book").await;
        r.app.until(|v| v["phase"] == "held").await;
        assert!(clicked(&mac).is_empty(), "{during}");
        assert_eq!(planner.calls.load(Ordering::SeqCst), calls, "{during}");
    }
}

/// Someone working in short bursts is not asked to pay for a model call after each.
#[tokio::test]
async fn a_task_with_no_window_stops_waiting_after_five_interruptions() {
    let (mut r, _, planner) = start(|m| { m.nowhere = true; m.bursts = true }, Some(usize::MAX), |_, r| vec![switch(r, "Font Book")]).await;
    goal(&mut r.app, "I'd like to look at Menlo over in Font Book").await;
    r.app.until(|v| v["phase"] == "held").await;
    assert_eq!(planner.calls.load(Ordering::SeqCst), 6);
}

#[tokio::test]
async fn a_request_that_rules_out_changes_still_opens_what_it_names() {
    let (mut r, mac, _) = start(|m| m.bound = FINDER, None, |n, r| match n {
        0 => vec![switch(r, "System Settings")],
        1 => vec![press(2)],
        2 => vec![switch(r, "Finder")],
        3 => vec![press(3)],
        _ => vec![done()],
    }).await;
    goal(&mut r.app, "Open System Settings and show the Storage page. Then go to Finder and select notes.txt in the Finder test window. Don't change any settings or files.").await;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(SETTINGS, "Storage"), hit(FINDER, "notes.txt")]);
    assert_eq!(r.count("driver/act"), 2);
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
    let (mut r, mac, _) = start(|m| { m.bound = FINDER; m.covers_once = true }, None,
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

/// Review on 2026-12-22: Pause and then Play left the Island blank, and the task came back with the next request.
#[tokio::test]
async fn play_after_pause_goes_on_with_the_task() {
    let (mut r, mac, planner) = start(|m| m.bound = FINDER, Some(0), |_, r| two_files(r)).await;
    goal(&mut r.app, "I want report old.txt and then notes.txt picked out").await;
    until_calls(&planner, 1).await;
    r.app.send("pause", json!({})).await;
    r.app.until(|v| v["phase"] == "paused").await;
    assert!(clicked(&mac).is_empty());
    r.app.send("resume", json!({})).await;
    ends_once(&mut r).await;
    assert_eq!(clicked(&mac), [hit(FINDER, "report old.txt"), hit(FINDER, "notes.txt")]);
}

/// Review on 2026-12-22: Escape and then a touch of the mouse made the task forget the Escape and go on by itself.
#[tokio::test]
async fn escape_and_then_the_mouse_never_goes_on_alone() {
    let (mut r, mac, planner) = start(|m| { m.bound = FINDER; m.escapes_during = Some("driver/act"); m.forgets = true }, None, |_, r| two_files(r)).await;
    goal(&mut r.app, "I want report old.txt and then notes.txt picked out").await;
    r.app.until(|v| v["phase"] == "held").await;
    let calls = planner.calls.load(Ordering::SeqCst);
    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/takeover","params":{"session":r.app.session,"reason":"pointer"}}));
    sleep(Duration::from_millis(1400)).await;
    assert_eq!((planner.calls.load(Ordering::SeqCst), clicked(&mac).len()), (calls, 1), "it stays stopped");
}
