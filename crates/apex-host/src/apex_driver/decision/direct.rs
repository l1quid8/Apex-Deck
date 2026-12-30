//! Local operations initiated by an unambiguous request. Only the
//! helper sees the original document contents or the rest of the tab list.
//! A model cannot propose this operation or choose any of its arguments.

use super::{confirm_and_act, Dispatch, Goal, Level, ReceiptStatus, Run};
use super::super::session::{DocumentMenu, GuardedEdit, InventoryCount as Count, ItemSource, WebSource};
use apex_core::computer_live::is_element_ref;
use serde_json::{json, Value};
mod item;
use super::super::navigation::{self, Navigation};
use item::Action as ItemAction;

pub(super) fn names_document(name: &str) -> bool {
    name.split_whitespace().any(item::text_leaf)
}

#[derive(Clone,Copy,Eq,PartialEq)]
pub(super) enum AddressPhase { Stage, Load }

impl AddressPhase {
    fn name(self) -> &'static str {
        match self { Self::Stage => "stage", Self::Load => "load" }
    }
    fn evidence(self) -> &'static str {
        match self { Self::Stage => "address_staged", Self::Load => "address_loaded" }
    }
}

pub(super) enum Operation<'a> {
    Guarded(&'a GuardedEdit),
    NewLine(&'a str),
    Focus(&'a str, Option<u8>),
    Append { name: &'a str, text: &'a str, windows: Option<u8> },
    Replace(&'a str, &'a str),
    Select(&'a str, u32),
    Undo,
    Save,
    Tab(&'a str, Option<u8>),
    OpenLink(&'a str, Option<WebSource>),
    Address(Navigation,AddressPhase),
    Item(ItemAction, &'a str, Option<ItemSource<'a>>),
    OpenDocument { name: &'a str, application: &'a str },
}

impl Operation<'_> {
    fn count(&self) -> Option<u8> {
        match self {
            Self::Focus(_,n) | Self::Append { windows:n, .. } | Self::Tab(_,n) => *n,
            _ => None,
        }
    }

    fn source(&self) -> Option<&'static str> {
        match self {
            Self::OpenLink(_,source) => source.map(WebSource::name),
            Self::Address(..) => Some("blank"),
            Self::Item(_,_,source) => source.map(ItemSource::name),
            _ => None,
        }
    }

    fn phase(&self) -> Option<AddressPhase> {
        match self { Self::Address(_,phase) => Some(*phase), _ => None }
    }

    fn wire(&self) -> Value {
        let mut op = match self {
            Self::Guarded(GuardedEdit::LineAfter { expected, text }) =>
                json!({"kind":"line_after","expected":expected,"text":text}),
            Self::Guarded(GuardedEdit::InsertAfter { expected, text }) =>
                json!({"kind":"insert_after","expected":expected,"text":text,"scope":"focused_editor"}),
            Self::Guarded(GuardedEdit::FillBlank { text }) =>
                json!({"kind":"fill_blank","text":text}),
            Self::Guarded(GuardedEdit::ReplaceSelection { unit, text }) =>
                json!({"kind":"replace_selection","unit":unit.name(),"text":text}),
            Self::Guarded(GuardedEdit::ReplaceLine { heading, named, find, text }) =>
                // Not "replace_line": that one changed a whole line, and only where file and first line both had the name.
                json!({"kind":"replace_words","scope":if *named { "named" } else { "heading" },
                    "heading":heading,"find":find,"text":text}),
            Self::NewLine(text) => json!({"kind":"new_line","text":text}),
            Self::Focus(name,_) => json!({"kind":"focus","name":name}),
            Self::Append { name, text, .. } => json!({"kind":"append","name":name,"text":text}),
            Self::Replace(find, text) => json!({"kind":"replace","find":find,"text":text}),
            Self::Select(find, n) => json!({"kind":"select","find":find,"ordinal":n}),
            Self::Undo => json!({"kind":"undo"}),
            Self::Save => json!({"kind":"save"}),
            Self::Tab(title,_) => json!({"title":title}),
            Self::Address(nav,phase) => json!({"browser":nav.browser,"address":nav.url.as_str(),"phase":phase.name()}),
            Self::OpenLink(title,_) => json!({"title":title,"disposition":"new_active"}),
            Self::Item(action,name,source) => {
                let mut request = json!({"action":action.wire(),"name":name});
                if let Some(ItemSource::Folder(parent)) = source {
                    request["parent"] = json!(parent);
                }
                request
            }
            Self::OpenDocument { name, application } =>
                json!({"action":"open_document","name":name,"application":application}),
        };
        if let Some(source) = self.source() { op["source"] = json!(source); }
        if let Some(n) = self.count() {
            let key = if matches!(self, Self::Tab(..)) { "tab_count" } else { "window_count" };
            op[key] = json!(n);
        }
        op
    }

    fn question(&self) -> String {
        match self {
            // These say what the helper does: `LiveDocumentOperation.resolve` and `LiveDocumentHeading.fits`.
            Self::Guarded(GuardedEdit::LineAfter { expected, text }) =>
                format!("Add “{text}” on a new line at the end, if “{expected}” is all this document says?"),
            Self::Guarded(GuardedEdit::InsertAfter { text, .. }) =>
                format!("Insert “{text}” at the verified cursor without sending?"),
            Self::Guarded(GuardedEdit::FillBlank { text }) =>
                format!("Type “{text}” in this blank document?"),
            Self::Guarded(GuardedEdit::ReplaceSelection { unit, text }) =>
                format!("Replace the selected {} with “{text}”?", unit.name()),
            Self::Guarded(GuardedEdit::ReplaceLine { heading, named:true, find, text }) =>
                format!("Replace “{find}” with “{text}” in the open document whose name or first line is “{heading}”?"),
            Self::Guarded(GuardedEdit::ReplaceLine { heading, named:false, find, text }) =>
                format!("Replace “{find}” with “{text}” in the open document whose first line is “{heading}”?"),
            Self::NewLine(text) => format!("Add “{text}” on a new line at the end of this document?"),
            Self::Focus(name,None) => format!("Bring the open document “{name}” to the front?"),
            Self::Focus(name,Some(n)) =>
                format!("Bring “{name}” forward if this app has exactly {n} document windows?"),
            Self::Append { name, text, windows:None } => format!("Append “{text}” to the end of “{name}”?"),
            Self::Append { name, text, windows:Some(n) } =>
                format!("Append “{text}” to “{name}” if this app still has {n} document windows?"),
            Self::Replace(find, text) => format!("Replace “{find}” with “{text}” in this document?"),
            Self::Select(find, n) => format!("Select occurrence {n} of “{find}” in this document?"),
            Self::Undo => "Ask the focused document to undo its last typing edit?".into(),
            Self::Save => "Save the focused document at its current location?".into(),
            Self::Tab(title,None) => format!("Switch to the existing tab “{title}”?"),
            Self::Tab(title,Some(n)) => format!("Switch to “{title}” if this window has exactly {n} tabs?"),
            Self::Address(nav,AddressPhase::Stage) =>
                format!("Enter {} in the blank {} tab’s address bar without opening it yet?",nav.url,nav.browser),
            Self::Address(nav,AddressPhase::Load) =>
                format!("Open {} in that same {} tab?",nav.url,nav.browser),
            Self::OpenLink(title,None) => format!("Open “{title}” in a new tab and switch to it?"),
            Self::OpenLink(title,Some(WebSource::Results)) =>
                format!("Open “{title}” from the results in a new tab and switch to it?"),
            Self::Item(action,name,source) => {
                let verb = match action {
                    ItemAction::Select => format!("Select “{name}”"),
                    ItemAction::OpenFolder => format!("Open the folder “{name}”"),
                    ItemAction::CreateFolder => format!("Create a new empty folder “{name}”"),
                };
                match source {
                    Some(ItemSource::Folder(parent)) => format!("{verb} if the current folder is named “{parent}”?"),
                    Some(ItemSource::SimilarFiles) => format!("{verb} if a similar filename is also visible?"),
                    None if *action == ItemAction::Select => format!("{verb} in the current folder?"),
                    None => format!("{verb} in Finder?"),
                }
            }
            Self::OpenDocument { name, application } =>
                format!("Open the local file “{name}” in “{application}”?"),
        }
    }
}

fn ordinal(s: &str) -> Option<u32> {
    let words = ["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"];
    if let Some(i) = words.iter().position(|&w| w == s) {
        return Some(i as u32 + 1);
    }
    let head = s.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let n = head.parse::<u32>().ok().filter(|n| (1..=100).contains(n))?;
    let suffix = match (n % 100, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    (format!("{n}{suffix}") == s).then_some(n)
}

/// Opening a named link with an explicit disposition is one operation.
/// Losing the link by opening a blank tab first cannot satisfy it. A bare
/// request for an empty tab retains its normal path.
fn link_disposition(words: &[&str]) -> Result<bool, ()> {
    // Detect the requested disposition independently of whether the
    // entire instruction is admissible. A compound or qualified form
    // cannot fall through to a planner-generated blank-tab shortcut.
    let has = |word: &str| words.iter().any(|part|
        part.split(|c: char| !c.is_alphanumeric()).any(|token| token == word));
    if !has("open") || !has("new") || !has("tab") { return Ok(false); }
    let words = words.strip_prefix(&["please"]).unwrap_or(words);
    let rest = words.strip_prefix(&["open"]).ok_or(())?;
    if matches!(rest, ["a","new","tab"] | ["new","tab"]) { return Ok(false); }
    let rest = rest.strip_prefix(&["the","link"]).or_else(||rest.strip_prefix(&["link"])).unwrap_or(rest);
    let tail = rest.strip_prefix(&["v1","in","a","new"]).ok_or(())?;
    match tail {
        ["active" | "foreground","tab"] => Ok(true),
        ["tab","and","switch","to","it"] => Ok(true),
        _ => Err(()),
    }
}

/// No inference about content, app, focus or ranges here. A compound,
/// conditional or malformed document request never falls back to free planning.
pub(super) fn parse(goal: &Goal) -> Result<Option<Operation<'_>>, ()> {
    if let Some(edit) = &goal.guarded {
        if goal.field.is_some() || goal.then.is_some() || !goal.handles.is_empty() { return Err(()); }
        return Ok(Some(Operation::Guarded(edit)));
    }
    let lower = goal.text.trim().to_ascii_lowercase();
    if ItemSource::requested(&goal.text) {
        let (source, action) = ItemSource::split(goal).ok_or(())?;
        let action = action.strip_suffix('.').unwrap_or(action).to_ascii_lowercase();
        let words = action.split_whitespace().collect::<Vec<_>>();
        return item::parse(goal, &words, Some(source))?.map(Some).ok_or(());
    }
    if let Some(nav) = navigation::blank_destination(&lower) {
        if goal.field.is_some() || goal.then.is_some() || !goal.handles.is_empty()
            || !WebSource::requested(&goal.text) { return Err(()); }
        return Ok(Some(Operation::Address(nav,AddressPhase::Load)));
    }
    let (count, action) = Count::split(lower.strip_suffix('.').unwrap_or(&lower))?;
    let words: Vec<_> = action.split_whitespace().collect();
    if count.is_some() && (goal.field.is_some() || goal.then.is_some()) { return Err(()); }
    // Only a named link operation consumes the prefix here. No other
    // path receives an action stripped of its page requirement.
    let qualified = WebSource::split(action);
    let link = match qualified {
        Some((_,body)) => {
            let inner = body.split_whitespace().collect::<Vec<_>>();
            if link_disposition(&inner)? { true } else { link_disposition(&words)? }
        }
        None => link_disposition(&words)?,
    };
    if count.is_none() && !link {
        if let Some(item) = item::parse(goal,&words,None)? { return Ok(Some(item)); }
    }
    if goal.field.is_some() || goal.then.is_some() { return if link { Err(()) } else { Ok(None) }; }
    let literal = |key: &str| -> Result<&str, ()> {
        goal.handles.get(key).map(String::as_str).filter(|s| {
            !s.trim().is_empty() && s.encode_utf16().count() <= 100
                && !s.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '“' | '”' | '"'))
        }).ok_or(())
    };
    if link {
        if count.is_some() { return Err(()); }
        let title = literal("v1")?;
        if title != title.trim() || goal.handles.len() != 1 || title.contains('…') || title.ends_with("...") {
            return Err(());
        }
        return Ok(Some(Operation::OpenLink(title,qualified.map(|(source,_)| source))));
    }
    let op = match words.as_slice() {
        ["add" | "append" | "insert","v1","at","the","end","of",target] |
        ["append","v1","to",target] => {
            // Keep the spelling of a filename. Never interpret a path or
            // turn a missing destination into a request to type at focus.
            let quoted = *target == "v2";
            let name = if quoted {
                literal("v2")?
            } else {
                let original = goal.text.trim();
                let leaf = original.strip_suffix('.').unwrap_or(original)
                    .split_whitespace().last().ok_or(())?;
                if !leaf.contains('.') { return Err(()); }
                leaf
            };
            if goal.handles.len() != if quoted { 2 } else { 1 }
                || name.encode_utf16().count() > 100 || name.trim() != name
                || name.starts_with('.') || name.ends_with('.') || name.contains("..")
                || !name.chars().any(char::is_alphanumeric)
                || !name.chars().all(|c| c.is_alphanumeric() || " ._-()".contains(c)) {
                return Err(());
            }
            Operation::Append { name, text: literal("v1")?, windows:None }
        }
        ["append", ..] if words.contains(&"to") => return Err(()),
        ["add" | "append" | "insert", ..] if words.contains(&"end") => return Err(()),
        ["switch" | "go", "to", "the", "tab", "titled" | "named", "v1"]
            if goal.handles.len() == 1 => Operation::Tab(literal("v1")?,None),
        ["switch" | "go", "to", "the", "tab", "titled" | "named", ..] => return Err(()),
        ["undo" | "save", ..] if goal.handles.is_empty() => match DocumentMenu::exact(&words).ok_or(())? {
            DocumentMenu::Undo => Operation::Undo,
            DocumentMenu::Save => Operation::Save,
        },
        ["undo" | "save", ..] => return Err(()),
        ["add" | "append" | "insert", "v1", "on", "a", "new", "line"] |
        ["add" | "append" | "insert", "v1", "on", "a", "new", "line", "below"]
            if goal.handles.len() == 1 => Operation::NewLine(literal("v1")?),
        ["replace", "v1", "with", "v2"] if goal.handles.len() == 2 => {
            let (from, to) = (literal("v1")?, literal("v2")?);
            if from == to { return Err(()); }
            Operation::Replace(from, to)
        }
        ["find", "v1", "and", "select", "its" | "the", n, "occurrence"] |
        ["select", "the", n, "occurrence", "of", "v1"] if goal.handles.len() == 1 => {
            Operation::Select(literal("v1")?, ordinal(n).ok_or(())?)
        }
        ["replace", "v1", ..] => return Err(()),
        ["find" | "select", ..] if words.contains(&"occurrence") || words.contains(&"occurrences") => return Err(()),
        ["add" | "append" | "insert", ..] if words.windows(2).any(|w| w == ["new","line"]) => return Err(()),
        _ if count.is_some() => return Err(()),
        _ => return Ok(None),
    };
    let op = match (count,op) {
        (None,op) => op,
        (Some(Count::Windows(n)), Operation::Append {name,text,..}) =>
            Operation::Append {name,text,windows:Some(n)},
        (Some(Count::Tabs(n)), Operation::Tab(title,_)) => Operation::Tab(title,Some(n)),
        _ => return Err(()),
    };
    Ok(Some(op))
}

/// Created only by two matching read-only views. These fields never come
/// from the model, a previous session or another planning generation.
pub(super) struct Ready {
    view: u64,
    operation: Value,
    pub(super) kind: &'static str,
}

impl Ready {
    pub(super) fn proposal(&self, view: u64) -> Option<Value> {
        (self.view == view).then(|| json!({"verb":self.kind,"view":view,"operation":self.operation}))
    }
}

fn reference<'a>(value: &'a Value, view: u64, kind: &str, locating: bool,
    op: &Operation<'_>) -> Option<(&'a str,bool)> {
    let count = op.count();
    let source = op.source();
    let phase = op.phase();
    if value.as_object()?.len() != 3 + usize::from(locating) + usize::from(count.is_some())
        + usize::from(source.is_some()) + usize::from(phase.is_some())
        || source.is_some_and(|s| value["confirmed_source"].as_str() != Some(s))
        || phase.is_some_and(|p| value["confirmed_phase"].as_str() != Some(p.name()))
        || value["view"].as_u64()? != view || value["native_kind"] != kind
        || count.is_some_and(|n| value["confirmed_count"].as_u64() != Some(n.into())) {
        return None;
    }
    let focused = locating && value["focused"].as_bool()?;
    Some((value["native_ref"].as_str().filter(|s| is_element_ref(s))?,focused))
}

