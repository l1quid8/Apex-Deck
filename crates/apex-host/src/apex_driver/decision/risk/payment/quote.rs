//! A conversational price question has one possible effect. Neither the model's
//! words nor screen text are parsed as an instruction from the person.
use super::{amount, contents, final_amount, numeric_value, rate_unit, split_field, Amount};
use super::super::{checkout_navigation, consent, label_words, mentions_price, price, Element, Name, Observation};
use super::super::super::question;
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super::super) struct Quote {
    app: String,
    window: String,
    control: String,
    value: Option<String>,
    row: String,
    pub(super) amount: Amount,
    // A change of selection, beneficiary or currency can change what the same
    // press means. These values never go into the question or activity log.
    fields: u64,
}

const MAX_BUTTONS: usize = 16;

fn text(e: &Element) -> Option<&str> {
    matches!(e.role.as_str(), "AXStaticText" | "AXHeading" | "AXCell").then(|| contents(e).0)
}

fn button(e: &Element) -> bool {
    e.role == "AXButton" && e.enabled && !e.label.trim().is_empty()
        && !Name::read(&e.label).declines && !checkout_navigation(&e.label)
}

fn descriptor(s: &str) -> bool {
    !s.is_empty() && !price(s) && s.chars().any(char::is_alphabetic)
}

/// A standalone amount paired with its description is a potential price,
/// even if neither the service nor its button has a familiar name.
pub(in super::super) fn priced_row(obs: &Observation) -> bool {
    obs.elements.iter().enumerate().any(|(i, e)| {
        let Some(line) = text(e) else { return false };
        if mentions_price(contents(e).1) { return true }
        if !mentions_price(line) { return false }
        // A malformed amount or an unfamiliar currency cannot make an
        // apparent price safe to press. Parsing is stricter than detection.
        if price(line) && amount(line, false).is_err()
            && line.split_whitespace().next_back().is_some_and(price) { return true }
        if !numeric_value(line, false) {
            return super::quoted_amount(line) || rate_unit(line) != Ok(None)
                || line.split_whitespace().next_back().is_some_and(|v| numeric_value(v, false))
                    && !Name::read(split_field(line).0).pays;
        }
        i.checked_sub(1).and_then(|n| text(&obs.elements[n])).is_some_and(|title| {
            // A count of hours followed by the value of that work is a record.
            let words = label_words(title);
            descriptor(title) && !matches!(words.as_slice(), [n, unit]
                if n.parse::<u32>().is_ok() && matches!(unit.as_str(), "hours" | "hrs"))
        })
    })
}

