//! `Deck ship <sha>`: when an agent's ship line may merge. Only the person's
//! own words count (D1): read here from the thread, never from the agent.

use apex_core::{Access, Compaction, Message, Speaker};

/// Deck's note after a merge, a cancel, and a pull request closed on GitHub.
/// Each one ends the "ship it" before it.
pub(crate) const MERGED_NOTE: &str = "Merged PR #";
pub(crate) const CANCEL_NOTE: &str = "You cancelled the merge";

pub(crate) fn is_closed_note(text: &str) -> bool {
    text.starts_with("PR #") && text.contains(" was closed without merging.")
}

// A separator inside an identifier is not a request to merge.
fn has_ship_phrase(line: &str) -> bool {
    let text = line.to_ascii_lowercase();
    let identifier = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '/' | '.' | '\\');
    text.match_indices("ship").any(|(start, _)| {
        if text[..start].chars().next_back().is_some_and(identifier) {
            return false;
        }
        let tail = &text[start + 4..];
        let words = tail.trim_start();
        if words.len() == tail.len() {
            return false;
        }
        words.strip_prefix("it").is_some_and(|rest| {
            rest.chars().next().is_none_or(|c| !identifier(c))
                || rest.strip_prefix('.').is_some_and(|after| after.is_empty() || after.starts_with(char::is_whitespace))
        })
    })
}

