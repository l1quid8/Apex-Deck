//! Which tool calls place, change or close a trade.
//!
//! A trade is put to the person every time, whatever the agent's access, and
//! "Always allow" is never offered for one: the next order can be for another
//! amount or another market. This only reads names and inputs, so it adds a
//! card. It never removes one: a call that isn't recognized here keeps the
//! rules it had. In doubt it says trade, which costs one more card.

use serde_json::Value;

/// Words that are a trade by themselves, unless the call only looks one up.
const TRADE: &[&str] = &["buy", "sell", "trade", "trades", "order", "orders", "leverage", "perp", "perps", "bet", "wager", "liquidate",
    "tpsl", "oco", "stoploss", "takeprofit"];
/// Words that are a trade next to one of the others: "position" alone also
/// moves a shape in a design tool, and "short" alone also makes a link.
const PAIRS: &[(&[&str], &[&str])] = &[
    (&["position", "positions"], &["open", "close", "reduce", "increase", "flip", "reverse", "exit"]),
    (&["long", "short"], &["open", "close", "market", "limit", "go", "stock", "stocks", "shares"]),
    (&["swap"], &["token", "tokens", "coin", "coins", "asset", "assets", "crypto", "execute"]),
    (&["margin"], &["isolated", "cross", "add"]),
    (&["exercise"], &["option", "options"]),
    (&["stop"], &["loss", "losses", "trailing", "price"]),
    (&["profit", "profits"], &["take"]),
    (&["tp", "sl"], &["set", "add", "place", "attach", "update", "modify", "move", "edit", "change", "cancel", "remove"]),
];
/// All-lowercase names such as `placeorder` give one word. These are the
/// starts and ends that make one a trade.
const JOINED: (&[&str], &[&str]) = (
    &["place", "create", "submit", "cancel", "modify", "execute", "amend", "new", "market", "limit", "open", "close"],
    &["order", "orders", "trade", "trades", "position", "positions", "buy", "sell", "swap", "bet"],
);
/// First words of a lookup, such as `get_open_orders`.
const LOOKUP: &[&str] = &["get", "read", "list", "search", "fetch", "find", "lookup", "inspect", "describe", "query", "view", "show", "check", "watch", "preview", "simulate", "estimate"];
/// Lookups that name the trade they try out: `preview_buy`.
const TRIAL: &[&str] = &["preview", "simulate", "estimate"];
/// Last words of a lookup without a verb, such as `order_history`.
const RECORD: &[&str] = &["history", "status", "book", "search", "lookup", "detail", "details", "info", "summary", "count", "types", "stats", "statistics", "report"];
/// First words of a plain list, such as `open_orders`.
const WHICH: &[&str] = &["my", "open", "recent", "filled", "closed", "pending", "past", "historical", "completed"];
/// What such a list or record may be about. Any other word, a verb above
/// all, makes the name no lookup: `update_order_status`.
const ABOUT: &[&str] = &["order", "orders", "trade", "trades", "bet", "bets", "perp", "perps", "position", "positions", "leverage", "account", "user", "portfolio",
    "market", "limit", "spot", "futures", "option", "options", "stock", "stocks", "crypto", "all"];
/// Verbs that make a lookup's name do more: `get_quote_place_order`.
const ACTS: &[&str] = &["place", "submit", "cancel", "close", "modify", "execute", "amend", "replace", "liquidate"];
/// The same after a joining word: `fetch_price_and_short`.
const JOINS: &[&str] = &["and", "then", "or"];
const ACTS_JOINED: &[&str] = &["buy", "sell", "trade", "order", "short", "long", "swap", "bet", "open", "reverse", "flip", "exit", "reduce", "increase", "set", "update", "add", "exercise"];
/// What follows "buy" or "sell" when it only describes what is looked up:
/// `list_sell_orders`.
const DESCRIBED: &[&str] = &["order", "orders", "side", "price", "prices", "power", "volume", "quote", "quotes", "limit", "limits", "signal", "signals", "wall", "walls",
    "pressure", "history", "trades", "rating", "ratings", "amount", "count", "options"];
/// `sort_order` and the like arrange a list.
const ARRANGES: &[&str] = &["sort", "display", "tab", "column", "row", "list", "z"];

/// Whether calling `tool` with `arguments` places, changes or closes a trade.
/// `tool` is the tool's own name, without its server.
pub fn is_trade(tool: &str, arguments: &Value) -> bool {
    let name = own_name(tool);
    let words = words(name);
    // Where the last part of a dotted name starts: `orders.list` is a list.
    let leaf = words.len() - self::words(name.rsplit(['.', '/', ':']).next().unwrap_or(name)).len();
    !looks_up(&words, leaf) && (names_a_trade(&words) || gives_a_trade(arguments))
}

/// Whether an order is among these inputs, whatever the call is named.
pub(crate) fn places_a_trade(arguments: &Value) -> bool {
    gives_a_trade(arguments)
}

