//! Bind one payment to the person's words and to the control actually pressed.
//! A follow-up can amend a detail. A model's question can only narrow it.
use super::{consent, label_words, Observation, SIGNS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Amount {
    cents: u64,
    currency: Option<&'static str>,
}

impl Amount {
    fn compatible(self, other: Self) -> bool {
        self.currency.is_none() || other.currency.is_none() || self.currency == other.currency
    }
}

fn reconcile(seen: &mut Option<Amount>, mut actual: Amount) -> bool {
    if let Some(prev) = *seen {
        if !actual.compatible(prev) || prev.cents != actual.cents { return false }
        actual.currency = actual.currency.or(prev.currency);
    }
    *seen = Some(actual);
    true
}

fn currency(token: &str) -> Option<&'static str> {
    match token {
        "usd" | "dollars" | "dollar" | "bucks" => Some("$"),
        "eur" | "euro" | "euros" => Some("€"),
        "gbp" | "pounds" => Some("£"),
        "cad" => Some("cad"),
        "aud" => Some("aud"),
        "nzd" => Some("nzd"),
        "hkd" => Some("hkd"),
        "sgd" => Some("sgd"),
        _ => SIGNS.iter().copied().find(|s| *s == token),
    }
}

/// A price on its own or after a separator, not an amount in prose.
pub(super) fn quoted_amount(text: &str) -> bool {
    let value = text.rsplit_once([':', ',']).map_or(text, |(_, v)| v.trim());
    numeric_value(text) || numeric_value(value)
}

fn numeric_value(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).all(|w| currency(w).is_some())
        && matches!(amount(text, false), Ok(Some(_)))
}

/// Read a single decimal amount, without rounding or exchanging currencies.
/// Commas must separate whole groups of three digits. A bare number is meaningful
/// in a transfer, an answer about amount or an amount field, not a cart count.
fn amount(text: &str, bare: bool) -> Result<Option<Amount>, ()> {
    let text = text.to_lowercase();
    let mut found = None;
    let mut rest = text.as_str();
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        let digits = &rest[start..];
        let before = text[..text.len() - digits.len()].trim_end();
        let numeric = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',');
        let n = digits[..digits.find(|c| !numeric(c)).unwrap_or(digits.len())].trim_end_matches(['.', ',']);
        rest = &digits[n.len()..];
        let after = rest.trim_start();
        let prefix = before.chars().next_back().and_then(|c| currency(&before[before.len() - c.len_utf8()..]))
            .or_else(|| currency(before.split_whitespace().next_back().unwrap_or("")));
        let suffix = after.chars().next().and_then(|c| currency(&after[..c.len_utf8()]))
            .or_else(|| currency(after.split(|c: char| !c.is_alphabetic()).next().unwrap_or("")));
        if prefix.is_some() && suffix.is_some() && prefix != suffix { return Err(()) }
        let unit = prefix.or(suffix);
        if unit.is_none() && !bare { continue }
        if found.is_some() || before.ends_with(['-', '−', '.', ','])
            || before.ends_with('$') && before[..before.len()-1].ends_with(char::is_alphabetic)
            || suffix.is_none() && rest.starts_with(char::is_alphabetic)
            || after.starts_with(|c: char| c.is_ascii_digit() || c == '%')
            || matches!(after.split_whitespace().next(), Some("thousand" | "million" | "billion" | "k" | "m"))
        { return Err(()) }
        let (whole, fraction) = n.split_once('.').unwrap_or((n, ""));
        if whole.contains(',') {
            let mut groups = whole.split(',');
            if !(1..=3).contains(&groups.next().unwrap_or("").len()) || groups.any(|g| g.len() != 3) { return Err(()) }
        }
        let cents = match fraction.len() {
            0 => 0,
            1 => fraction.parse::<u64>().map_err(|_| ())? * 10,
            2 => fraction.parse::<u64>().map_err(|_| ())?,
            _ => return Err(()),
        };
        let cents = whole.replace(',', "").parse::<u64>().ok().and_then(|v| v.checked_mul(100))
            .and_then(|v| v.checked_add(cents)).ok_or(())?;
        found = Some(Amount { cents, currency: unit });
    }
    if found.is_none() && (text.contains(['$', '€', '£', '¥', '₹']) || text.split_whitespace().any(|w| currency(w).is_some())) { return Err(()) }
    Ok(found)
}

#[derive(Clone, Debug, Default)]
pub(super) struct Terms {
    exact: Option<Amount>,
    limit: Option<(Amount, bool)>,
    recipient: Vec<String>,
    transfer: bool,
    amendment: bool,
    preference: bool,
    unclear: bool,
}