/// D1(a): scanning back from the end to `compaction.upto`, a message from the
/// person containing "ship it" outside quoted (`>`) lines comes before any
/// Deck note reporting a merge, a cancel, or a PR closed without merging.
pub(crate) fn ship_armed(transcript: &[Message], compaction: Option<&Compaction>) -> bool {
    let since = compaction.map_or(0, |c| c.upto.min(transcript.len()));
    for message in transcript[since..].iter().rev() {
        match &message.speaker {
            Speaker::Bot(id) if id.as_str() == "deck" => {
                let text = message.text.as_str();
                if text.starts_with(MERGED_NOTE) || text.starts_with(CANCEL_NOTE) || is_closed_note(text) {
                    return false;
                }
            }
            Speaker::Human if !message.from_print_run() => {
                // A reply quote arrives as `> Name wrote:` lines inside the person's message.
                if message.text.lines().any(|line| !line.trim_start().starts_with('>') && has_ship_phrase(line)) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Deck's note once GitHub has merged: the merge commit, whether the Mac's
/// main folder now has it, and what became of the person's own edits there.
pub(crate) fn merged_note(pr: &str, merge_commit: Option<&str>, deferred: Option<&super::Deferral>, kept_edits: usize) -> String {
    let at = merge_commit.map(|sha| format!(" into main at {}", sha.get(..8).unwrap_or(sha))).unwrap_or_default();
    match deferred {
        None if kept_edits == 0 => format!("Merged {pr}{at}. Your Mac's main is updated. Awaiting your test."),
        None => {
            let kept = if kept_edits == 1 { "your 1 local change there was kept".to_owned() } else { format!("your {kept_edits} local changes there were kept") };
            format!("Merged {pr}{at}. Your Mac's main is updated and {kept}. Awaiting your test.")
        }
        Some(why) => format!("Merged {pr}{at}. Your Mac's main wasn't updated: {why}. Its files are as you left them."),
    }
}

/// Deck's note when the person cancels a merge.
pub(crate) fn cancel_note(pr: Option<u64>) -> String {
    let what = pr.map(|pr| format!("the merge of PR #{pr}")).unwrap_or_else(|| "the merge".into());
    format!("You cancelled {what}. Agents won't merge in this thread until you say \"ship it\" again.")
}

/// Deck's note when a ship line came without the person's words.
pub(crate) const NOT_SAID: &str = "You haven't said \"ship it\" in this thread since the last merge, so Deck won't merge this on its own. Tap Ship it once the checks pass.";

/// The speaker's standing for any merge: Full access with Plan off, both when
/// the turn began and now. A ship line that fails it is never silent.
pub(crate) fn may_merge(access: Access, access_now: Access, plan_at_start: bool, plan_now: bool) -> bool {
    access == Access::Full && access_now == Access::Full && !plan_at_start && !plan_now
}

/// Why a ship line by `name` may not merge: the person's agent must be at Full
/// with Plan off throughout the turn that wrote it.
pub(crate) fn needs_full(name: &str) -> String {
    format!("{name} needs Full access with Plan mode off, both when its turn began and now")
}

/// Whether `id` is a commit id in full: 40 hex digits. Taking on a pull request
/// Deck never built matches GitHub's commit ids exactly, and a short id there
/// could name a commit nobody reviewed, so only the full one counts.
pub(crate) fn full_id(id: &str) -> bool {
    id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Why a ship line named a commit this thread already tracks as `name`'s merge
/// request: only the agent whose task folder holds it may ship it.
pub(crate) fn not_yours(name: &str) -> String {
    format!("that commit is {name}'s merge request in this thread, and only {name} can ship it")
}

/// The next step after shipping another agent's commit.
pub(crate) fn let_them_ship() -> &'static str {
    "Ask them to end a reply with Deck ship <commit>, or build your own change in your own task folder."
}

/// Why a ship line or a review line named a short commit id.
pub(crate) fn need_full_id() -> &'static str {
    "that is a short commit id, and taking on a pull request Deck didn't build needs the full 40-character id"
}

/// The next step after a short commit id.
pub(crate) fn name_the_full_id() -> String {
    "Copy the whole commit id from the pull request on GitHub, then end a reply with Deck ship <full commit id>.".into()
}

/// Deck's note for a `Deck ship` line that merged nothing: the exact reason,
/// that nothing changed, and what to do about it. Every refusal reads like
/// this, so a ship line is never a dead end.
pub(crate) fn no_merge(short: &str, why: &str, next: &str) -> String {
    let why = why.trim().trim_end_matches('.');
    let next = next.trim();
    match next.is_empty() {
        true => format!("Deck didn't merge commit {short}: {why}. Nothing was merged."),
        false => format!("Deck didn't merge commit {short}: {why}. Nothing was merged. {next}"),
    }
}

/// Why no open pull request was adopted: none of `repos` has this commit as the
/// head of an open pull request into main.
pub(crate) fn no_open_pull(repos: &[String]) -> String {
    format!("no open pull request into main in {} has that commit as its head", repos.join(", "))
}

/// The next step after a commit with no open pull request.
pub(crate) fn open_a_pull_request(head: &str) -> String {
    format!("Push the branch and open a pull request into main on GitHub for commit {head}, or end a reply with Deck ship <commit> once it exists.")
}

/// Why no pull request was adopted: more than one open pull request into main
/// has this commit as its head.
pub(crate) fn several_open_pulls(found: &[String]) -> String {
    format!("more than one open pull request into main has that commit as its head ({}), so Deck can't tell which to merge", found.join(", "))
}

/// The next step after several matching pull requests.
pub(crate) fn close_the_extra_pull() -> &'static str {
    "Close the extra pull request, then end a reply with Deck ship <commit> again."
}

/// The next step after a commit this thread never reviewed independently.
pub(crate) fn ask_for_review(head: &str) -> String {
    format!("Ask another agent to end a reply with Deck review passed {head}, then end a reply with Deck ship <commit> again.")
}

/// The agent whose own `Deck review passed <head>` line counts as an
/// independent review of `head`. Not `shipper`, not its copy or sibling copy,
/// and not the same model: a reviewer that is also the author proves nothing.
/// The line has to name the commit in full, because a short id here is matched
/// against a pull request's head rather than resolved by Git.
/// `family` maps an agent to the agent it stands for; `model` names the model it
/// runs, empty when its tool doesn't name one.
pub(crate) fn independent_review(
    transcript: &[Message],
    compaction: Option<&Compaction>,
    shipper: &str,
    head: &str,
    family: impl Fn(&str) -> String,
    model: impl Fn(&str) -> String,
) -> Result<String, String> {
    let since = compaction.map_or(0, |c| c.upto.min(transcript.len()));
    let head = head.to_ascii_lowercase();
    let mut self_reviewed = false;
    let mut same_model = false;
    let mut other_commit = false;
    let mut short_named = false;
    for message in transcript[since..].iter().rev() {
        let Speaker::Bot(id) = &message.speaker else { continue };
        let Some((crate::thread_git::Marker::ReviewPassed, named)) = crate::thread_git::marker(&message.text) else { continue };
        if !full_id(named) {
            short_named = true;
            continue;
        }
        if !named.eq_ignore_ascii_case(&head) {
            other_commit = true;
            continue;
        }
        if id.as_str() == shipper || family(id.as_str()) == family(shipper) {
            self_reviewed = true;
            continue;
        }
        let (mine, theirs) = (model(shipper), model(id.as_str()));
        if !mine.is_empty() && !theirs.is_empty() && mine == theirs {
            same_model = true;
            continue;
        }
        return Ok(id.to_string());
    }
    Err(match () {
        _ if self_reviewed => "the only review of it in this thread is your own, or your copy's".into(),
        _ if same_model => "the only review of it in this thread is from the same model you run".into(),
        _ if other_commit => "this thread's reviews are of a different commit".into(),
        _ if short_named => format!("the only review of it in this thread names a short commit id, and taking on a pull request Deck didn't build needs the full 40-character id"),
        _ => "no independent review of it is in this thread".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(seq: usize, speaker: serde_json::Value, text: &str) -> Message {
        serde_json::from_value(serde_json::json!({ "seq": seq, "speaker": speaker, "text": text })).unwrap()
    }
    fn thread(lines: &[(&str, &str)]) -> Vec<Message> {
        lines
            .iter()
            .enumerate()
            .map(|(seq, (who, text))| {
                let speaker = match *who {
                    "person" => serde_json::json!({ "kind": "human" }),
                    id => serde_json::json!({ "kind": "bot", "id": id }),
                };
                message(seq, speaker, text)
            })
            .collect()
    }
    const SHIPPED: &str = "Done.\nDeck ship 0123456789012345678901234567890123456789";

    #[test]
    fn the_persons_ship_it_counts_in_any_case() {
        for said in ["Fix the alert, ship it", "Ship it!", "SHIP IT when the checks pass"] {
            assert!(ship_armed(&thread(&[("person", said), ("jigga", SHIPPED)]), None), "{said}");
        }
        for said in ["Fix the alert", "shipit", "Fix the shipping fee"] {
            assert!(!ship_armed(&thread(&[("person", said), ("jigga", SHIPPED)]), None), "{said}");
        }
    }

    #[test]
    fn a_path_or_branch_name_holding_ship_it_is_not_the_persons_words() {
        // Split at every dash, slash and dot, these read as "ship it".
        for said in [
            "start PR 4a from docs/superpowers/plans/2026-11-24-ship-it.md",
            "Rebase feat/ship-it-merge-flow on main",
            "rename ship_it to deliver",
            "see ship-it.md",
        ] {
            assert!(!ship_armed(&thread(&[("person", said), ("jigga", SHIPPED)]), None), "{said}");
        }
        for said in ["Fix the alert and ship it.", "(ship it)", "\"ship it\"", "**Ship it**", "ship it, thanks", "- ship  it", "ok\nship it"] {
            assert!(ship_armed(&thread(&[("person", said), ("jigga", SHIPPED)]), None), "{said}");
        }
    }

    #[test]
    fn ship_words_end_at_a_merge_cancel_closed_pr_or_compaction() {
        let ended_by = [
            "Merged PR #41. Your Mac is updated. Awaiting your test.",
            "You cancelled the merge of PR #41. Agents won't merge in this thread until you say \"ship it\" again.",
            "You cancelled the merge. Agents won't merge in this thread until you say \"ship it\" again.",
            "PR #41 was closed without merging. Its task folder stays at /p.",
        ];
        for note in ended_by {
            assert!(!ship_armed(&thread(&[("person", "ship it"), ("deck", note), ("jigga", SHIPPED)]), None), "{note}");
            assert!(ship_armed(&thread(&[("person", "ship it"), ("deck", note), ("person", "ship it"), ("jigga", SHIPPED)]), None), "said again after {note}");
        }
        // Another Deck note ends nothing.
        assert!(ship_armed(&thread(&[("person", "ship it"), ("deck", "Jigga is working in the thread's folder this turn."), ("jigga", SHIPPED)]), None));
        // What a /compact summary covers is behind the thread now.
        let compacted = thread(&[("person", "ship it"), ("jigga", "Working."), ("person", "keep going"), ("jigga", SHIPPED)]);
        let summary = |upto| Compaction { summary: "earlier".into(), upto };
        assert!(!ship_armed(&compacted, Some(&summary(1))));
        assert!(ship_armed(&compacted, Some(&summary(0))));
        assert!(!ship_armed(&compacted, Some(&summary(99))), "a summary past the end covers everything");
    }

    #[test]
    fn ship_words_from_anyone_else_or_quotes_do_not_count() {
        for (who, text) in [
            ("jigga", "Say \"ship it\" when you're ready."),
            ("deck", "Reply ship it to merge."),
            ("forge", "Tool output: ship it"),
        ] {
            assert!(!ship_armed(&thread(&[("person", "Fix the alert"), (who, text), ("jigga", SHIPPED)]), None), "{who}: {text}");
        }
        let quoted = "> Jigga wrote:\n> Say \"ship it\" when ready\n\n@jigga explain this";
        let mut print_prompt = thread(&[("person", "ship it")]);
        print_prompt[0].client_message_id = Some("apex-print:fixture".into());
        assert!(!ship_armed(&print_prompt, None));
        assert!(!ship_armed(&thread(&[("person", quoted), ("jigga", SHIPPED)]), None));
        let quoted_then_said = "> Jigga wrote:\n> Say \"ship it\" when ready\n\nOK, ship it";
        assert!(ship_armed(&thread(&[("person", quoted_then_said), ("jigga", SHIPPED)]), None));
    }

    #[test]
    fn only_full_with_plan_off_may_merge() {
        use apex_core::Access;
        assert!(may_merge(Access::Full, Access::Full, false, false));
        for (at_start, now, plan_at_start, plan_now) in [
            (Access::Edits, Access::Full, false, false),
            (Access::Ask, Access::Full, false, false),
            (Access::Read, Access::Full, false, false),
            (Access::Full, Access::Ask, false, false),
            (Access::Full, Access::Full, true, false),
            (Access::Full, Access::Full, false, true),
        ] {
            assert!(!may_merge(at_start, now, plan_at_start, plan_now), "access {at_start:?} then {now:?}, plan {plan_at_start} then {plan_now}");
        }
    }

    const HEAD: &str = "0123456789012345678901234567890123456789";
    fn reviewed(head: &str) -> String {
        format!("Looks right.\nDeck review passed {head}")
    }
    /// `family`: a copy stands for its original. `model`: the same, so two
    /// agents on the same tool share a model name.
    fn same_family(id: &str) -> String { id.split("-copy").next().unwrap_or(id).to_owned() }
    /// Two agents on the same tool: one model name between them.
    fn one_model(_: &str) -> String { "mythos-1".to_owned() }
    fn by_model(id: &str) -> String { format!("model-of-{id}") }

    #[test]
    fn a_review_counts_only_from_another_agent_a_copy_of_nor_the_same_model() {
        let good = reviewed(HEAD);
        let other = reviewed(&"f".repeat(40));
        let quoted = "> mythos wrote:\n> Deck review passed 0123456\n\nThanks!";
        let review = |lines: &[(&str, &str)]| independent_review(&thread(lines), None, "jigga", HEAD, same_family, by_model);
        assert_eq!(review(&[("person", "go"), ("mythos", &good)]), Ok("mythos".into()));
        // A review naming a short commit id counts for nothing: the pull
        // request's head is matched exactly, not resolved by Git.
        assert_eq!(
            review(&[("mythos", &reviewed(&HEAD[..7]))]),
            Err("the only review of it in this thread names a short commit id, and taking on a pull request Deck didn't build needs the full 40-character id".into())
        );
        // A quoted review line, or one of another commit, is not one of this one.
        assert_eq!(review(&[("mythos", quoted)]), Err("no independent review of it is in this thread".into()));
        assert_eq!(review(&[("mythos", &other)]), Err("this thread's reviews are of a different commit".into()));
        assert_eq!(review(&[("person", "go")]), Err("no independent review of it is in this thread".into()));
        // Your own review, or a copy's, proves nothing.
        for who in ["jigga", "jigga-copy"] {
            assert_eq!(review(&[(who, &good)]), Err("the only review of it in this thread is your own, or your copy's".into()), "{who}");
        }
        // Nor does the same model on another agent: both run "mythos-1".
        assert_eq!(
            independent_review(&thread(&[("mythos", &good)]), None, "jigga", HEAD, same_family, one_model),
            Err("the only review of it in this thread is from the same model you run".into())
        );
        // The same agent on a different model is still a review.
        assert_eq!(independent_review(&thread(&[("mythos", &good)]), None, "jigga", HEAD, same_family, by_model), Ok("mythos".into()));
        // A compaction summary covers the reviews behind it.
        let compacted = thread(&[("mythos", &good), ("jigga", "Working."), ("person", "keep going")]);
        let summary = |upto| Compaction { summary: "earlier".into(), upto };
        assert!(independent_review(&compacted, Some(&summary(1)), "jigga", HEAD, same_family, by_model).is_err());
        assert_eq!(independent_review(&compacted, Some(&summary(0)), "jigga", HEAD, same_family, by_model), Ok("mythos".into()));
    }

    #[test]
    fn every_refused_ship_line_says_why_and_what_to_do_next() {
        assert_eq!(
            no_merge("01234567", &no_open_pull(&["test/api".into(), "test/web".into()]), &open_a_pull_request("0123456789012345678901234567890123456789")),
            "Deck didn't merge commit 01234567: no open pull request into main in test/api, test/web has that commit as its head. Nothing was merged. Push the branch and open a pull request into main on GitHub for commit 0123456789012345678901234567890123456789, or end a reply with Deck ship <commit> once it exists."
        );
        assert_eq!(
            no_merge("01234567", &several_open_pulls(&["test/api#4".into(), "test/web#9".into()]), close_the_extra_pull()),
            "Deck didn't merge commit 01234567: more than one open pull request into main has that commit as its head (test/api#4, test/web#9), so Deck can't tell which to merge. Nothing was merged. Close the extra pull request, then end a reply with Deck ship <commit> again."
        );
        assert_eq!(
            no_merge("01234567", "the only review of it in this thread is your own, or your copy's", &ask_for_review(HEAD)),
            "Deck didn't merge commit 01234567: the only review of it in this thread is your own, or your copy's. Nothing was merged. Ask another agent to end a reply with Deck review passed 0123456789012345678901234567890123456789, then end a reply with Deck ship <commit> again."
        );
        assert_eq!(
            no_merge("01234567", "GitHub couldn't be read", ""),
            "Deck didn't merge commit 01234567: GitHub couldn't be read. Nothing was merged."
        );
        // Never a bare "nothing happened": each one names the commit.
        for note in [
            no_merge("01234567", &needs_full("Jigga"), ""),
            no_merge("01234567", crate::task_branches::NOT_GITHUB, ""),
        ] {
            assert!(note.starts_with("Deck didn't merge commit 01234567: ") && note.ends_with(" Nothing was merged."), "{note}");
        }
        assert_eq!(no_merge("01234567", &needs_full("Jigga"), ""), "Deck didn't merge commit 01234567: Jigga needs Full access with Plan mode off, both when its turn began and now. Nothing was merged.");
    }

    #[test]
    fn the_merge_note_gives_the_commit_and_what_happened_on_the_mac() {
        let commit = "1a2b3c4d5e6f".repeat(4);
        assert_eq!(merged_note("PR #84", Some(&commit[..40]), None, 0), "Merged PR #84 into main at 1a2b3c4d. Your Mac's main is updated. Awaiting your test.");
        assert_eq!(merged_note("PR #84", Some(&commit[..40]), None, 1), "Merged PR #84 into main at 1a2b3c4d. Your Mac's main is updated and your 1 local change there was kept. Awaiting your test.");
        assert_eq!(merged_note("PR #84", Some(&commit[..40]), None, 3), "Merged PR #84 into main at 1a2b3c4d. Your Mac's main is updated and your 3 local changes there were kept. Awaiting your test.");
        let deferred = crate::thread_git::Deferral::Files(vec!["README.md".into()]);
        assert_eq!(merged_note("PR #84", Some(&commit[..40]), Some(&deferred), 0), "Merged PR #84 into main at 1a2b3c4d. Your Mac's main wasn't updated: these files on your Mac have changes the merge also touches: README.md. Its files are as you left them.");
        assert_eq!(merged_note("fix/x", None, None, 0), "Merged fix/x. Your Mac's main is updated. Awaiting your test.");
        // Every form still ends the "ship it" before it.
        for kept in [0, 2] {
            assert!(merged_note("PR #84", Some(&commit[..40]), None, kept).starts_with(MERGED_NOTE));
        }
        assert!(merged_note("PR #84", None, Some(&deferred), 0).starts_with(MERGED_NOTE));
    }

    #[test]
    fn the_cancel_note_names_the_pull_request_when_there_is_one() {
        assert_eq!(cancel_note(Some(42)), "You cancelled the merge of PR #42. Agents won't merge in this thread until you say \"ship it\" again.");
        assert_eq!(cancel_note(None), "You cancelled the merge. Agents won't merge in this thread until you say \"ship it\" again.");
        assert!(cancel_note(Some(42)).starts_with(CANCEL_NOTE) && cancel_note(None).starts_with(CANCEL_NOTE));
        assert!(is_closed_note("PR #41 was closed without merging. Its task folder stays at /p."));
        assert!(!is_closed_note("The PR #41 was closed without merging."));
    }
}