/// A connector's tool can carry its app's name in front, `trade_desk__post`,
/// which says nothing about the call. A single last word, `orders__place`,
/// keeps the part before it.
fn own_name(tool: &str) -> &str {
    let Some((front, last)) = tool.rsplit_once("__") else { return tool };
    if words(last).len() > 1 {
        return last;
    }
    front.rfind("__").map_or(tool, |at| &tool[at + 2..])
}

/// Whether the name only looks something up. The verb has to lead: "list" or
/// "search" anywhere else is part of what a call acts on, `buy_from_list`.
fn looks_up(words: &[String], leaf: usize) -> bool {
    let is = |word: &String, list: &[&str]| list.contains(&word.as_str());
    let Some(first) = words.get(leaf) else { return false };
    let last = &words[words.len() - 1];
    let acts = words.iter().enumerate().any(|(i, word)| {
        let rest = &words[i + 1..];
        is(word, ACTS)
            || (is(word, JOINS) && rest.iter().any(|word| is(word, ACTS_JOINED)))
            || (word == "open" && rest.first().is_some_and(|next| next == "long" || next == "short") && rest.get(1).is_none_or(|after| after != "interest"))
            || (matches!(word.as_str(), "buy" | "sell") && !is(first, TRIAL) && !rest.first().is_some_and(|next| is(next, DESCRIBED)))
    });
    if acts {
        return false;
    }
    if is(first, LOOKUP) {
        return true;
    }
    let about = |words: &[String]| words.iter().all(|word| is(word, ABOUT) || is(word, WHICH));
    let listed = |word: &String| matches!(word.as_str(), "orders" | "trades" | "bets");
    (words.len() > 1 && is(last, RECORD) && about(&words[..words.len() - 1]))
        || (words.len() > 1 && is(&words[0], WHICH) && listed(last) && about(words))
        || (words.len() == 2 && listed(&words[0]) && last == "list")
}

fn names_a_trade(words: &[String]) -> bool {
    let has = |list: &[&str]| words.iter().any(|word| list.contains(&word.as_str()));
    let joined = |word: &String| JOINED.0.iter().any(|start| word.strip_prefix(start).is_some_and(|end| JOINED.1.contains(&end)));
    words.iter().enumerate().any(|(i, word)| {
        joined(word) || (TRADE.contains(&word.as_str()) && !(word == "order" && i > 0 && ARRANGES.contains(&words[i - 1].as_str())))
    }) || words == ["swap"]
        || PAIRS.iter().any(|(this, with)| has(this) && has(with))
}

/// Lowercase words of a tool name: `placeOrder`, `place_order`, `PLACE_ORDER`
/// and `placeOrder2` all start with `place` and `order`.
pub(crate) fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let chars: Vec<char> = name.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| chars[i]);
        // `placeOrder`, `HLPlaceOrder` and `order2` each start a word here.
        let starts = c.is_uppercase() && (before.is_some_and(|b| !b.is_uppercase()) || chars.get(i + 1).is_some_and(|next| next.is_lowercase()))
            || before.is_some_and(|b| b.is_numeric() != c.is_numeric());
        if !c.is_alphanumeric() || starts {
            words.push(String::new());
        }
        if c.is_alphanumeric() {
            words.last_mut().expect("starts with one").extend(c.to_lowercase());
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

/// Whether the inputs describe a trade, here or in a list of orders. This
/// finds one behind a general name: `execute` with `{"side": "buy"}`, or
/// `update` with `{"stop_loss": 95}`.
fn gives_a_trade(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(key, value)| {
            let key: String = key.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
            field_trades(&key, value) || gives_a_trade(value)
        }),
        Value::Array(items) => items.iter().any(gives_a_trade),
        // Some tools take their inputs as JSON inside text.
        Value::String(text) if text.trim_start().starts_with(['{', '[']) => serde_json::from_str::<Value>(text).is_ok_and(|inner| gives_a_trade(&inner)),
        _ => false,
    }
}

/// `key` is lowercase, without `_` or `-`.
fn field_trades(key: &str, value: &Value) -> bool {
    let text = value.as_str().map(|text| text.trim().to_lowercase());
    let side = |more: &[&str]| {
        text.as_deref().is_some_and(|text| {
            let first = text.split([' ', '_', '-']).next().unwrap_or_default();
            // `BUY_TO_OPEN` and `sell short` are sides too, a sentence isn't.
            more.contains(&text) || (matches!(first, "buy" | "sell") && text.len() <= 16)
        })
    };
    match key {
        "isbuy" | "issell" => value.is_boolean() || side(&["true", "false"]),
        "side" | "orderside" | "tradeside" | "positionside" => side(&["long", "short", "bid", "ask", "b", "a"]),
        "direction" => side(&["long", "short"]),
        "action" | "type" | "instruction" | "transactiontype" | "tradetype" | "orderaction" | "ordertype" | "intent" | "operation" => side(&[]) || text.as_deref().is_some_and(says_a_trade),
        "stoploss" | "stoplossprice" | "takeprofit" | "takeprofitprice" | "tpprice" | "slprice" | "tpsl" | "trailingstop" | "reduceonly" => !value.is_null() && value != false,
        "command" | "order" | "orders" | "trade" | "instructions" | "input" | "request" => text.as_deref().is_some_and(says_a_trade),
        _ => false,
    }
}

