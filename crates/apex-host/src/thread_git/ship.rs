//! `Deck ship <sha>`: when an agent's ship line may merge. Only the person's
//! own words count (D1): read here from the thread, never from the agent.

use crate::deck_notes::{self, BUSY, DONE, FAILED, KEPT, MERGED, NEXT, STOPPED, WAITING, WARN};
use apex_core::{Access, Compaction, Message, Speaker};

/// Whether a Deck note reports a merge, a cancel, or a pull request closed on
/// GitHub. Each one ends the "ship it" before it. Threads keep their old notes,
/// so the wording from before ("Merged PR #42 into main…") still counts.
pub(crate) fn ends_ship_it(note: &str) -> bool {
    let headline = deck_notes::headline(note);
    headline.starts_with("Merged PR #")
        || headline.ends_with(" is merged.")
        || headline.starts_with("You cancelled the merge")
        || is_closed_note(&headline)
}

fn is_closed_note(headline: &str) -> bool {
    headline.starts_with("PR #") && headline.contains(" was closed without merging.")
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
                if ends_ship_it(&message.text) {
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

/// How many file names a note lists before it only counts the rest.
const FILES_SHOWN: usize = 3;

/// Deck's note once GitHub has merged: whether this computer's main folder now has
/// it, what became of the person's own edits there, the builder's task folder
/// when it was kept (its path and why), and the merge commit.
pub(crate) fn merged_note(pr: &str, merge_commit: Option<&str>, deferred: Option<&super::Deferral>, kept_edits: usize, kept_folder: Option<(&str, &str)>) -> String {
    use super::{Deferral, COMPUTER};
    let mut details: Vec<String> = merge_commit.map(|sha| format!("Merge commit {}", sha.get(..8).unwrap_or(sha))).into_iter().collect();
    let body = match deferred {
        None => {
            let kept = match kept_edits {
                0 => String::new(),
                1 => ", and your 1 local change there was kept".into(),
                n => format!(", and your {n} local changes there were kept"),
            };
            format!("The project folder on your {COMPUTER} is up to date{kept}. It's ready for you to test.")
        }
        Some(Deferral::Files(files)) => {
            let mut shown = files.iter().take(FILES_SHOWN).map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", ");
            if files.len() > FILES_SHOWN {
                shown.push_str(&format!(" and {} more", files.len() - FILES_SHOWN));
            }
            details.push(format!("Files: {shown}"));
            let count = if files.len() == 1 { "1 file".to_owned() } else { format!("{} files", files.len()) };
            format!(
                "{WARN} I didn't update the project folder on your {COMPUTER}. It has local changes in {count} that this merge also touches, so I left your files as they are.\n\n\
                 {NEXT} Ask an agent here to combine your local changes with the new main."
            )
        }
        Some(why) => format!("{WARN} I didn't update the project folder on your {COMPUTER}: {why}. Your files there are as you left them."),
    };
    let folder = kept_folder.map(|(path, why)| format!("\n\n{KEPT} I kept the task folder {path}: {why}.")).unwrap_or_default();
    let details = if details.is_empty() { String::new() } else { format!("\n\n{}", details.join(" · ")) };
    format!("{MERGED} **{pr} is merged.**\n\n{body}{folder}{details}")
}

/// Deck's note when a merge that was under way stopped.
pub(crate) fn blocked_note(what: &str, why: &str) -> String {
    format!("{FAILED} **I couldn't merge {what}.**\n\n{why}")
}

/// Deck's note when the person cancels a merge.
pub(crate) fn cancel_note(pr: Option<u64>) -> String {
    let what = pr.map(|pr| format!("the merge of PR #{pr}")).unwrap_or_else(|| "the merge".into());
    format!("{STOPPED} **You cancelled {what}.**\n\nAgents won't merge in this thread until you say \"ship it\" again.")
}

/// Deck's note when a ship line came without the person's words.
pub(crate) fn not_said() -> String {
    format!("{WAITING} **This one needs your go-ahead.**\n\nYou haven't said \"ship it\" in this thread since the last merge, so I won't merge it on my own.\n\n{NEXT} Tap Merge once the checks pass.")
}

/// Deck's note when `name`'s receipt line for a commit was not taken.
pub(crate) fn not_accepted(name: &str, short: &str, why: &str, next: &str) -> String {
    let why = why.trim().trim_end_matches('.');
    let next = if next.is_empty() { String::new() } else { format!("\n\n{NEXT} {next}") };
    format!("{WARN} **I couldn't accept {name}'s receipt for commit {short}.**\n\nHere's why: {why}. Nothing changed.{next}")
}

/// Deck's note when `name`'s review line did not count.
pub(crate) fn review_not_counted(name: &str, short: &str, why: &str) -> String {
    format!("{WARN} **{name}'s review of commit {short} wasn't counted.**\n\nHere's why: {why}.")
}

/// Deck's note when a review is kept for a later ship line.
pub(crate) fn review_noted(name: &str, short: &str) -> String {
    format!("{DONE} **{name}'s review of commit {short} is noted.**\n\nI'll check it when someone ships that commit.")
}

/// Deck's note when a new commit ends the go-ahead given for `old`.
pub(crate) fn go_ahead_ended(what: &str, old: &str) -> String {
    format!("{WARN} **{what} has a new commit, so your go-ahead for {old} no longer applies.**\n\nNothing was merged.")
}

/// Deck's note when `other`'s merge has to land before `name`'s.
pub(crate) fn one_at_a_time(other: &str, name: &str) -> String {
    format!("{BUSY} **{other}'s merge is still in progress.**\n\nI merge one pull request per thread at a time.\n\n{NEXT} {name}, end a reply with your Deck ship or Deck built line again after it lands.")
}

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
    let next = match next.trim() {
        "" => String::new(),
        next => format!("\n\n{NEXT} {next}"),
    };
    format!("{FAILED} **I didn't merge commit {short}.**\n\nHere's why: {why}. Nothing was merged.{next}")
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
            "🎉 **PR #41 is merged.**\n\nThe project folder on your Mac is up to date.",
            "**PR #41 is merged.**\n\nThe project folder on your Mac is up to date.",
            "🛑 **You cancelled the merge of PR #41.**\n\nAgents won't merge in this thread until you say \"ship it\" again.",
            "🗃️ **PR #41 was closed without merging.**\n\nIts task folder stays at /p.",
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
            "🔴 **I didn't merge commit 01234567.**\n\nHere's why: no open pull request into main in test/api, test/web has that commit as its head. Nothing was merged.\n\n👉 Push the branch and open a pull request into main on GitHub for commit 0123456789012345678901234567890123456789, or end a reply with Deck ship <commit> once it exists."
        );
        assert_eq!(
            no_merge("01234567", &several_open_pulls(&["test/api#4".into(), "test/web#9".into()]), close_the_extra_pull()),
            "🔴 **I didn't merge commit 01234567.**\n\nHere's why: more than one open pull request into main has that commit as its head (test/api#4, test/web#9), so Deck can't tell which to merge. Nothing was merged.\n\n👉 Close the extra pull request, then end a reply with Deck ship <commit> again."
        );
        assert_eq!(
            no_merge("01234567", "the only review of it in this thread is your own, or your copy's", &ask_for_review(HEAD)),
            "🔴 **I didn't merge commit 01234567.**\n\nHere's why: the only review of it in this thread is your own, or your copy's. Nothing was merged.\n\n👉 Ask another agent to end a reply with Deck review passed 0123456789012345678901234567890123456789, then end a reply with Deck ship <commit> again."
        );
        assert_eq!(
            no_merge("01234567", "GitHub couldn't be read", ""),
            "🔴 **I didn't merge commit 01234567.**\n\nHere's why: GitHub couldn't be read. Nothing was merged."
        );
        // Never a bare "nothing happened": each one names the commit.
        for note in [
            no_merge("01234567", &needs_full("Jigga"), ""),
            no_merge("01234567", crate::task_branches::NOT_GITHUB, ""),
        ] {
            assert!(note.starts_with("🔴 **I didn't merge commit 01234567.**") && note.ends_with(" Nothing was merged."), "{note}");
        }
        assert_eq!(no_merge("01234567", &needs_full("Jigga"), ""), "🔴 **I didn't merge commit 01234567.**\n\nHere's why: Jigga needs Full access with Plan mode off, both when its turn began and now. Nothing was merged.");
    }

    /// These notes as this computer words them.
    fn here(note: &str) -> String {
        note.replace("your Mac", &format!("your {}", crate::thread_git::COMPUTER))
    }

    #[test]
    fn the_merge_note_leads_with_the_merge_and_says_what_happened_on_this_computer() {
        let commit = &"1a2b3c4d5e6f".repeat(4)[..40];
        let done = |kept| merged_note("PR #84", Some(commit), None, kept, None);
        assert_eq!(done(0), here("🎉 **PR #84 is merged.**\n\nThe project folder on your Mac is up to date. It's ready for you to test.\n\nMerge commit 1a2b3c4d"));
        assert!(done(1).contains("is up to date, and your 1 local change there was kept. It's ready"));
        assert!(done(3).contains("is up to date, and your 3 local changes there were kept. It's ready"));
        assert_eq!(merged_note("fix/x", None, None, 0, None), here("🎉 **fix/x is merged.**\n\nThe project folder on your Mac is up to date. It's ready for you to test."));
        let why = crate::thread_git::Deferral::Reason("its main has commits that aren't on GitHub.".into());
        assert_eq!(
            merged_note("PR #84", Some(commit), Some(&why), 0, Some(("/p", "it has unsaved changes"))),
            here("🎉 **PR #84 is merged.**\n\n⚠️ I didn't update the project folder on your Mac: its main has commits that aren't on GitHub. Your files there are as you left them.\n\n📌 I kept the task folder /p: it has unsaved changes.\n\nMerge commit 1a2b3c4d")
        );
    }

    #[test]
    fn a_long_list_of_files_is_counted_not_dumped() {
        let files = |n: usize| crate::thread_git::Deferral::Files((1..=n).map(|i| format!("src/{i}.ts")).collect());
        let note = merged_note("PR #369", Some("5b7e07d1aa"), Some(&files(35)), 0, None);
        assert_eq!(
            note,
            here("🎉 **PR #369 is merged.**\n\n⚠️ I didn't update the project folder on your Mac. It has local changes in 35 files that this merge also touches, so I left your files as they are.\n\n👉 Ask an agent here to combine your local changes with the new main.\n\nMerge commit 5b7e07d1 · Files: `src/1.ts`, `src/2.ts`, `src/3.ts` and 32 more")
        );
        let one = merged_note("PR #369", None, Some(&files(1)), 0, None);
        assert!(one.contains("local changes in 1 file that") && one.ends_with("Files: `src/1.ts`"), "{one}");
        for note in [note, one] {
            assert!(ends_ship_it(&note) && ends_ship_it(&crate::deck_notes::plain(&note)), "{note}");
        }
    }

    #[test]
    fn the_cancel_note_names_the_pull_request_when_there_is_one() {
        assert_eq!(cancel_note(Some(42)), "🛑 **You cancelled the merge of PR #42.**\n\nAgents won't merge in this thread until you say \"ship it\" again.");
        assert!(cancel_note(None).starts_with("🛑 **You cancelled the merge.**"));
        assert!(ends_ship_it(&cancel_note(Some(42))) && ends_ship_it(&cancel_note(None)));
        assert!(!ends_ship_it("The PR #41 was closed without merging."));
        for other in [blocked_note("PR #42", "Merge stopped."), not_said(), no_merge("01234567", "why", ""), go_ahead_ended("PR #42", "01234567")] {
            assert!(!ends_ship_it(&other), "{other}");
        }
    }
}