/// The move and the later press have different proofs, fences, action
/// IDs and effect charges. The move can only produce a fresh draft.
pub(super) async fn expose(run: &Run, gen: u64, rev: u64, level: Level,
    frame: (u64,u64), original: &super::Observation, draft: &super::native_action::Draft)
    -> Option<(super::Observation,super::native_action::Draft,(u64,u64))> {
    use super::native_action::{Draft, Kind};
    let fail = |code, message| {
        run.end(gen,"steer",code,message);
        None
    };
    let caps = (run.deps.caps)();
    if !caps.decide || !caps.supervised || level != Level::Supervised || draft.kind != Kind::Reveal {
        return fail("needs_supervised","Revealing the playback controls needs supervised mode");
    }
    let next = || {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen || core.intent_revision != rev { return None; }
        let view = core.next_view;
        core.next_view = view.checked_add(1)?;
        Some(view)
    };
    let view = next()?;
    let slot = run.rpc.act_slot().await;
    let (baseline,request) = {
        let core = run.core.lock().unwrap();
        if core.planning_generation != gen || core.intent_revision != rev { return None; }
        run.rpc.refresh_start(slot,frame.0,view,gen,"resume",original.view,None)
    };
    let reply = match request {
        Ok(rx) => super::DriverRpc::wait(rx).await,
        Err(_) => Err(super::RpcError::Closed),
    };
    run.alive(gen)?;
    let current = run.rpc.frame();
    let matched = draft.validate_refresh(frame.0,baseline,current,reply,view,original).is_ok();
    run.deps.activity.log("native_refresh",json!({"view":view,"matched":matched,"repainted":frame.1!=current.1}));
    if !matched { return fail("player_changed","The playback controls changed before I could reveal them"); }
    let automatic = run.automatic_budget();
    if !run.core.lock().unwrap().room_for_effects(automatic,2) {
        return fail("budget_limit","I need room for both the pointer move and the press");
    }
    let bound = Ready { view, operation:json!({"ref":draft.field}), kind:"reveal" };
    let receipt = confirm_and_act(run,gen,view,Dispatch::Direct(&bound),"Revealing playback controls",
        "Move the pointer onto Play to check the paused position?",None,None,false,current,None).await?;
    let confirmed = receipt.status == ReceiptStatus::Verified && receipt.effects == 1 && receipt.detail == "changed";
    {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen || core.intent_revision != rev { return None; }
        core.settle_sent(false,confirmed,receipt.effects == 1 ||
            matches!(receipt.status,ReceiptStatus::Verified|ReceiptStatus::Uncertain));
    }
    if !confirmed {
        return fail("player_unverified","I couldn't verify the paused position, so I stopped before pressing Play");
    }

    let fresh = next()?;
    let baseline = run.rpc.frame();
    if baseline.0 != frame.0 { return fail("player_changed","The window changed, so I stopped"); }
    let raw = run.rpc.observe_for_action(fresh,false,gen,Some(Kind::ResumeRevealed.name()),false,None).await;
    run.alive(gen)?;
    let projected = raw.ok().and_then(|v| Draft::read(v,fresh,Some(Kind::ResumeRevealed)));
    run.deps.activity.log("observe",json!({"view":fresh,"parsed":projected.is_some()}));
    if let Some((now,Some(verified))) = projected {
        if run.rpc.frame().0 == baseline.0 && draft.same_control(original,&verified,&now) {
            return Some((now,verified,baseline));
        }
    }
    fail("player_changed","The playback controls changed, so I stopped before pressing Play")
}