fn transfer_verb(w: &str) -> bool {
    matches!(w, "pay" | "send" | "wire" | "transfer" | "give" | "lend" | "shoot" | "move")
}

fn multiple_payees(value: &str) -> bool {
    value.contains([';', '/', '&', '+', '\n'])
        || value.match_indices(',').any(|(i, _)| !value[..i].ends_with(|c: char| c.is_ascii_digit())
            || !value[i + 1..].starts_with(|c: char| c.is_ascii_digit()))
        || consent::plain(value).iter().any(|w| matches!(w.as_str(), "and" | "or"))
}

fn name(words: &[String]) -> Vec<String> {
    let start = words.iter().position(|w| w == "to").map_or(0, |i| i + 1);
    let rest = &words[start..];
    // An invoice isn't a person. Don't silently drop an unfamiliar description
    // of a payee such as "my brother Sam".
    let qualified = matches!(rest.first().map(String::as_str), Some("my" | "our" | "the" | "other"));
    let mut object = rest.iter().map(String::as_str).skip_while(|w| matches!(*w, "the" | "other" | "my" | "our"));
    let first = object.next();
    // "Bill" may be a person's name. Only drop a qualified bill object.
    if matches!(first, Some("invoice" | "order" | "balance" | "fee"))
        || qualified && (first == Some("bill") || matches!(first, Some("electric" | "electricity" | "gas" | "water" | "utility" | "phone" | "internet"))
            && object.next() == Some("bill")) {
        return vec![];
    }
    rest.iter().skip_while(|w| w.as_str() == "the").take_while(|w| !w.starts_with(|c: char| c.is_ascii_digit()) && currency(w).is_none()
        && !matches!(w.as_str(), "this" | "it" | "now" | "for" | "from" | "via" | "with" | "using" | "and" | "then" | "on" | "in"
            | "only" | "instead" | "please" | "under" | "up" | "but" | "money" | "cash" | "funds"))
        .cloned().collect()
}

impl Terms {
    pub(super) fn read(text: &str) -> Self {
        let words = consent::plain(text);
        let plain = words.join(" ");
        let transfer = words.iter().position(|w| transfer_verb(w));
        let correction = words.iter().position(|w| matches!(w.as_str(), "meant" | "recipient" | "payee" | "actually"));
        let mut recipient = if let Some(i) = transfer.or(correction) {
            name(&words[i + 1..])
        } else if words.last().is_some_and(|w| w == "instead") || words.first().is_some_and(|w| w == "to") {
            name(&words)
        } else { vec![] };
        let strict = plain.contains("less than") || words.iter().any(|w| matches!(w.as_str(), "under" | "below"));
        let capped = strict || ["at most", "up to", "no more than", "not more than", "not over", "no higher than"]
            .iter().any(|p| plain.contains(p)) || words.iter().any(|w| matches!(w.as_str(), "max" | "maximum" | "limit" | "budget"));
        let correction = correction.is_some() || words.first().is_some_and(|w|
            matches!(w.as_str(), "only" | "just" | "make" | "change" | "instead" | "use" | "to"));
        let bare = transfer.is_some() || capped || correction || words.first().is_some_and(|w| w.starts_with(|c: char| c.is_ascii_digit()))
            || words.windows(2).any(|w| w[0] == "for" && w[1].starts_with(|c: char| c.is_ascii_digit()));
        let parsed = amount(text, bare);
        let value = parsed.ok().flatten();
        // A prohibition on a separate action (e.g. adding a warranty) stays in
        // Rules::forbidden. A negated payment or ambiguous amount is still barred.
        let negative = words.iter().enumerate().any(|(i, w)| match w.as_str() {
            "dont" | "not" => !words.get(i + 1).is_some_and(|act| consent::act(act) && !super::Name::read(act).pays),
            "except" | "neither" | "or" => true,
            _ => false,
        });
        let mut unclear = parsed.is_err() || capped && value.is_none()
            || !capped && negative
            || transfer.is_some() && words.windows(2).any(|p| p[0] == "and" && !consent::act(&p[1]));
        // A correction can change two fields in one utterance. Don't apply the
        // number while silently reusing the old recipient if a name follows it.
        if transfer.is_none() && correction && value.is_some() && !capped {
            let digits = |w: &String| w.bytes().all(|b| b.is_ascii_digit());
            let before = &words[..words.iter().position(digits).unwrap_or(0)];
            unclear |= before.iter().any(|w| currency(w).is_none() && !recipient.contains(w)
                && !matches!(w.as_str(), "make" | "it" | "that" | "only" | "just" | "change" | "the" | "amount"
                    | "use" | "instead" | "to" | "i" | "meant" | "actually" | "please"));
            let tail = &words[words.iter().rposition(digits).map_or(0, |i| i + 1)..];
            let rest = &tail[tail.iter().take_while(|w| currency(w).is_some()).count()..];
            let rest = if rest.first().is_some_and(|w| w == "and") { &rest[1..] } else { rest };
            match rest.first().map(String::as_str) {
                Some("to" | "for") => {
                    let who = name(&rest[1..]);
                    unclear |= who.is_empty() || !recipient.is_empty() && recipient != who
                        || rest[1..].iter().any(|w| matches!(w.as_str(), "and" | "to" | "for"));
                    recipient = who;
                }
                Some("please" | "instead" | "thanks") if rest.len() == 1 => {}
                Some(_) => unclear = true,
                None => {}
            }
        }
        // A number in a story about a previous payment is not a new instruction,
        // even when the planner asked how much to send.
        let amount_only = words.iter().all(|w| w.bytes().all(|c| c.is_ascii_digit())
            || currency(w).is_some() || matches!(w.as_str(), "please" | "thanks"));
        let amendment = !recipient.is_empty() || capped || value.is_some() && (correction || amount_only);
        let transfer = !recipient.is_empty() || transfer.is_some_and(|i| words[i] != "pay");
        Self { exact: value.filter(|_| !capped), limit: value.filter(|_| capped).map(|v| (v, strict)), recipient, transfer, unclear, amendment, preference: false }
    }

