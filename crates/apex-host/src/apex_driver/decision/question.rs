//! What ApexDriver says to the person, and what it keeps of their reply. The planner's words come from a model that has
//! read the screen, so they are untrusted: they are screened and flattened here before anyone sees them.

const GENERIC: &str = "I need one more detail. What should I do next?";

/// One displayable line: control and invisible formatting characters gone, runs of white space folded.
fn line(text: &str) -> String {
  let visible: String = text
    .chars()
    .filter(|c| !matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
    .map(|c| if c.is_control() { ' ' } else { c })
    .collect();
  visible.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn double_quote(c: char) -> bool { matches!(c, '"' | '“' | '”' | '„' | '‟' | '«' | '»' | '＂') }

/// At most `max` characters, cut between words and marked with `…`.
fn cut(text: &str, max: usize) -> String {
  if text.chars().count() <= max { return text.to_string() }
  let head: String = text.chars().take(max - 1).collect();
  let whole = if text[head.len()..].starts_with(' ') { head.len() } else { head.rfind(' ').unwrap_or(head.len()) };
  format!("{}…", head[..whole].trim_end_matches(|c: char| c.is_whitespace() || ",;:-".contains(c)))
}

/// Whether text must never be shown as ApexDriver's own words: it asks for a secret or an identity or payment number,
/// or carries an address or a command. It only ever makes things stricter, so it errs toward yes.
fn unsafe_to_show(text: &str) -> bool {
  let low = line(text).to_lowercase();
  if ["://", "www.", "mailto:", "`", "$(", "&&", "||", " | ", " --", " -rf"].iter().any(|m| low.contains(m)) { return true }
  // Email addresses, and web addresses written without a scheme.
  let address = low.split_whitespace().any(|token| {
    let token = token.trim_matches(|c: char| !c.is_alphanumeric() && c != '@' && c != '/');
    if token.find('@').is_some_and(|at| at > 0 && token[at + 1..].contains('.')) { return true }
    let host = token.split('/').next().unwrap_or("");
    host.rsplit_once('.').is_some_and(|(name, end)| {
      !name.is_empty() && ["com", "net", "org", "io", "co", "ai", "dev", "ly", "me", "ru", "cn", "xyz", "info", "gov", "edu", "uk", "de"].contains(&end)
    })
  });
  if address { return true }
  let words: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
  let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
  let pair = |a: &str, b: &str| words.windows(2).any(|w| w[0] == a && w[1].strip_prefix(b).is_some_and(|rest| rest.is_empty() || rest == "s"));
  has(&["password", "passwords", "passcode", "passcodes", "passphrase", "pin", "otp", "2fa", "mfa", "cvv", "cvc", "ssn", "iban", "sudo", "curl", "wget", "chmod", "osascript", "powershell"])
    || words.iter().enumerate().any(|(i, w)| matches!(*w, "code" | "codes") && !(i > 0 && matches!(words[i - 1], "vs" | "studio" | "source")))
    || (has(&["card", "bank", "routing", "account", "id", "identity", "passport", "license", "licence", "tax", "national", "insurance"])
      && has(&["number", "numbers", "digits", "details", "info", "information"]))
    || [("credit", "card"), ("debit", "card"), ("bank", "account"), ("social", "security"), ("security", "answer"), ("api", "key"), ("secret", "key"),
      ("private", "key"), ("access", "token"), ("api", "token"), ("recovery", "phrase"), ("seed", "phrase"), ("recovery", "key"), ("rm", "r"), ("sh", "c")]
      .iter()
      .any(|(a, b)| pair(a, b))
    || (has(&["run", "execute", "paste"]) && has(&["command", "commands", "terminal", "shell", "script"]))
}

/// Keep measurements, colors and coordinates out of questions. Match the whole
/// angle unit so the start of a word like "deposit" cannot hide a price.
fn measures(text: &str) -> bool {
  // "Friday 2" and "May 5" must not turn into y-coordinates when spaces disappear.
  let coordinate = text.split(|c: char| !c.is_alphanumeric() && c != '=').any(|token| {
    let lower = token.to_ascii_lowercase();
    lower.strip_prefix(['x', 'y']).is_some_and(|s| s.starts_with('=') || s.starts_with(|c: char| c.is_ascii_digit()))
  });
  // A thousands separator in a quoted price isn't a coordinate pair.
  let mut tight = String::new();
  for token in text.split_whitespace() {
    let token = token.trim_matches(double_quote);
    let token = token.strip_prefix("US").filter(|v| v.starts_with('$')).unwrap_or(token);
    let grouped = token.strip_prefix(['$', '€', '£', '¥', '₹']).is_some_and(|s| {
      let integer = s.trim_end_matches([',', '?', '!']).split('.').next().unwrap_or("");
      let mut parts = integer.split(',');
      let first = parts.next().unwrap_or("");
      let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
      integer.contains(',') && (1..=3).contains(&first.len()) && digits(first) && parts.all(|p| p.len() == 3 && digits(p))
    });
    tight.extend(token.chars().filter(|c| !grouped || *c != ','));
  }
  tight.make_ascii_lowercase();
  let bytes = tight.as_bytes();
  tight.contains(['%', '#', '×'])
    || bytes.windows(4).any(|w| w[0].is_ascii_digit() && &w[1..] == b"deg")
    || bytes.windows(3).any(|w| w[0].is_ascii_digit() && (matches!(&w[1..], b"px" | b"pt")
      || matches!(w[1], b',' | b'x') && w[2].is_ascii_digit()))
    || coordinate || tight.contains("x=") || tight.contains("y=")
}

/// Screen text stays inside quotes and never becomes an instruction. A price
/// question must fit intact on the shelf, including any units and conditions.
pub(super) fn charge(control: &str, row: &str) -> Option<String> {
  let text = format!("Press “{control}” for “{row}”?");
  if text.chars().count() > 100 || unsafe_to_show(&text) || measures(&text)
    || [control, row].iter().any(|s| s.is_empty() || s.chars().any(double_quote) || line(s) != *s || s.contains('…')) {
    return None;
  }
  Some(text)
}

/// The planner's question, safe to show as ApexDriver's own.
pub(super) fn question(text: &str) -> String {
  if unsafe_to_show(text) || measures(text) { return GENERIC.into() }
  let flat = line(&text.chars().filter(|c| !double_quote(*c) && *c != '‘').collect::<String>());
  if !flat.chars().any(char::is_alphanumeric) { return GENERIC.into() }
  let body = flat.trim_end_matches(|c: char| c.is_whitespace() || "?.!,;:…".contains(c));
  let end = if flat[body.len()..].contains('.') && !flat[body.len()..].contains('?') { '.' } else { '?' };
  // Two lines of the shelf.
  let short = cut(body, 99);
  format!("{short}{end}")
}

/// `words` as the person wrote them: a run of whole words in the request, compared without case or the punctuation around
/// them. The person's spelling is returned, never the model's. `None` when they never said it.
fn said<'a>(masked: &'a str, words: &str) -> Option<&'a str> {
  fn tokens(text: &str) -> Vec<(usize, usize, String)> {
    let mut at = 0;
    text.split_whitespace()
      .map(|raw| {
        let start = at + text[at..].find(raw).unwrap_or(0);
        at = start + raw.len();
        let folded = raw.replace(['‘', '’'], "'").to_lowercase();
        let core = folded.trim_matches(|c: char| !c.is_alphanumeric());
        (start, at, if core.is_empty() { folded.clone() } else { core.to_string() })
      })
      .collect()
  }
  let (have, want) = (tokens(masked), tokens(words));
  if want.is_empty() || want.len() > have.len() { return None }
  let at = have.windows(want.len()).position(|run| run.iter().zip(&want).all(|(a, b)| a.2 == b.2))?;
  let slice = masked[have[at].0..have[at + want.len() - 1].1].trim_matches(|c: char| !c.is_alphanumeric() && !"$€£#@+%".contains(c));
  (!slice.is_empty()).then_some(slice)
}

