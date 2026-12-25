//! Which tool calls place, change or close a trade.
//!
//! A trade is put to the person every time, whatever the agent's access, and
//! "Always allow" is never offered for one: the next order can be for another
//! amount or another market. This only reads names and inputs, so it adds a
//! card. It never removes one: a call that isn't recognized here keeps the
//! rules it had.

use serde_json::Value;

/// Words that are a trade by themselves, unless the call only looks one up.
const TRADE: &[&str] = &["buy", "sell", "trade", "trades", "order", "orders", "leverage", "perp", "perps", "tpsl", "bet", "wager", "liquidate"];
/// Words that are a trade next to one of the others: "position" alone also
/// moves a shape in a design tool, and "short" alone also makes a link.
const PAIRS: &[(&[&str], &[&str])] = &[
    (&["position", "positions"], &["open", "close", "reduce", "increase", "flip", "exit"]),
    (&["long", "short"], &["open", "close", "market", "limit", "go"]),
    (&["swap"], &["token", "tokens", "coin", "coins", "asset", "assets", "crypto", "execute"]),
    (&["margin"], &["isolated", "cross", "add"]),
    (&["exercise"], &["option", "options"]),
];
/// Words of a lookup, such as `get_open_orders`.
const LOOKUP: &[&str] = &["get", "read", "list", "search", "fetch", "find", "lookup", "inspect", "describe", "query", "view", "show", "check", "watch", "preview", "simulate", "estimate"];
/// Words that make a lookup's name do more: `list_then_cancel_orders`.
const THEN: &[&str] = &["and", "then", "place", "submit", "cancel", "close", "modify", "execute"];
/// `sort_order` and the like arrange a list.
const ARRANGES: &[&str] = &["sort", "display", "tab", "column", "row", "list", "z"];
/// Inputs that give the side of a trade.
const SIDE_KEYS: &[&str] = &["side", "is_buy", "isbuy", "order_side", "orderside"];
const SIDES: &[&str] = &["buy", "sell", "long", "short", "bid", "ask", "b", "a"];

/// Whether calling `tool` with `arguments` places, changes or closes a trade.
/// `tool` is the tool's own name, without its server.
pub fn is_trade(tool: &str, arguments: &Value) -> bool {
    let words = words(tool);
    let has = |list: &[&str]| words.iter().any(|word| list.contains(&word.as_str()));
    if has(LOOKUP) && !has(THEN) {
        return false;
    }
    let named = words.iter().enumerate().any(|(i, word)| {
        TRADE.contains(&word.as_str()) && !(word == "order" && i > 0 && ARRANGES.contains(&words[i - 1].as_str()))
    });
    named || words == ["swap"] || PAIRS.iter().any(|(this, with)| has(this) && has(with)) || gives_a_side(arguments, 0)
}

/// Lowercase words of a tool name: `placeOrder`, `place_order` and
/// `orders.place` all give `place` and `order` or `orders`.
fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut lower = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            words.push(String::new());
        } else {
            if c.is_uppercase() && lower {
                words.push(String::new());
            }
            words.last_mut().expect("starts with one").extend(c.to_lowercase());
        }
        lower = c.is_lowercase() || c.is_numeric();
    }
    words.retain(|word| !word.is_empty());
    words
}

/// Whether the inputs name a side, here or in a list of orders. This finds a
/// trade behind a general name, such as `execute` with `{"side": "buy"}`.
fn gives_a_side(value: &Value, depth: usize) -> bool {
    if depth > 4 {
        return false;
    }
    match value {
        Value::Object(fields) => fields.iter().any(|(key, value)| {
            let side = SIDE_KEYS.contains(&key.to_lowercase().as_str())
                && (value.is_boolean() || value.as_str().is_some_and(|side| SIDES.contains(&side.trim().to_lowercase().as_str())));
            side || gives_a_side(value, depth + 1)
        }),
        Value::Array(items) => items.iter().any(|item| gives_a_side(item, depth + 1)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn placing_changing_and_closing_a_trade_are_trades() {
        for tool in ["place_order", "placeOrder", "orders.place", "cancel_all_orders", "modify_order", "market_buy", "polymarket_sell",
            "swap_tokens", "open_position", "close_position", "open_short", "set_leverage", "add_margin", "set_tpsl", "swap", "place_bet", "get_and_sell",
            "list_then_cancel_orders", "exercise_option", "TRADE", "hl-perp-order"] {
            assert!(is_trade(tool, &json!({})), "{tool}");
        }
    }

    #[test]
    fn lookups_and_other_tools_are_not_trades() {
        for tool in ["get_open_orders", "list_positions", "getPositions", "search_trades", "preview_order", "get_leverage", "get_balance",
            "list_sell_orders", "get_short_interest", "order_search", "post_tweet", "create_pull_request", "set_sort_order", "reorder_tasks", "send_message", "shorten_url", "border_color", "set_position", "update_margin", "create_short_link",
            "swap_nodes", "log_exercise", ""] {
            assert!(!is_trade(tool, &json!({})), "{tool}");
        }
        assert!(!is_trade("get_quote", &json!({"side": "buy"})), "a lookup with a side is still a lookup");
    }

    #[test]
    fn a_side_in_the_inputs_finds_a_trade_behind_a_general_name() {
        assert!(is_trade("execute", &json!({"coin": "BTC", "side": "BUY", "size": 1})));
        assert!(is_trade("exchange", &json!({"action": {"items": [{"coin": 0, "is_buy": false}]}})));
        assert!(!is_trade("execute", &json!({"code": "1 + 1"})));
        assert!(!is_trade("render", &json!({"side": "left"})));
    }
}
