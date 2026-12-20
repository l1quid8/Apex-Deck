//! Return only an already visible title. Never put prompt excerpts in the catalog.
use std::collections::HashSet;

fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_lowercase)
        .filter(|w| {
            !matches!(
                w.as_str(),
                "the"
                    | "for"
                    | "and"
                    | "with"
                    | "from"
                    | "this"
                    | "that"
                    | "can"
                    | "you"
                    | "new"
                    | "chat"
                    | "work"
                    | "thread"
                    | "project"
                    | "update"
                    | "fix"
                    | "bug"
                    | "please"
                    | "help"
                    | "review"
                    | "question"
                    | "build"
                    | "how"
                    | "what"
            )
        })
        .collect()
}

pub(crate) fn confirmed_title(
    title: &str,
    prompts: impl Iterator<Item = String>,
) -> Option<String> {
    let keys = words(title);
    if keys.len() < 2 {
        return None;
    }
    let mut hits = 0;
    let mut total = 0;
    for prompt in prompts {
        let tokens = words(&prompt.chars().take(1200).collect::<String>());
        if tokens.len() < 2 {
            continue;
        }
        total += 1;
        let common = keys.intersection(&tokens).count();
        if common >= 2 && common * 2 > keys.len() {
            hits += 1;
        }
    }
    (hits * 2 > total).then(|| title.to_owned())
}

#[test]
fn requires_a_distinctive_title_and_prompt_majority() {
    let title = "Website to API engine";
    let check = |name, lines: &[&str]| confirmed_title(name, lines.iter().map(|s| s.to_string()));
    assert!(check(title, &["Build the API engine", "yes"]).is_some());
    assert!(check(title, &["Website design", "API engine", "plan dinner"]).is_none());
    assert!(check("New work thread", &["new work thread"]).is_none());
    assert!(check(title, &[]).is_none());
}
