//! A payment grant is bounded by what the person specified. Compare only
//! the actual control and payment fields, never arbitrary words on the page.
use super::{consent, label_words, Observation, SIGNS};

#[derive(Clone, Debug, Default)]
pub(super) struct Terms {
    amounts: Vec<(String, String)>,
    recipient: Vec<String>,
}

// Compare decimal strings without rounding, exchanging currencies or
// guessing whether a grouping separator is a decimal point.
fn amounts(text: &str) -> Vec<(String, String)> {
    let text = text.to_lowercase();
    let mut out = Vec::new();
    for sign in SIGNS.iter().copied().chain(["dollars", "dollar", "bucks", "euros", "euro", "pounds"]) {
        for (i, _) in text.match_indices(sign) {
            let (left, right) = (&text[..i], &text[i + sign.len()..]);
            if sign.is_ascii() && sign != "$" && (left.ends_with(char::is_alphabetic) || right.starts_with(char::is_alphabetic)) { continue }
            let part = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',');
            let (before, after) = (left.trim_end(), right.trim_start());
            let n = if after.starts_with(part) {
                &after[..after.find(|c| !part(c)).unwrap_or(after.len())]
            } else {
                &before[before.trim_end_matches(part).len()..]
            };
            let n = n.trim_end_matches(['.', ',']);
            if n.is_empty() { continue }
            let currency = match sign {
                "usd" | "dollars" | "dollar" | "bucks" => "$",
                "eur" | "euro" | "euros" => "€",
                "gbp" | "pounds" => "£",
                s => s,
            };
            out.push((currency.into(), n.strip_suffix(".00").unwrap_or(n).into()));
        }
    }
    out
}

fn recipient(text: &str) -> Vec<String> {
    let words = consent::plain(text);
    let Some(i) = words.iter().position(|w| matches!(w.as_str(), "pay" | "send" | "wire" | "transfer" | "give")) else { return vec![] };
    let rest = &words[i + 1..];
    let start = rest.iter().position(|w| w == "to").map_or(0, |i| i + 1);
    rest[start..].iter().take_while(|w| !w.starts_with(|c: char| c.is_ascii_digit())
        && !matches!(w.as_str(), "$" | "the" | "this" | "my" | "it" | "now" | "for" | "from" | "via" | "with" | "using" | "and" | "then" | "on" | "in"))
        .cloned().collect()
}

impl Terms {
    pub(super) fn read(text: &str) -> Self {
        Self { amounts: amounts(text), recipient: recipient(text) }
    }

    pub(super) fn matches(&self, label: &str, obs: &Observation) -> bool {
        if self.amounts.is_empty() && self.recipient.is_empty() { return true }
        let mut seen = amounts(label);
        let mut names = vec![recipient(label)];
        for e in &obs.elements {
            let Some(value) = e.value.as_deref().filter(|v| !v.trim().is_empty()) else { continue };
            let field = label_words(&e.label).join(" ");
            match field.as_str() {
                "to" | "recipient" | "send to" | "payee" | "pay to" => names.push(consent::plain(value)),
                "amount" | "total" | "transfer amount" | "payment amount" => {
                    let other = amounts(value);
                    if other.is_empty() && !self.amounts.is_empty() { return false }
                    seen.extend(other);
                }
                _ => {}
            }
        }
        if !self.amounts.is_empty() && (seen.is_empty() || !self.amounts.iter().all(|a| seen.iter().all(|s| s == a))) { return false }
        names.retain(|n| !n.is_empty());
        self.recipient.is_empty() || !names.is_empty() && names.iter().all(|n| *n == self.recipient)
    }
}