    pub(super) fn answer(&mut self, text: &str, question: &str) {
        let words = consent::plain(question);
        // A product option does not change a payment amount or recipient.
        if words.iter().any(|w| matches!(w.as_str(), "color" | "colour" | "size" | "style" | "variant"))
            && !words.iter().any(|w| transfer_verb(w) || matches!(w.as_str(), "who" | "whom" | "recipient" | "payee" | "much" | "amount"))
            && self.exact.is_none() && self.limit.is_none() && self.recipient.is_empty()
            && text.chars().all(|c| c.is_alphabetic() || c.is_whitespace() || c == '-') {
            self.preference = true;
        }
        if self.recipient.is_empty() && words.iter().any(|w| matches!(w.as_str(), "who" | "whom" | "recipient" | "payee")) {
            self.recipient = name(&consent::plain(text));
            self.unclear |= self.recipient.is_empty();
            self.amendment = true;
        }
        if words.iter().any(|w| matches!(w.as_str(), "much" | "amount")) {
            self.unclear |= self.exact.is_none() && self.limit.is_none();
        }
    }

    pub(super) fn is_amendment(&self) -> bool { self.amendment }

    pub(super) fn product_option(&self) -> bool {
        self.preference && !self.unclear
    }

    pub(super) fn is_transfer(&self) -> bool { self.transfer }

    pub(super) fn quoted_price(&self) -> bool {
        !self.unclear && !self.transfer && self.exact.is_some_and(|v| v.currency.is_some())
    }

    pub(super) fn keep_limit(&mut self, newer: &Self) {
        self.unclear |= newer.amendment && newer.unclear;
        if let Some((mut cap, strict)) = newer.limit {
            if cap.currency.is_none() { cap.currency = self.limit.and_then(|(v, _)| v.currency) }
            self.limit = Some((cap, strict));
        }
    }

    pub(super) fn amend(&mut self, newer: &Self) {
        self.unclear |= newer.unclear;
        self.transfer |= newer.transfer;
        if !newer.recipient.is_empty() { self.recipient.clone_from(&newer.recipient) }
        if let Some(mut amount) = newer.exact {
            if amount.currency.is_none() { amount.currency = self.exact.and_then(|v| v.currency) }
            self.exact = Some(amount);
        }
        self.keep_limit(newer);
    }

    pub(super) fn matches(&self, label: &str, obs: &Observation) -> bool {
        if self.transfer && (self.recipient.is_empty() || self.exact.is_none() && self.limit.is_none()) { return false }
        self.check(label, obs, false, false)
    }

    pub(super) fn offer_matches(&self, label: &str, obs: &Observation, fee: bool) -> bool {
        self.check(label, obs, true, fee)
    }

