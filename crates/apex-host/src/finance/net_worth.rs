use super::{cents, FinanceAccount, FinanceNetWorthDay, FinanceState};
use jiff::{civil::Date, tz::TimeZone, Timestamp, ToSpan};
use std::collections::{BTreeMap, HashSet};

const MAX_DAYS: i64 = 730;

fn first_allowed(today: Date) -> Date {
    today.saturating_sub((MAX_DAYS - 1).days())
}

#[derive(Clone, Copy)]
enum AccountGroup {
    Cash,
    Credit,
    Loan,
    Other,
}

fn account_group(account: &FinanceAccount) -> AccountGroup {
    let subtype = account
        .subtype
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let credit = account.kind.eq_ignore_ascii_case("credit") || subtype.contains("credit");
    let loan = account.kind.eq_ignore_ascii_case("loan")
        || subtype.contains("loan")
        || subtype.contains("mortgage");
    if credit {
        AccountGroup::Credit
    } else if loan {
        AccountGroup::Loan
    } else if account.kind.eq_ignore_ascii_case("depository") {
        AccountGroup::Cash
    } else {
        AccountGroup::Other
    }
}

fn balance_cents(state: &FinanceState) -> i64 {
    state
        .accounts
        .iter()
        .map(|account| {
            let balance = cents(account.current_balance.unwrap_or_default());
            if matches!(
                account_group(account),
                AccountGroup::Loan | AccountGroup::Credit
            ) {
                -balance
            } else {
                balance
            }
        })
        .sum()
}

pub(super) fn record_net_worth(state: &mut FinanceState, today: Date, zone: TimeZone) -> bool {
    // A targeted refresh can observe the portfolio only once all banks are current.
    let current = !state.items.is_empty()
        && state.items.iter().all(|item| {
            item.error.is_none()
                && state
                    .accounts
                    .iter()
                    .any(|a| a.item_id == item.item_id && a.current_balance.is_some())
                && item
                    .last_synced_at
                    .and_then(|ms| Timestamp::from_millisecond(ms).ok())
                    .is_some_and(|stamp| stamp.to_zoned(zone.clone()).date() == today)
        });
    if current {
        let oldest = first_allowed(today).to_string();
        state.net_worth_days.retain(|date, _| date >= &oldest);
        state
            .net_worth_days
            .insert(today.to_string(), balance_cents(state) as f64 / 100.0);
    }
    current
}

pub(super) fn net_worth_history(state: &FinanceState, today: Date) -> Vec<FinanceNetWorthDay> {
    if state.items.is_empty() || state.accounts.is_empty() {
        return Vec::new();
    }
    let moving: HashSet<_> = state
        .accounts
        .iter()
        .filter(|a| matches!(account_group(a), AccountGroup::Cash | AccountGroup::Credit))
        .map(|a| a.account_id.as_str())
        .collect();
    let limit = first_allowed(today);
    let mut first = today;
    let mut flows = BTreeMap::<Date, i64>::new();
    for tx in &state.transactions {
        let Ok(date) = tx.date.parse::<Date>() else {
            continue;
        };
        if tx.pending || date > today {
            continue;
        }
        first = first.min(date.max(limit));
        if date >= limit && moving.contains(tx.account_id.as_str()) {
            *flows.entry(date).or_default() += cents(tx.amount);
        }
    }
    let recorded: BTreeMap<_, _> = state
        .net_worth_days
        .iter()
        .filter_map(|(day, value)| {
            let date = day.parse::<Date>().ok()?;
            (date >= limit && date <= today).then_some((date, cents(*value)))
        })
        .collect();
    if let Some((&earliest, _)) = recorded.first_key_value() {
        first = first.min(earliest);
    }

    let mut points = Vec::new();
    let mut balance = balance_cents(state);
    let mut day = today;
    loop {
        let observed = recorded.get(&day);
        if let Some(&value) = observed {
            balance = value;
        }
        points.push(FinanceNetWorthDay {
            date: day.to_string(),
            net_worth: balance as f64 / 100.0,
            estimated: observed.is_none(),
        });
        if day == first {
            break;
        }
        // Plaid uses positive outflow on both cash and credit accounts.
        balance += flows.get(&day).copied().unwrap_or_default();
        day = day.yesterday().expect("day is later than the lower bound");
    }
    points.reverse();
    points
}
