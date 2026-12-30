//! Bind one payment to the person's words and to the control actually pressed.
//! A follow-up can amend a detail. A model's question can only narrow it.
pub(super) mod quote;
use super::{consent, label_words, Element, Observation, SIGNS};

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
        "gbp" | "pound" | "pounds" => Some("£"),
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
    let value = text.split_once([':', ',']).map_or(text, |(_, v)| v.trim());
    numeric_value(text, false) || numeric_value(value, false)
}

/// A single price may be a total or a rate. A guest and a person are
/// equivalent, but a per-guest monthly rate has two independent units.
pub(super) fn rate_unit(text: &str) -> Result<Option<&'static str>, ()> {
    // Slash notation belongs to a price ("$25/month"), not dates or paths.
    let words = if text.contains('/') && super::price(text) {
        consent::plain(&text.replace('/', " per "))
    } else { consent::plain(text) };
    let mut unit = None;
    let mut previous = "";
    let mut after_number = false;
    for word in &words {
        after_number |= word.starts_with(|c: char| c.is_ascii_digit());
        let per = matches!(previous, "a" | "per" | "each");
        let found = match word.as_str() {
            "monthly" | "mo" => Some("month"),
            "annually" | "yearly" | "yr" => Some("year"),
            "weekly" => Some("week"),
            "daily" => Some("day"),
            "month" if per => Some("month"),
            "year" if per => Some("year"),
            "week" if per => Some("week"),
            "day" if per => Some("day"),
            "night" if previous == "per" => Some("night"),
            "hour" if previous == "per" => Some("hour"),
            "person" | "guest" if per && (previous != "a" || after_number) => Some("person"),
            _ if previous == "per" => return Err(()),
            _ => None,
        };
        if let Some(next) = found {
            if unit.replace(next).is_some_and(|seen| seen != next) { return Err(()) }
        }
        previous = word;
    }
    Ok(unit)
}

fn numeric_value(text: &str, bare: bool) -> bool {
    let lower = text.to_lowercase();
    let lower = lower.split_once('$').filter(|(code, _)| matches!(*code, "us" | "c" | "ca" | "au" | "a" | "nz" | "hk" | "sg"))
        .map_or(lower.as_str(), |(code, _)| &lower[code.len()..]);
    lower.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).all(|w| currency(w).is_some())
        && matches!(amount(text, bare), Ok(Some(_)))
}

fn units(text: &str) -> impl Iterator<Item = &'static str> + '_ {
    text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '-' | '/' | ':'))
        .filter_map(|w| currency(&w.to_lowercase()))
}

pub(super) fn contents(e: &Element) -> (&str, &str) {
    let value = e.value.as_deref().unwrap_or("").trim();
    if e.label.trim().is_empty() { (value, "") } else { (e.label.trim(), value) }
}

fn fraction_fragment(s: &str) -> bool {
    s.trim().strip_prefix(['.', ',']).is_some_and(|part| part.starts_with(|c: char| c.is_ascii_digit()))
}

fn adjacent(obs: &Observation, index: usize) -> Option<&str> {
    let text = |e: &Element| matches!(e.role.as_str(), "AXStaticText" | "AXHeading" | "AXCell");
    if !text(obs.elements.get(index)?) { return None }
    Some(contents(obs.elements.get(index + 1).filter(|e| text(e))?).0)
}

fn split_field(text: &str) -> (&str, &str) {
    if let Some((title, value)) = text.split_once(':') { return (title.trim(), value.trim()) }
    let Some(start) = text.find(|c: char| c.is_ascii_digit() || matches!(c, '$' | '€' | '£' | '¥' | '₹')) else {
        return (text, "");
    };
    let title = text[..start].trim_end();
    if let Some(code) = title.split_whitespace().next_back().filter(|w| currency(&w.to_lowercase()).is_some()) {
        return text.split_at(title.len() - code.len());
    }
    (title, &text[start..])
}

// A total of a component, quantity or discount is not the amount being charged.
// If multiple final amounts are shown they must agree, including the button.
fn final_amount(field: &str) -> bool {
    let words = consent::plain(field);
    if words.iter().any(|w| w == "total") {
        let terms: Vec<_> = words.iter().map(String::as_str).collect();
        let component = matches!(terms.as_slice(),
            ["total", "before" | "savings" | "discount" | "saved" | "points" | "items" | "shipping" | "tax" | "fees", ..]
            | ["sub" | "savings" | "discount" | "points" | "items" | "shipping" | "cart" | "tax" | "fees", "total"]);
        return !component;
    }
    matches!(field, "amount" | "amount due" | "transfer amount" | "payment amount" | "due today"
        | "balance due" | "you'll pay" | "you pay" | "amount payable" | "amount to pay")
}