/// An order in words: "buy 10 AAPL", "sell $50 of ETH".
fn says_a_trade(text: &str) -> bool {
    let mut words = text.split_whitespace();
    matches!(words.next(), Some("buy" | "sell" | "short" | "long"))
        && words.next().is_some_and(|amount| amount.trim_start_matches(['$', '€', '£', '.']).starts_with(|c: char| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn placing_changing_and_closing_a_trade_are_trades() {
        for tool in ["place_order", "placeOrder", "orders.place", "orders__place", "cancel_all_orders", "modify_order", "market_buy", "polymarket_sell",
            "swap_tokens", "open_position", "close_position", "open_short", "set_leverage", "add_margin", "set_tpsl", "swap", "place_bet", "get_and_sell",
            "list_then_cancel_orders", "exercise_option", "TRADE", "hl-perp-order", "placeOrder2", "HLPlaceOrder", "placeorder", "marketbuy", "robinhood__place_order"] {
            assert!(is_trade(tool, &json!({})), "{tool}");
        }
    }

    #[test]
    fn a_lookup_word_elsewhere_in_the_name_hides_nothing() {
        for tool in ["buy_from_list", "sell_watchlist_item", "place_order_list", "order_list", "buy_search_result", "market_order_view", "show_and_buy",
            "get_quote_place_order", "fetch_price_and_short_stock", "get_quote_and_open_position", "check_price_open_long", "find_buy", "search_buy_token",
            "update_order_status", "create_order_report", "list_orders.cancel"] {
            assert!(is_trade(tool, &json!({})), "{tool}");
        }
    }

    #[test]
    fn stop_loss_and_take_profit_changes_are_trades() {
        for tool in ["set_stop_loss", "updateStopLoss", "move_stoploss", "cancel_take_profit", "setTakeProfit", "set_tp", "modify_sl", "set_trailing_stop", "set_stop_price"] {
            assert!(is_trade(tool, &json!({})), "{tool}");
        }
        assert!(is_trade("update", &json!({"symbol": "BTC", "stop_loss": 95000})));
        assert!(is_trade("update_position", &json!({"takeProfit": {"price": 120}})));
        assert!(!is_trade("update", &json!({"stop_loss": null, "reduce_only": false})));
        assert!(!is_trade("get_stop_loss", &json!({})));
        assert!(!is_trade("stop_server", &json!({})));
    }

    #[test]
    fn lookups_and_other_tools_are_not_trades() {
        for tool in ["get_open_orders", "list_positions", "getPositions", "search_trades", "preview_order", "preview_buy", "get_leverage", "get_balance",
            "list_sell_orders", "get_buy_power", "get_short_interest", "get_open_short_interest", "get_open_position", "order_search", "orders.list", "post_tweet", "create_pull_request",
            "set_sort_order", "reorder_tasks", "send_message", "shorten_url", "border_color", "set_position", "update_margin", "create_short_link",
            "swap_nodes", "log_exercise", "trade_desk__post_message", "trade_desk__get_quote", ""] {
            assert!(!is_trade(tool, &json!({})), "{tool}");
        }
        assert!(!is_trade("get_quote", &json!({"side": "buy"})), "a lookup with a side is still a lookup");
    }

    #[test]
    fn a_record_or_list_of_trades_is_not_a_trade() {
        for tool in ["order_history", "orderHistory", "trade_history", "order_status", "order_book", "account_order_history", "open_orders", "my_trades",
            "recent_trades", "orders_list", "trades.history", "open_order_status"] {
            assert!(!is_trade(tool, &json!({})), "{tool}");
        }
        // Without a word that says it is a list, it may well place one.
        for tool in ["orders", "trades", "close_orders", "new_orders"] {
            assert!(is_trade(tool, &json!({})), "{tool}");
        }
    }

    #[test]
    fn the_inputs_find_a_trade_behind_a_general_name() {
        for inputs in [
            json!({"coin": "BTC", "side": "BUY", "size": 1}),
            json!({"action": {"items": [{"coin": 0, "is_buy": false}]}}),
            json!({"action": "buy", "qty": 10}),
            json!({"transaction_type": "SELL"}),
            json!({"instruction": "BUY_TO_OPEN"}),
            json!({"direction": "short"}),
            json!({"command": "buy 10 AAPL"}),
            json!({"order": "Sell $50 of ETH"}),
            json!({"payload": "{\"side\": \"sell\"}"}),
            json!({"a": {"b": {"c": {"d": {"e": {"f": {"side": "sell"}}}}}}}),
        ] {
            assert!(is_trade("execute", &inputs), "{inputs}");
        }
        for inputs in [json!({"code": "1 + 1"}), json!({"side": "left"}), json!({"direction": "down"}), json!({"type": "message"}),
            json!({"command": "buy milk"}), json!({"text": "buy 10 get 1 free"}), json!({"action": "click"}), json!({"payload": "{not json"})] {
            assert!(!is_trade("execute", &inputs), "{inputs}");
        }
    }
}