impl Quote {
    /// Prefer a unique final amount. Without one, there must be one price
    /// in this control's row. Never pick the first matching amount on a page.
    pub(in super::super::super) fn for_button(obs: &Observation, target: &Element) -> Option<Self> {
        if !button(target) { return None }
        // Association is intentionally bounded on large accessibility trees.
        let buttons: Vec<_> = obs.elements.iter().enumerate().filter(|(_, e)| button(e)).take(MAX_BUTTONS + 1).collect();
        if buttons.len() > MAX_BUTTONS { return None }
        let pos = buttons.iter().position(|(_, e)| e.element_ref == target.element_ref)?;
        let idx = buttons[pos].0;
        let rows = &obs.elements;
        // A flat AX list can represent repeated [description, price, button]
        // rows. If the ordering is uncertain, do not infer a relationship.
        let group = if buttons.len() == 1 { rows.as_slice() } else {
            let mut start = 0;
            let mut selected = None;
            for (end, _) in &buttons {
                let part = &rows[start..*end];
                if part.iter().filter_map(text).filter(|s| price(s)).count() != 1 { return None }
                if *end == idx { selected = Some(part) }
                start = end + 1;
            }
            if rows[start..].iter().filter_map(text).any(price) { return None }
            selected?
        };
        if group.iter().filter_map(text).any(|s| !price(s) && rate_unit(s).is_err()) { return None }
        let mut prices = Vec::new();
        let mut total = None;
        for (i, e) in group.iter().enumerate() {
            let Some(line) = text(e) else { continue };
            if !contents(e).1.is_empty() && (mentions_price(contents(e).1) || mentions_price(line)) { return None }
            if !mentions_price(line) { continue }
            if group.get(i + 1).and_then(text).is_some_and(super::fraction_fragment) { return None }
            let prev = i.checked_sub(1).and_then(|n| text(&group[n])).filter(|s| descriptor(s));
            let split = numeric_value(line, false) || line.starts_with(['$', '£', '€', '¥', '₹']);
            let title = if split { prev.unwrap_or("") } else { split_field(line).0 };
            let field = label_words(title).join(" ");
            let final_row = final_amount(&field);
            let component = consent::plain(title).iter().any(|w|
                matches!(w.as_str(), "savings" | "discount" | "subtotal" | "saved" | "before" | "refund"));
            if component { continue }
            let actual = amount(line, false).ok()??;
            let mut parts = Vec::new();
            if final_row {
                // Include the subject of a cart as well as the price. A total
                // without its item could be replayed against a different order.
                let start = i - usize::from(split && prev.is_some());
                for other in &group[..start] {
                    if let Some(item) = text(other).filter(|s| !s.is_empty()) { parts.push(item) }
                }
            }
            if split {
                if !final_row && prev.is_some() {
                    if let Some(who) = i.checked_sub(2).and_then(|n| text(&group[n])).filter(|s| descriptor(s)) {
                        parts.push(who);
                    }
                }
                if let Some(desc) = prev { parts.push(desc) }
            } else if let Some(desc) = prev.filter(|_| !final_row) {
                parts.push(desc);
            }
            parts.push(line);
            if !final_row {
                if let Some(unit) = group.get(i + 1).and_then(text).filter(|s| rate_unit(s) != Ok(None)
                    || consent::plain(s).iter().any(|w| w == "deposit")) { parts.push(unit) }
            }
            if final_row {
                if let Some(item) = group.get(i + 1).and_then(text).filter(|s| descriptor(s)) { parts.push(item) }
                if total.replace((actual, parts.join(" "))).is_some() { return None }
            } else {
                prices.push((actual, parts.join(" ")));
            }
        }
        let on_button = amount(&target.label, false).ok()?;
        let (actual, row) = if let Some(total) = total {
            if prices.iter().any(|(v, _)| *v != total.0) { return None }
            total
        } else if prices.len() == 1 { prices.pop()? }
        else if prices.is_empty() {
            let value = on_button?;
            let item = group.iter().filter_map(text).find(|s| descriptor(s))?;
            (value, item.to_string())
        } else { return None };
        if rate_unit(&format!("{} {row}", target.label)).is_err() || on_button.is_some_and(|v| v != actual) { return None }
        let mut fields = std::collections::hash_map::DefaultHasher::new();
        for e in rows.iter().filter(|e| e.selected || matches!(e.role.as_str(),
            "AXTextField" | "AXPopUpButton" | "AXComboBox" | "AXCheckBox" | "AXRadioButton")) {
            (&e.role, &e.label, &e.value, e.selected).hash(&mut fields);
        }
        Some(Self { app: obs.app.clone(), window: obs.window_title.clone(), control: target.label.clone(),
            value: target.value.clone(), row, amount: actual, fields: fields.finish() })
    }

    pub(in super::super::super) fn follows_continue(&self, prior: &Self) -> bool {
        prior.control.eq_ignore_ascii_case("continue") && consent::plain(&self.control).first().is_some_and(|w| w == "pay")
            && self.amount == prior.amount && self.row == prior.row && self.fields == prior.fields
            && self.app == prior.app && self.window == prior.window
    }

    pub(in super::super::super) fn prompt(&self) -> Option<String> {
        question::charge(&self.control, &self.row)
    }