pub(super) async fn execute(run: &Run, gen: u64, rev: u64, level: Level, op: Operation<'_>) -> Option<()> {
    if let Operation::Address(nav,AddressPhase::Load) = &op {
        let stream = run.rpc.frame().0;
        perform(run,gen,rev,level,Operation::Address(nav.clone(),AddressPhase::Stage)).await?;
        run.alive(gen)?;
        if run.rpc.frame().0 != stream {
            return run.end(gen,"warn","address_unverified","The window changed. I left the address unsubmitted");
        }
    }
    if let Operation::Append { name, windows, .. } = &op {
        // Only a verified handoff or an exact already-focused destination
        // may proceed. The append always starts a new observation pair.
        perform(run,gen,rev,level,Operation::Focus(name,*windows)).await?;
    }
    perform(run,gen,rev,level,op).await
}

async fn perform(run: &Run, gen: u64, rev: u64, level: Level, op: Operation<'_>) -> Option<()> {
    let caps = (run.deps.caps)();
    if !caps.decide || !caps.supervised || level != Level::Supervised {
        return run.end(gen,"warn","needs_supervised","This action needs supervised mode");
    }
    let opening = matches!(op, Operation::OpenLink(..));
    let phase = op.phase();
    let tab = opening || phase.is_some() || matches!(op, Operation::Tab(..));
    if let Operation::Address(nav,_) = &op {
        let bundle = run.core.lock().unwrap().target_bundle.clone();
        if !bundle.as_deref().zip(navigation::bundle_id(nav.browser)).is_some_and(|(a,b)| a.eq_ignore_ascii_case(b)) {
            return run.end(gen,"steer","address_unavailable","I need the requested browser in front with its blank tab selected");
        }
    }
    let item = matches!(op, Operation::Item(..) | Operation::OpenDocument { .. });
    let kind = if item { "item" } else if tab { "tab" } else { "document" };
    if item && run.core.lock().unwrap().target_bundle.as_deref() != Some("com.apple.finder") {
        return run.end(gen,"steer","item_unavailable","I need a local file list in front");
    }
    if tab && !run.core.lock().unwrap().target_bundle.as_deref().is_some_and(super::super::navigation::browser_bundle) {
        return run.end(gen,"steer","tab_unavailable","I need a browser in front to switch tabs");
    }
    let next = || {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen || core.intent_revision != rev { return None; }
        let view = core.next_view;
        core.next_view = view.checked_add(1)?;
        Some(view)
    };
    let operation = op.wire();
    let menu = matches!(op, Operation::Undo | Operation::Save);
    let locating = matches!(op, Operation::Focus(..));
    let initial = next()?;
    let frame = run.rpc.frame();
    let draft = run.rpc.observe_direct(initial,gen,kind,&operation,None).await.ok();
    run.alive(gen)?;
    let field = draft.as_ref().and_then(|v| reference(v,initial,kind,locating,&op));
    run.deps.activity.log("observe",json!({"view":initial,"parsed":field.is_some()}));
    if field.is_some_and(|(_,focused)| focused) { return Some(()); }
    if field.is_none() {
        if matches!(op, Operation::Item(ItemAction::CreateFolder,_,_)) {
            return run.end(gen,"steer","item_unavailable","I need the named private local folder in front and a new, unused folder name");
        }
        if item {
            return run.end(gen,"steer","item_unavailable","I couldn't confirm one visible local item with that exact name");
        }
        if locating {
            return run.end(gen,"steer","document_unavailable","I couldn't identify one open document with that exact name");
        }
        if phase.is_some() {
            return run.end(gen,"steer","address_unavailable","I couldn't confirm the same blank tab and address bar");
        }
        if opening {
            return run.end(gen,"steer","tab_unavailable","I couldn't confirm one visible link and its new-tab action");
        }
        if tab {
            return run.end(gen,"steer","tab_unavailable","I couldn't confirm one other tab with that exact title");
        }
        if menu {
            return run.end(gen,"steer","document_unavailable","I couldn't confirm that command in a focused local document");
        }
        if matches!(op,Operation::Guarded(GuardedEdit::InsertAfter { .. })) {
            return run.end(gen,"steer","cursor_unavailable","I couldn't verify that exact text and cursor in the focused editor");
        }
        if matches!(op,Operation::Guarded(GuardedEdit::ReplaceLine { .. })) {
            return run.end(gen,"steer","document_unavailable","I need those words once in the document in front, and no other open one with that name. Nothing was changed");
        }
        return run.end(gen,"steer","document_unavailable","I couldn't identify the requested range in a focused local document");
    }
    let view = next()?;
    let fresh = run.rpc.observe_direct(view,gen,kind,&operation,Some(initial)).await.ok();
    run.alive(gen)?;
    let current = run.rpc.frame();
    let matched = frame.0 == current.0 && fresh.as_ref().and_then(|v| reference(v,view,kind,locating,&op)) == field;
    run.deps.activity.log("native_refresh",json!({"view":view,"matched":matched,"repainted":frame.1!=current.1}));
    if !matched {
        if item { return run.end(gen,"steer","item_changed","The file list changed, so I stopped"); }
        if tab { return run.end(gen,"steer","tab_changed","The browser changed, so I stopped"); }
        return run.end(gen,"steer","document_changed","The document or selection changed, so I stopped");
    }
    let automatic = run.automatic_budget();
    if !run.core.lock().unwrap().room_for_effects(automatic, if locating || phase == Some(AddressPhase::Stage) { 2 } else { 1 }) {
        return run.end(gen,"warn","budget_limit","That's my limit for this session");
    }
    let bound = Ready { view, operation, kind };
    let selecting = matches!(op,Operation::Select(..));
    let doing = match op {
        Operation::Focus(..) => "Bringing the document forward",
        Operation::Select(..) => "Selecting text",
        Operation::Append { .. } => "Appending text",
        Operation::Guarded(GuardedEdit::InsertAfter { .. }) => "Inserting at the cursor",
        Operation::Undo => "Requesting Undo",
        Operation::Save => "Requesting Save",
        Operation::Tab(..) => "Switching tabs",
        Operation::Address(_,AddressPhase::Stage) => "Entering the address",
        Operation::Address(_,AddressPhase::Load) => "Opening the address in the same tab",
        Operation::OpenLink(..) => "Opening the link in a new tab",
        Operation::Item(ItemAction::Select,_,_) => "Selecting the item",
        Operation::Item(ItemAction::OpenFolder,_,_) => "Opening the folder",
        Operation::Item(ItemAction::CreateFolder,_,_) => "Creating the folder",
        Operation::OpenDocument { .. } => "Opening the document in the requested app",
        _ => "Editing the document",
    };
    let receipt = confirm_and_act(run,gen,view,Dispatch::Direct(&bound),doing,&op.question(),None,None,false,current,None).await?;
    // A menu dispatch cannot prove the prior undo buffer or the bytes on disk.
    let evidence = phase.map(AddressPhase::evidence).unwrap_or("changed");
    let confirmed = !menu && receipt.status == ReceiptStatus::Verified && receipt.effects == 1 && receipt.detail == evidence;
    {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen { return None; }
        core.settle_sent(false,confirmed,receipt.effects == 1 ||
            matches!(receipt.status,ReceiptStatus::Verified|ReceiptStatus::Uncertain));
    }
    if let Some(phase) = phase {
        return match (phase,confirmed) {
            (AddressPhase::Stage,true) => Some(()),
            (AddressPhase::Stage,false) => run.end(gen,"warn","address_unverified",
                "I couldn't verify the address bar. The address may still be there"),
            (AddressPhase::Load,true) => run.end(gen,"status","address_loaded","Opened the requested site in the same tab"),
            (AddressPhase::Load,false) => run.end(gen,"warn","address_unverified",
                "I couldn't verify that the requested site loaded in this tab"),
        };
    }
    if locating {
        return if confirmed {
            Some(())
        } else {
            run.end(gen,"warn","document_unverified","I couldn't verify the window switch, so I stopped before editing")
        };
    }
    if item {
        return if confirmed {
            let result = match op {
                Operation::Item(ItemAction::Select,_,_) => "Selected the requested item",
                Operation::Item(ItemAction::OpenFolder,_,_) => "Opened the requested folder",
                Operation::Item(ItemAction::CreateFolder,_,_) => "Created the requested folder",
                Operation::OpenDocument { .. } => "Opened the requested document in the named app",
                _ => unreachable!(),
            };
            run.end(gen,"status","item_verified",result)
        } else {
            run.end(gen,"warn","item_unverified","I couldn't verify the result in this folder, so I stopped")
        };
    }
    if opening {
        return if confirmed {
            run.end(gen,"status","tab_verified","Opened the link in a new tab and switched to it")
        } else {
            run.end(gen,"warn","tab_unverified","I couldn't verify the link in a new active tab, so I stopped")
        };
    }
    if tab {
        return if confirmed {
            run.end(gen,"status","tab_verified","Switched to the requested tab")
        } else {
            run.end(gen,"warn","tab_unverified","I couldn't verify the tab switch, so I stopped")
        };
    }
    if confirmed {
        let done = if selecting { "Selected the requested occurrence" }
            else if matches!(op,Operation::Guarded(GuardedEdit::InsertAfter { .. })) { "Inserted text without submitting" }
            else { "Updated the document" };
        return run.end(gen,"status","document_verified",done);
    }
    if menu && receipt.status == ReceiptStatus::NotChecked && receipt.effects == 1 && receipt.detail == "not_checked" {
        let message = match op {
            Operation::Undo => "I requested Undo once. I couldn't verify which edit the app reversed.",
            _ => "I requested Save once. I couldn't verify the file on disk.",
        };
        return run.end(gen,"warn","document_unverified",message);
    }
    run.end(gen,"warn","document_unverified","I couldn't verify the document, so I stopped")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the card asks is what the helper then does: it finds the document and the words, not a whole matching line.
    #[test]
    fn a_document_edit_is_asked_about_as_it_will_be_done() {
        for (text, asked) in [
            ("In the schedule, replace “Monday” with “Friday”.",
                "Replace “Monday” with “Friday” in the open document whose name or first line is “schedule”?"),
            ("In the document headed “Plan”, replace “Monday” with “Friday”.",
                "Replace “Monday” with “Friday” in the open document whose first line is “plan”?"),
            ("With “Notes” on the first line, add “Next” on a new line below.",
                "Add “Next” on a new line at the end, if “Notes” is all this document says?"),
            ("Replace the selected sentence with “We are ready.”", "Replace the selected sentence with “We are ready.”?"),
            ("With a word selected, replace the selection with “tea”.", "Replace the selected word with “tea”?"),
        ] {
            let goal = Goal::parse(text).unwrap();
            assert_eq!(parse(&goal).ok().flatten().map(|o| o.question()).as_deref(), Some(asked), "{text}");
        }
        for text in ["Replace the selected sentence with “a” and “b”.", "Replace the selected paragraph with “a”.",
                     "Replace the selected sentence with “a” then send it.", "Replace the selected sentence with “”."] {
            assert!(Goal::parse(text).is_none_or(|g| !matches!(parse(&g), Ok(Some(Operation::Guarded(_))))), "{text}");
        }
    }

    #[test]
    fn only_one_named_link_and_explicit_active_destination() {
        for text in ["Open “Route 5” in a new tab and switch to it.",
                     "Please open “Route 5” in a new active tab.",
                     "Open the link \"Route 5\" in a new active tab",
                     "Open link “Route 5” in a new foreground tab"] {
            let goal = Goal::parse(text).unwrap();
            assert!(matches!(parse(&goal),Ok(Some(Operation::OpenLink("Route 5",None)))),"{text}");
        }
        for text in ["Open a new tab","Open new tab","Open “Route 5”"] {
            assert!(matches!(parse(&Goal::parse(text).unwrap()),Ok(None)),"{text}");
        }
        for text in ["Open “left” and “right” in a new active tab","Open that in a new active tab",
                     "Can you open “left” in a new active tab and then delete it",
                     "First open “left” in a new active tab", "Could you please open “left” in a new tab",
                     "Open “left” in a new-tab and switch to it", "Open “left” in a new—active—tab",
                     "Open “left” in a new tab and close it", "Open “left” in a new tab and switch to it if available",
                     "Open “left” in a new background tab", "Open “…” in a new active tab",
                     "Open v1 in a new tab and switch to it", "Open “  left” in a new active tab"] {
            assert!(Goal::parse(text).is_none_or(|g|parse(&g).is_err()),"{text}");
        }
    }

    #[test]
    fn inventory_count_binds_only_to_the_complete_named_operation() {
        for (text,op) in [
            ("With 2 windows, append “x” to “Board Notes.md”.",json!({"kind":"append","name":"Board Notes.md","text":"x","window_count":2})),
            ("With four tabs open, go to the tab named “City”.",json!({"title":"City","tab_count":4})),
            ("With 64 tabs, switch to the tab titled “Three windows”.",json!({"title":"Three windows","tab_count":64})),
            ("Append “With three tabs, go back” to Journal.txt.",json!({"kind":"append","name":"Journal.txt","text":"With three tabs, go back"})),
            ("Go to the tab named “Two windows”.",json!({"title":"Two windows"})),
        ] {
            let g = Goal::parse(text).unwrap();
            assert_eq!(parse(&g).unwrap().unwrap().wire(),op,"{text}");
        }
        for text in [
            "With two windows, switch to the tab titled “News”.",
            "With 2 tabs, append “blue” to “Color.txt”.",
            "With 02 tabs, switch to the tab titled “A”.",
            "With three or more tabs, switch to the tab titled “A”.",
            "With 65 tabs, switch to the tab titled “A”.",
            "With 13 windows, append “x” to File.txt.",
            "With 1.5 windows, append “x” to File.txt.",
            "With 2 windows, if ready, append “x” to File.txt.",
            "With two windows open, append “x” to File.txt, then go back.",
            "With 2 tabs, switch to the tab titled “A” if possible.",
            "Switch to the tab titled “A” if three tabs are open.",
            "With two tabs open: switch to the tab titled “A”.",
            "With two windows open — append “x” to File.txt.",
            "With 2 windows and 3 tabs, switch to the tab titled “A”.",
            "With 3 tabs, click “A”.",
            "With 2 windows, save this document.",
        ] {
            assert!(Goal::parse(text).is_none_or(|g|parse(&g).is_err()),"{text}");
        }
    }

    #[test]
    fn parse_only_complete_single_operations() {
        for text in ["Append “three” on a new line", "Select the 21st occurrence of “two”",
                     "Find “one” and select its third occurrence.", "Replace “x” with “v1”."] {
            assert!(matches!(Goal::parse(text).map(|g| parse(&g).is_ok_and(|o|o.is_some())),Some(true)),"{text}");
        }
        for text in ["Add “one” on a new line and send", "Find “one” and select its 11st occurrence",
                     "Replace “abc” with “abc”", "Replace “x” with “z” if it is selected",
                     "Replace “x” with “y” and press Enter", "Select the 0th occurrence of “x”",
                     "Replace “one” with “two\nthree”", "Replace v1 with v2"] {
            assert!(Goal::parse(text).is_none_or(|g|parse(&g).is_err()),"{text}");
        }
        for other in ["Replace the mail field with “Hi”","Type “Hello”","Find “a word”",
                      "Replace the selection with “yes”", "Press Return"] {
            assert!(parse(&Goal::parse(other).unwrap()).unwrap().is_none(),"{other}");
        }
    }

    #[test]
    fn named_append_is_literal_and_never_implicit_typing() {
        for (request, name, suffix) in [
            ("Add “✅” at the end of Log.txt.", "Log.txt", "✅"),
            ("Append “ end” to “Field Notes.md”.", "Field Notes.md", " end"),
            ("Insert “Ö” at the end of “Édition 9.txt”", "Édition 9.txt", "Ö"),
        ] {
            let goal = Goal::parse(request).unwrap();
            let Ok(Some(operation)) = parse(&goal) else { panic!("missing named operation") };
            assert_eq!(operation.wire(),json!({"kind":"append","name":name,"text":suffix}));
        }
        for request in [
            "Add “X” at the end of A.txt and save.", "Add “X” at the end of A.txt, then send",
            "Append “X” to ../File.txt", "Append “X” to “dir/leaf.txt”",
            "Append “X” to “.hidden”", "Append “X” to file:///Folder/Leaf.txt",
            "Append “X” to “File.txt ”", "Append “X” to “File\u{202e}txt”",
            "Append “X” to “A.txt” or “B.txt”", "Append “X” to the newest file",
            "Add “X” at the end of file", "Add X at the end of A.txt",
            "Insert “X” at the end of ", "Add “X” at the end of A.txt..",
        ] {
            assert!(Goal::parse(request).is_none_or(|g|parse(&g).is_err()),"{request}");
        }
    }

    #[test]
    fn menu_commands_only_accept_one_unqualified_action() {
        for text in ["Undo the last edit.", "Undo", "Save this document.", "Save the file"] {
            let goal = Goal::parse(text).unwrap();
            assert!(matches!(parse(&goal),Ok(Some(Operation::Undo | Operation::Save))),"{text}");
        }
        for text in ["Undo twice", "Undo the last edit and save", "Undo in the other window",
                     "Save this document as “new”", "Save all", "Save the file if ready", "Save as “other”"] {
            assert!(Goal::parse(text).is_none_or(|g|parse(&g).is_err()),"{text}");
        }
    }
}