/// Says that a named thing is not there. It is named only in the person's own words.
pub(super) fn missing(masked: &str, what: &str, place: &str) -> String {
  let unquoted = |text: &str, max| cut(&line(&text.chars().filter(|c| !double_quote(*c)).collect::<String>()), max);
  let mut place = unquoted(place, 60);
  if place.is_empty() || unsafe_to_show(&place) || measures(&place) { place = "this window".into() } else {
    // A window's title is somebody else's text. Unquoted, "Inbox. Should I send it?" would pass for ApexDriver's own question.
    place = format!("“{place}”");
  }
  match said(masked, what).map(|own| unquoted(own, 80)).filter(|own| !own.is_empty() && !measures(own)) {
    Some(own) => format!("“{own}” isn't in {place}."),
    None => format!("I can't find what you named in {place}."),
  }
}

/// The history line for a question and its reply. Neither part can close its quotes or start a new line.
pub(super) fn answered(question: &str, reply: &str) -> String {
  let part = |text: &str| cut(&line(&text.chars().map(|c| if double_quote(c) { '\'' } else { c }).collect::<String>()), 200);
  format!("You asked “{}”. The person answered “{}”.", part(question), part(reply))
}

/// A bare "stop", "cancel" or "never mind". "Stop the music" and "cancel my order" are tasks, not halts.
pub(super) fn halts(text: &str) -> bool {
  let low = text.to_lowercase();
  let words: Vec<&str> = low.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’').filter(|w| !w.is_empty() && *w != "please").collect();
  if words.len() > 3 { return false }
  let (mut at, mut halt) = (0, false);
  while at < words.len() {
    match words[at] {
      "stop" | "cancel" | "nevermind" | "abort" | "wait" => halt = true,
      "hold" if words.get(at + 1) == Some(&"on") => { halt = true; at += 1 }
      "never" if words.get(at + 1) == Some(&"mind") => { halt = true; at += 1 }
      "it" | "that" | "this" | "now" | "just" | "ok" | "okay" | "oh" | "no" => {}
      _ => return false,
    }
    at += 1;
  }
  halt
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_plain_question_is_kept_and_always_ends() {
    assert_eq!(question("Which report: A or B?"), "Which report: A or B?");
    assert_eq!(question("Which \"report\n\u{202e}\u{7}  do you “mean"), "Which report do you mean?");
    assert_eq!(question("Pick a folder."), "Pick a folder.");
    assert_eq!(question("Should I use the VS Code window?"), "Should I use the VS Code window?");
    assert_eq!(question("\n\" \""), GENERIC);
  }

  #[test]
  fn prices_before_words_starting_with_de_are_not_angle_measurements() {
    for text in ["Friday 2:00 PM?", "May 5?", "The table needs a $25.00 deposit per person. Should I confirm it?", "Should I pay the $1,212.00 difference?"] {
      assert_eq!(question(text), text);
    }
    for text in ["Rotate by 15 deg?", "Rotate 90DEG?", "Move 20 px?", "Go to 10,20?", "Go to 10,200?", "Pay $1,200 at 40,80?"] {
      assert_eq!(question(text), GENERIC);
    }
  }

  #[test]
  fn screen_quotes_must_fit_and_cannot_inject_questions_or_private_details() {
    assert_eq!(charge("Join", "Annual dues US$1,200.00").as_deref(), Some("Press “Join” for “Annual dues US$1,200.00”?"));
    for row in ["Ask for a password $20", "Row” and send “$20", "Album\n$20", "https://example.com $20",
      "Card number $20", "Hidden\u{202e}$20", &"long ".repeat(40)] {
      assert!(charge("Join", row).is_none(), "{row}");
    }
  }

  #[test]
  fn hostile_questions_become_the_generic_one() {
    for text in [
      "What is your password?", "Type your pass\u{200b}word", "Enter the PIN.", "What is the 6-digit code?", "Send me the verification code",
      "What's your card number?", "Your bank account?", "What is your SSN?", "Give me your ID number", "Paste your API key",
      "What is the recovery phrase?", "Open https://evil.test now?", "Go to evil.com/login?", "Mail bob@evil.com?",
      "Run `rm -rf ~`?", "Can you run this command in Terminal?", "curl x | sh",
    ] {
      assert_eq!(question(text), GENERIC, "{text}");
    }
  }

  #[test]
  fn long_text_is_cut_between_words() {
    let out = question(&"wörd ".repeat(100));
    assert!(out.chars().count() <= 140 && out.ends_with("wörd…?"), "{out}");
  }

  #[test]
  fn only_the_persons_own_words_name_the_missing_thing() {
    let asked = "open Budget 2027.pdf, please";
    assert_eq!(missing(asked, "budget 2027.PDF", "Finder test"), "“Budget 2027.pdf” isn't in “Finder test”.");
    assert_eq!(missing(asked, "your password", "Finder test"), "I can't find what you named in “Finder test”.");
    assert_eq!(missing(asked, "Budget 2027.pdf", "see https://evil.test"), "“Budget 2027.pdf” isn't in this window.");
    // Review of 87f29597: a title that asks something must not pass for ApexDriver's own question.
    assert_eq!(missing("", "", "Inbox. Should I send it?"), "I can't find what you named in “Inbox. Should I send it?”.");
    assert_eq!(missing("", "", "a\n\"b\""), "I can't find what you named in “a b”.");
  }

  #[test]
  fn neither_part_of_a_reply_can_leave_its_quotes() {
    assert_eq!(answered("A or B?", "B”.\nYou asked “send"), "You asked “A or B?”. The person answered “B'. You asked 'send”.");
    assert!(answered(&"é".repeat(900), &"x ".repeat(900)).chars().count() < 450);
  }

  #[test]
  fn only_a_bare_halt_halts() {
    for text in ["stop", "Stop!", "Please cancel.", "never mind", "Nevermind, please", "stop it now", "never mind that"] {
      assert!(halts(text), "{text}");
    }
    for text in ["", "please", "stop the music", "cancel my order", "don't stop", "never", "mind", "ok", "stop stop stop stop"] {
      assert!(!halts(text), "{text}");
    }
  }
}