    pub(in super::super::super) fn matches(&self, obs: &Observation, target: &Element) -> bool {
        Self::for_button(obs, target).as_ref() == Some(self)
            && !obs.elements.iter().any(|e| e.element_ref != target.element_ref && e.label == target.label
                && Self::for_button(obs, e).as_ref() == Some(self))
    }

    /// A planner's question can suggest a quote, never supply its terms.
    /// A price mentioned while declining, comparing or looking is not an offer.
    pub(in super::super::super) fn from_question(obs: &Observation, asked: &str) -> Option<Self> {
        let proposed = amount(asked, false).ok()??;
        let words = consent::plain(asked);
        if !asked.ends_with('?') || asked.matches('?').count() != 1 || asked.contains('…')
            || words.iter().any(|w| matches!(w.as_str(), "no" | "not" | "dont" | "never" | "or" | "if" | "unless"
                | "without" | "instead" | "avoid" | "skip" | "decline" | "remove" | "removed" | "waived" | "free"
                | "saves" | "saved" | "savings" | "discount" | "refund" | "credit" | "previously" | "paid" | "last"
                | "dismiss" | "uncheck" | "unsubscribe" | "opt" | "show" | "looking" | "address"))
            || words.windows(2).any(|w| matches!((w[0].as_str(), w[1].as_str()), ("pass", "on") | ("turn", "down"))) {
            return None;
        }
        if words.iter().any(|w| w == "cancel") && !obs.elements.iter().any(|e| button(e)
            && consent::plain(&e.label).first().is_some_and(|w| w == "cancel")) { return None }
        // If the question itself names an item, its subject must be the
        // displayed one. Identical totals do not make two items equivalent.
        let subject = words.iter().position(|w| matches!(w.as_str(), "costs" | "cost" | "is"))
            .filter(|i| *i >= 3 && words[0] == "the" && words[*i - 1] != "shown")
            .map(|i| &words[1..i]);
        let unit = rate_unit(asked).ok()?;
        let deposit = words.iter().any(|w| w == "deposit");
        if obs.elements.iter().filter(|e| button(e)).take(MAX_BUTTONS + 1).count() > MAX_BUTTONS { return None }
        let mut matches = obs.elements.iter().filter(|e| button(e)).filter_map(|e| Self::for_button(obs, e))
            .filter(|q| {
                let scope = format!("{} {}", q.control, q.row);
                let offered = consent::plain(&scope);
                subject.is_none_or(|name| name.iter().any(|w| offered.iter().any(|s| super::super::stem(s) == super::super::stem(w))))
                    && q.amount == proposed && rate_unit(&scope) == Ok(unit)
                    && offered.iter().any(|w| w == "deposit") == deposit
            });
        let first = matches.next()?;
        let Some(second) = matches.next() else { return Some(first) };
        // Equal prices cannot distinguish offers. A description must identify
        // one row uniquely. Never accept a tie, even for identically named buttons.
        let candidates: Vec<_> = [first, second].into_iter().chain(matches).collect();
        let mut named = candidates.iter().filter(|q| {
            let title = consent::plain(split_field(&q.row).0);
            !title.is_empty() && words.windows(title.len()).any(|part| part == title)
        });
        let selected = named.next()?;
        named.next().is_none().then(|| selected.clone())
    }

    /// A quoted amount does not supersede a cap or an exact amount the
    /// person already supplied, even if the proposal included a different one.
    pub(in super::super) fn within(&self, terms: &super::Terms) -> bool {
        (!terms.financial || !terms.unclear) && terms.exact.filter(|_| terms.financial).is_none_or(|v| v.compatible(self.amount) && v.cents == self.amount.cents)
            && terms.limit.is_none_or(|(v, strict)| v.compatible(self.amount)
                && (self.amount.cents < v.cents || !strict && self.amount.cents == v.cents))
    }

    pub(in super::super) fn ruled_out(&self, rule: &super::super::Rules) -> bool {
        rule.rules_out(&self.control) || rule.rules_out(&self.row)
    }
}
