//! `"$APEX_DECK_BIN" skill search|load|read`: an agent without Deck's skill
//! tools looks up skills. Asks the running daemon, like `thread`, and prints.

use serde_json::{json, Value};

const USAGE: &str = "Use \"$APEX_DECK_BIN\" skill search [words], skill load <id>, or skill read <id> <file> [--offset <n>].\n\
search lists skills by ID and what each is for; load prints one in full; read prints a reference file kept with it.";

/// The tool and its arguments. None asks for the usage text.
fn parse(args: &[String]) -> Result<Option<(&'static str, Value)>, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    Ok(Some(match words.as_slice() {
        ["help" | "--help" | "-h", ..] => return Ok(None),
        ["search", query @ ..] => ("search_skills", json!({ "query": query.join(" ") })),
        ["load", id] => ("load_skill", json!({ "id": id })),
        ["read", id, name] => ("read_skill_resource", json!({ "id": id, "name": name })),
        ["read", id, name, "--offset", offset] => {
            let offset: u64 = offset.parse().map_err(|_| "--offset takes a number.")?;
            ("read_skill_resource", json!({ "id": id, "name": name, "offset": offset }))
        }
        _ => return Err(USAGE.into()),
    }))
}

/// Runs `skill <args>` and returns the exit code: 0 shown, 1 not.
pub fn main(args: &[String]) -> i32 {
    let answer = match parse(args) {
        Ok(None) => Ok(USAGE.to_string()),
        Err(why) => Err(why),
        Ok(Some((tool, args))) => crate::task_cli::connect().and_then(|(stream, room, bot)| {
            let call = json!({ "cmd": "agent_skill", "args": { "room": room, "bot": bot, "tool": tool, "args": args } });
            let value = crate::local_call::through_daemon(stream, call)?;
            value.as_str().map(str::to_owned).ok_or_else(|| "Deck sent an answer this command can't read.".into())
        }),
    };
    match answer {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &[&str]) -> Result<Option<(&'static str, Value)>, String> {
        parse(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn each_verb_becomes_one_lookup_and_anything_else_explains_itself() {
        assert_eq!(read(&["search"]), Ok(Some(("search_skills", json!({ "query": "" })))));
        assert_eq!(read(&["search", "ios", "app"]), Ok(Some(("search_skills", json!({ "query": "ios app" })))));
        assert_eq!(read(&["load", "ui-101"]), Ok(Some(("load_skill", json!({ "id": "ui-101" })))));
        assert_eq!(read(&["read", "my-a", "b.md", "--offset", "20000"]), Ok(Some(("read_skill_resource", json!({ "id": "my-a", "name": "b.md", "offset": 20000 })))));
        assert_eq!(read(&["--help"]), Ok(None));
        for wrong in [&[][..], &["load"], &["load", "a", "b"], &["read", "a"], &["read", "a", "b", "--offset", "x"], &["save", "a"]] {
            assert!(read(wrong).is_err(), "{wrong:?}");
        }
    }
}