    fn check(&self, label: &str, obs: &Observation, offer: bool, fee: bool) -> bool {
        if self.unclear { return false }
        let needs_amount = self.exact.is_some() || self.limit.is_some();
        let mut seen = match amount(label, needs_amount) { Ok(v) => v, Err(_) => return false };
        let mut unit = None;
        let mut names = vec![];
        let words = consent::plain(label);
        if let Some(i) = words.iter().position(|w| transfer_verb(w)) {
            let who = name(&words[i + 1..]);
            if !who.is_empty() {
                if multiple_payees(label) { return false }
                names.push(who)
            }
        }
        for (index, e) in obs.elements.iter().enumerate() {
            let value = e.value.as_deref().unwrap_or("").trim();
            // Web accessibility often exposes all visible text in AXValue,
            // including both the field name and the number.
            let (text, value) = if e.label.trim().is_empty() { (value, "") } else { (e.label.trim(), value) };
            if matches!(e.role.as_str(), "AXPopUpButton" | "AXComboBox") {
                for option in [text, value] {
                    if let Some(code) = currency(&option.to_lowercase()) {
                        if unit.replace(code).is_some_and(|previous| previous != code) { return false }
                    }
                }
            }
            let (title, inline) = text.split_once(':').or_else(|| {
                let start = text.find(|c: char| c.is_ascii_digit() || matches!(c, '$' | '€' | '£' | '¥' | '₹'))?;
                let title = text[..start].trim_end();
                if let Some(code) = title.split_whitespace().next_back().filter(|w| currency(&w.to_lowercase()).is_some()) {
                    return Some(text.split_at(title.len() - code.len()));
                }
                Some(text.split_at(start))
            }).unwrap_or((text, ""));
            let field = label_words(title).join(" ");
            let is_total = field.split_whitespace().any(|w| w == "total")
                || matches!(field.as_str(), "amount" | "amount due" | "transfer amount" | "payment amount" | "due today" | "balance due" | "you'll pay");
            let is_name = matches!(field.as_str(), "to" | "recipient" | "send to" | "payee" | "pay to");
            let is_currency = field.ends_with("currency");
            if is_currency || is_total || is_name {
                let mut values = [inline.trim(), value].into_iter().filter(|s| !s.is_empty()).peekable();
                // Only an immediately adjacent static value can finish a split
                // label. Never resolve an empty form field from another control.
                let adjacent = if values.peek().is_none() && e.role == "AXStaticText" {
                    obs.elements.get(index + 1).filter(|n| n.role == "AXStaticText")
                        .map(|n| if n.label.trim().is_empty() { n.value.as_deref().unwrap_or("") } else { n.label.as_str() })
                } else { None };
                if adjacent.is_none() && values.peek().is_none() || is_total && adjacent.is_some_and(|s| !numeric_value(s)) { return false }
                for v in values.chain(adjacent) {
                    if is_name {
                        if multiple_payees(v) || v.trim().is_empty() { return false }
                        names.push(consent::plain(v));
                    } else if is_currency {
                        let Some(code) = currency(&v.trim().to_lowercase()) else { return false };
                        if unit.replace(code).is_some_and(|previous| previous != code) { return false }
                    } else {
                        let Ok(Some(actual)) = amount(v, true) else { return false };
                        if !reconcile(&mut seen, actual) { return false }
                    }
                }
            } else if fee && e.role == "AXStaticText" && super::price(text) {
                // Only a separately agreed fee can use a standalone price.
                // Discounts or subtotals never stand in for a missing total.
                if !numeric_value(text) && !field.ends_with("fee") { return false }
                let Ok(Some(actual)) = amount(text, false) else { return false };
                if !reconcile(&mut seen, actual) { return false }
            }
        }
        if let (Some(actual), Some(code)) = (&mut seen, unit) {
            if actual.currency.replace(code).is_some_and(|c| c != code) { return false }
        }
        if needs_amount {
            let Some(actual) = seen else { return false };
            if let Some(want) = self.exact {
                if !actual.compatible(want) || actual.cents != want.cents { return false }
            }
            if let Some((cap, strict)) = self.limit {
                if !actual.compatible(cap) || actual.cents > cap.cents || strict && actual.cents == cap.cents { return false }
            }
        }
        if self.recipient.is_empty() { return offer || names.is_empty() }
        // "Sam" can be shown as "Sam Smith", but not "Sammy", and the
        // button and fields must agree on every word they both display.
        let Some(longest) = names.iter().max_by_key(|n| n.len()) else { return false };
        names.iter().all(|n| n.starts_with(&self.recipient) && longest.starts_with(n))
    }
}