pub(super) fn monetary(text: &str) -> bool {
    !matches!(amount(text, false), Ok(None))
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
        let tagged = before.strip_suffix('$').and_then(|s| {
            let code = s.split(|c: char| !c.is_alphabetic()).next_back()?;
            match code {
                "us" => Some("$"), "ca" | "c" => Some("cad"), "au" | "a" => Some("aud"),
                "nz" => Some("nzd"), "hk" => Some("hkd"), "sg" => Some("sgd"), _ => None,
            }
        });
        let prefix = tagged.or_else(|| before.chars().next_back().and_then(|c| currency(&before[before.len() - c.len_utf8()..])))
            .or_else(|| currency(before.split_whitespace().next_back().unwrap_or("")));
        let suffix = after.chars().next().and_then(|c| currency(&after[..c.len_utf8()]))
            .or_else(|| currency(after.split(|c: char| !c.is_alphabetic()).next().unwrap_or("")));
        if prefix.is_some() && suffix.is_some() && prefix != suffix { return Err(()) }
        let unit = prefix.or(suffix);
        if unit.is_none() && !bare { continue }
        if found.is_some() || before.ends_with(['-', '−', '.', ','])
            || tagged.is_none() && before.ends_with('$') && before[..before.len()-1].ends_with(char::is_alphabetic)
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
    ancillary: bool,
    metadata: bool,
    rate: Option<&'static str>,
    deposit: bool,
    /// Objects named only in the question must belong to the person's task.
    referred: Vec<String>,
    /// A price can be followed by the work it covers ("$200 for the repair").
    subject: Vec<String>,
    unclear: bool,
    financial: bool,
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
    let rest = match rest {
        [off, qualifier, ..] if off == "off" && matches!(qualifier.as_str(), "my" | "our" | "the") => &rest[1..],
        _ => rest,
    };
    // An invoice isn't a person. Don't silently drop an unfamiliar description
    // of a payee such as "my brother Sam".
    let qualified = matches!(rest.first().map(String::as_str), Some("my" | "our" | "the" | "other"));
    let object: Vec<_> = rest.iter().map(String::as_str)
        .skip_while(|w| matches!(*w, "the" | "other" | "my" | "our"))
        .take_while(|w| !matches!(*w, "for" | "with" | "using" | "now" | "please" | "this" | "from" | "online" | "on" | "before" | "it") && currency(w).is_none()
            && !w.starts_with(|c: char| c.is_ascii_digit())).collect();
    // A qualified obligation is an object of "pay". An unqualified Bill
    // or a named beneficiary still has to match a visible recipient.
    if matches!(object.as_slice(), ["invoice" | "order" | "balance" | "fee"])
        || qualified && matches!(object.as_slice(), ["bill" | "rent" | "insurance" | "mortgage" | "tuition" | "dues" | "premium"]
            | ["electric" | "electricity" | "gas" | "water" | "utility" | "phone" | "internet", "bill"]
            | ["credit", "card"] | ["credit", "card", "bill"] | [_, "dues" | "loan" | "invoice"]
            | ["parking", "ticket"] | ["taxes"] | ["car", "payment"] | ["gym", "membership"]
            | ["car" | "auto" | "home" | "health" | "life" | "renters", "insurance"]) {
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
        // "Actually make it $30" corrects an amount, not the recipient.
        if transfer.is_none() && correction.is_some() && matches!(recipient.iter().map(String::as_str).collect::<Vec<_>>().as_slice(),
            ["make"] | ["make", "that"] | ["change", "the", "amount"]) {
            recipient.clear();
        }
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
        Self { exact: value.filter(|_| !capped), limit: value.filter(|_| capped).map(|v| (v, strict)), recipient, transfer, unclear, amendment, financial: capped || monetary(text),
            ..Default::default() }
    }

    pub(super) fn answer(&mut self, text: &str, question: &str) {
        let words = consent::plain(question);
        let who = words.iter().any(|w| matches!(w.as_str(), "who" | "whom" | "recipient" | "payee"));
        let how_much = words.iter().any(|w| matches!(w.as_str(), "much" | "amount" | "price" | "cost" | "currency" | "budget" | "limit"));
        if who && self.recipient.is_empty() {
            self.recipient = name(&consent::plain(text));
            self.unclear |= self.recipient.is_empty();
            self.amendment = true;
        }
        if how_much {
            self.unclear |= self.exact.is_none() && self.limit.is_none();
        }
        // Interpret a bare number in the slot the person was answering.
        // Explicit money, a correction or a payee still counts in any reply.
        let reply = consent::plain(text);
        let terms = self.limit.is_some() || !self.recipient.is_empty() || self.transfer
            || reply.iter().any(|w| currency(w).is_some() || matches!(w.as_str(),
                "meant" | "recipient" | "payee" | "amount" | "instead" | "actually" | "only" | "maximum" | "limit" | "under"));
        let financial = words.iter().any(|w| transfer_verb(w) || matches!(w.as_str(), "order" | "buy" | "purchase" | "checkout"));
        let metadata = words.iter().any(|w| matches!(w.as_str(), "note" | "memo" | "message" | "card" | "account"));
        let option = metadata || words.iter().any(|w| matches!(w.as_str(), "size" | "quantity" | "many" | "pack" | "address"
            | "color" | "colour" | "style" | "variant" | "delivery" | "shipping" | "protection" | "warranty" | "gift" | "toppings"));
        let choice = words.iter().any(|w| matches!(w.as_str(), "which" | "what" | "where" | "or"));
        if !who && !how_much && !terms && !financial && (option || choice) {
            self.ancillary = true;
            self.metadata = metadata;
            if option { self.exact = None; self.amendment = false; }
        }
    }

    pub(super) fn is_amendment(&self) -> bool { self.amendment }

    pub(super) fn unrelated(&self, transfer: bool) -> bool {
        !self.unclear && !self.transfer && self.recipient.is_empty() && self.exact.is_none()
            && self.limit.is_none() && self.ancillary && (!transfer || self.metadata)
    }

    pub(super) fn has_price(&self) -> bool { self.exact.is_some() || self.limit.is_some() }

    pub(super) fn is_transfer(&self) -> bool { self.transfer }

    /// Only a single, current price in the displayed offer can authorize a
    /// newly disclosed charge. Parse the currency-bearing amount separately
    /// from incidental numbers (seat, quantity, date or card suffix).
    pub(super) fn offer(question: &str, asks_payment: bool) -> Option<Self> {
        let parts = consent::sentences(question);
        let (last, true) = parts.last()? else { return None };
        let words = consent::plain(last);
        let all = consent::plain(question);
        if parts.iter().filter(|(_, asks)| *asks).count() != 1
            || all.iter().any(|w| matches!(w.as_str(), "or" | "if" | "unless" | "not" | "dont" | "never"
                | "paid" | "spent" | "previously" | "yesterday" | "previous" | "last" | "was" | "were" | "wouldnt")) {
            return None;
        }
        let Some(price) = amount(question, false).ok()? else {
            // Without a new price, a clear payment question can still release
            // a hold on an existing purchase within the person's terms.
            return asks_payment.then(|| Self::read(question));
        };
        if all.iter().any(|w| matches!(w.as_str(), "saved" | "savings" | "discount" | "waived" | "refunded" | "refund" | "subtotal")) {
            return None;
        }
        let priced = all.iter().any(|w| matches!(w.as_str(), "charge" | "charges" | "cost" | "costs" | "fee" | "fare" | "deposit"
            | "bill" | "quote" | "total" | "price" | "month" | "monthly" | "year" | "annually" | "committing" | "ready"));
        if !(priced || super::price(last)) { return None }
        // Only a payment instruction can introduce a payee. Running the
        // correction parser on a service question could turn "Just checking
        // ... for the repair?" into a transfer to someone named Repair.
        let mut terms = if asks_payment || words.iter().any(|w| transfer_verb(w)) {
            Self::read(last)
        } else { Self::default() };
        if !asks_payment {
            // A generic continuation must refer back to the price, not name
            // a different action or object ("continue looking", "confirm address").
            let context = consent::plain(&parts[..parts.len()-1].iter().map(|(row, _)| row.as_str()).collect::<Vec<_>>().join(" "));
            let i = words.iter().position(|w| matches!(w.as_str(), "confirm" | "register" | "submit" | "proceed"
                | "continue" | "accept" | "book" | "change" | "switch" | "commit" | "committing" | "ahead" | "okay" | "ok"))?;
            if words[i] == "ahead" && (i == 0 || words[i-1] != "go") { return None }
            let describes = |w: &String| context.contains(w) || currency(w).is_some() || w.bytes().all(|b| b.is_ascii_digit())
                || matches!(w.as_str(), "the" | "it" | "this" | "that" | "you" | "your" | "to" | "for" | "me" | "now"
                    | "with" | "pay" | "go" | "ahead" | "committing" | "anyway" | "still" | "please");
            terms.referred = words[i+1..].iter().filter(|w| !describes(w)).cloned().collect();
        }
        terms.rate = rate_unit(question).ok()?;
        terms.deposit = all.iter().any(|w| w == "deposit");
        for (sentence, _) in &parts {
            let lower = sentence.to_lowercase();
            if let Some((before, after)) = lower.split_once(" for ") {
                if super::price(before) {
                    terms.subject = consent::plain(after).into_iter().skip_while(|w| w == "the").collect();
                }
            }
        }
        if terms.transfer {
            // A named recipient is always a constraint, including in a question.
            return Some(terms);
        }
        terms.exact = Some(price);
        terms.unclear = false;
        Some(terms)
    }

    pub(super) fn refers_to(&self, request: &[String], obs: &Observation) -> bool {
        // Accepting a quote can name the work for the first time in the
        // question. The description must belong to that exact price row.
        // Matching words elsewhere in the window cannot substitute for it.
        let quoted = !self.subject.is_empty() && request.iter().any(|w| matches!(w.as_str(), "quote" | "estimate"));
        if quoted {
            let mut rows = obs.elements.iter().filter(|e| e.role == "AXStaticText")
                .map(|e| contents(e).0).filter(|text| amount(text, false).ok().flatten() == self.exact);
            let Some(row) = rows.next() else { return false };
            let description = consent::plain(split_field(row).0);
            if rows.next().is_some() || !description.ends_with(&self.subject) { return false }
        }
        self.referred.iter().all(|w| request.contains(w) || quoted && self.subject.contains(w))
    }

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

    /// An accepted Host quote supplies an exact row even if a purchase
    /// has no separate total field. Transfers still require a verified payee.
    pub(super) fn matches_quote(&self, quote: &quote::Quote, label: &str, obs: &Observation) -> bool {
        if self.transfer { return self.matches(label, obs) }
        self.check(label, obs, false, false, Some(quote.amount))
    }

    pub(super) fn matches(&self, label: &str, obs: &Observation) -> bool {
        if self.transfer && (self.recipient.is_empty() || self.exact.is_none() && self.limit.is_none()) { return false }
        self.check(label, obs, false, false, None)
    }

    pub(super) fn offer_matches(&self, label: &str, obs: &Observation, fee: bool) -> bool {
        self.check(label, obs, true, fee, None)
    }

    fn check(&self, label: &str, obs: &Observation, offer: bool, fee: bool, quoted: Option<Amount>) -> bool {
        if self.unclear { return false }
        let needs_amount = self.has_price() || quoted.is_some();
        let mut seen = match amount(label, needs_amount && quoted.is_none()) { Ok(v) => v, Err(_) => return false };
        if quoted.is_some_and(|v| !reconcile(&mut seen, v)) { return false }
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
        let mut fees = None;
        let mut fees_agree = true;
        let mut record_unit = |code| unit.replace(code).is_none_or(|old| old == code);
        let scope_matches = |text: &str| {
            if text.is_empty() { return true }
            let Ok(unit) = rate_unit(text) else { return false };
            (unit.is_none() || unit == self.rate) && (self.deposit || !consent::plain(text).iter().any(|w| w == "deposit"))
        };
        if fee && needs_amount && !scope_matches(label) { return false }
        for (index, e) in obs.elements.iter().enumerate() {
            let (text, value) = contents(e);
            let (title, inline) = split_field(text);
            let field = label_words(title).join(" ");
            let field = if needs_amount && field.starts_with("amount ") {
                let units: Vec<_> = units(title).collect();
                if units.is_empty() { field } else {
                    if !units.into_iter().all(&mut record_unit) { return false }
                    "amount".into()
                }
            } else { field };
            let is_name = matches!(field.as_str(), "recipient" | "send to" | "payee" | "pay to" | "to");
            if matches!(e.role.as_str(), "AXLink" | "AXImage") && !(is_name && (!inline.is_empty() || !value.is_empty())) { continue }
            if is_name {
                let values = [inline, value].into_iter().filter(|s| !s.is_empty());
                let next = (inline.is_empty() && value.is_empty()).then(|| adjacent(obs, index)).flatten();
                if inline.is_empty() && value.is_empty() && next.is_none() { return false }
                for v in values.chain(next) {
                    if multiple_payees(v) || v.is_empty() { return false }
                    names.push(consent::plain(v));
                }
                continue;
            }
            if !needs_amount { continue }
            if super::mentions_price(text) && adjacent(obs, index).is_some_and(fraction_fragment) { return false }
            if fee && matches!(e.role.as_str(), "AXStaticText" | "AXHeading") && (!scope_matches(text) || !scope_matches(value)) {
                return false;
            }
            if matches!(e.role.as_str(), "AXPopUpButton" | "AXComboBox") {
                for option in [text, value] {
                    for code in units(option) {
                        if !record_unit(code) { return false }
                    }
                }
            }
            let is_currency = field.ends_with("currency");
            let total = final_amount(&field) || self.transfer && matches!(field.as_str(), "recipient gets" | "recipient receives");
            if is_currency || total {
                // Split static labels can be followed by a unit and then a value.
                // A field must carry its own value, even if other prices are near it.
                let split = inline.is_empty() && value.is_empty();
                let mut next = if split { adjacent(obs, index) } else { None };
                if total {
                    let unit_before_value = next.is_some_and(|s| currency(&s.to_lowercase()).is_some());
                    let amount_index = if split { index + 1 + usize::from(unit_before_value) } else { index };
                    for n in [index.checked_sub(1), Some(index + 1), Some(amount_index + 1)].into_iter().flatten() {
                        if let Some(other) = obs.elements.get(n) {
                            let (label, value) = contents(other);
                            for token in [label, value] {
                                if let Some(code) = currency(&token.to_lowercase()) {
                                    if !record_unit(code) { return false }
                                }
                            }
                        }
                    }
                    if unit_before_value { next = adjacent(obs, index + 1); }
                    if split && next.is_none_or(|s| !numeric_value(s, true)) { return false }
                } else if split && next.is_none() { return false }
                for v in [inline, value].into_iter().filter(|s| !s.is_empty()).chain(next) {
                    if is_currency {
                        let mut codes = units(v);
                        if !codes.next().is_some_and(&mut record_unit) || !codes.all(&mut record_unit) { return false }
                    } else {
                        let Ok(Some(actual)) = amount(v, true) else { return false };
                        if !reconcile(&mut seen, actual) { return false }
                    }
                }
            } else if fee && e.role == "AXStaticText" && super::price(text) {
                // An agreed service charge can be the only price displayed.
                // Never use a component in place of an available final total.
                let component = |row: &str| consent::plain(row).iter().any(|w|
                    matches!(w.as_str(), "savings" | "subtotal" | "saved" | "discount" | "tax" | "shipping" | "before"));
                let previous = index.checked_sub(1).and_then(|n| obs.elements.get(n)).map(contents);
                let standalone = numeric_value(text, false) && !previous.is_some_and(|(s, _)| component(s));
                let description = if standalone {
                    index.checked_sub(1).and_then(|n| obs.elements.get(n)).filter(|e| e.role == "AXStaticText")
                        .map_or(text, |e| contents(e).0)
                } else { text };
                let is_deposit = consent::plain(description).iter().any(|w| w == "deposit");
                let Ok(basis) = rate_unit(description) else { return false };
                let candidate = !component(text) && (standalone || field.ends_with("fee") || field.ends_with("charge")
                    || field.ends_with("cost") || text.contains(',') && quoted_amount(text) || basis.is_some() || is_deposit
                    || text.trim_end().ends_with('?') && text.to_lowercase().split_once(" for ").is_some_and(|(_, cost)| numeric_value(cost, false)));
                if candidate {
                    if self.rate != basis || self.deposit != is_deposit { return false }
                    fees_agree &= matches!(amount(text, false), Ok(Some(actual)) if reconcile(&mut fees, actual));
                }
            }
        }
        if fee && needs_amount && (self.deposit || self.rate.is_some()) {
            if !fees_agree || fees.is_none_or(|v| !reconcile(&mut seen, v)) { return false }
        }
        if seen.is_none() && fee && fees_agree { seen = fees }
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
