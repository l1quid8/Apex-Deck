//! Payment requests through the real consent, planning and helper dispatch loop.
use super::*;

fn transfer(recipient: &str, amount: &str) -> serde_json::Value {
    let mut to = el("e2", "AXTextField", "Recipient", 20);
    let mut sum = el("e3", "AXTextField", "Amount", 40);
    to["value"] = json!(recipient);
    sum["value"] = json!(amount);
    json!([el("e1", "AXButton", "Pay", 1), to, sum])
}

fn page(button: &str, text: &str) -> serde_json::Value {
    let mut note = el("e2", "AXStaticText", text, 20);
    note["actions"] = json!([]);
    json!([el("e1", "AXButton", button, 1), note])
}

/// Web text often arrives as a value with no accessibility label.
fn web(button: &str, lines: &[&str]) -> serde_json::Value {
    let mut elements = vec![el("e1", "AXButton", button, 1)];
    for (i, line) in lines.iter().enumerate() {
        let mut text = el(&format!("e{}", i + 2), "AXStaticText", "", 20 + i as i64 * 12);
        text["actions"] = json!([]);
        text["value"] = json!(line);
        elements.push(text);
    }
    json!(elements)
}

fn currency(unit: &str) -> serde_json::Value {
    let mut form = transfer("Sam", "20.00");
    let mut choice = el("e4", "AXPopUpButton", "Currency", 60);
    choice["value"] = json!(unit);
    form.as_array_mut().unwrap().push(choice);
    form
}

fn ask_then_pay(n: usize, question: &str) -> Verb {
    match n {
        0 => Verb::AskPerson { question: question.into() },
        1 => press("e1"),
        _ => done(),
    }
}

/// Wait for the actual question and for the planner to attempt the next step
/// after the reply. A missing proposal mustn't pass a refusal test.
async fn answer(r: &mut Rig, text: &str, prior_acts: usize) {
    answer_shown(r, text, prior_acts, None).await;
}

async fn answer_shown(r: &mut Rig, text: &str, prior_acts: usize, expected: Option<&str>) {
    let seen = r.app.until(|v| is_confirm(v) || v["message"]["kind"] == "steer").await;
    assert!(!seen.iter().any(is_confirm), "{seen:?}");
    if let Some(expected) = expected {
        assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], expected);
    }
    assert_eq!(r.count("driver/act"), prior_acts, "{text}");
    let before = r.decider.calls.load(Ordering::SeqCst);
    goal(&mut r.app, text).await;
    let (_, cards) = paid(r).await;
    assert_eq!(cards, 0, "{text}");
    assert!(r.decider.calls.load(Ordering::SeqCst) > before, "{text}");
}

#[tokio::test]
async fn full_access_checks_the_answer_and_corrections_against_the_transfer() {
    let how_much: fn(usize) -> Verb = |n| ask_then_pay(n, "How much should I send Sam?");
    let who: fn(usize) -> Verb = |n| ask_then_pay(n, "Who should get the $20?");
    let details: fn(usize) -> Verb = |n| ask_then_pay(n, "Which details should I use?");
    let sam: Screens = |_| transfer("Sam", "$20.00");
    let eve: Screens = |_| transfer("Eve", "$20.00");
    for (request, reply, script, screen, sent) in [
        ("pay Sam", "$20", how_much, sam, 1),
        ("pay Sam", "$20", how_much, |_| transfer("Sam", "$200.00"), 0),
        ("send Sam $20", "I paid $500 last time", how_much, |_| transfer("Sam", "$500"), 0),
        ("send Sam $20", "$500 last time", how_much, |_| transfer("Sam", "$500"), 0),
        ("send Sam $20", "yes, I paid $500 last time", how_much, |_| transfer("Sam", "$500"), 0),
        ("send $20", "Sam", who, eve, 0),
        ("send Sam $20", "only $5", details, sam, 0),
        ("send Sam $20", "I meant Eve", details, sam, 0),
        ("send Sam $20", "I meant Eve", details, eve, 1),
        ("send Sam $20", "make it $25 for Eve", details, |_| transfer("Sam", "$25.00"), 0),
        ("send Sam $20", "only $5 to Eve", details, |_| transfer("Sam", "$5.00"), 0),
        ("pay Sam $20", "just $20 for Eve", details, sam, 0),
        ("send Sam $20", "send $25 to Eve instead", details, |_| transfer("Eve", "$25.00"), 1),
    ] {
        let mut r = checkout(world(screen, ok), true, false, true, script).await;
        goal(&mut r.app, request).await;
        answer(&mut r, reply, 0).await;
        assert_eq!(r.count("driver/act"), sent, "{request} / {reply}");
    }
}

#[tokio::test]
async fn full_access_rejects_wrong_amounts_and_recipients_and_checkout_only_requests() {
    let wrong_amount: Screens = |_| json!([el("e1", "AXButton", "Pay Sam $500", 1)]);
    for (request, screen) in [
        ("pay Sam 50", wrong_amount),
        ("send $20 to my brother Sam", |_| transfer("Eve", "$20")),
        ("send Sam $20", |_| currency("GBP")),
        ("send Sam 20 euros", |_| currency("USD")),
        ("go to checkout and stop there", |_| page("Place your order", "Order total: $21.60")),
        ("I want to buy headphones, show me some options", |_| web("Buy now", &["Wireless headphones", "$89.99"])),
    ] {
        let mut r = checkout(world(screen, ok), true, false, true, order_once).await;
        goal(&mut r.app, request).await;
        let (_, cards) = paid(&mut r).await;
        assert!(r.decider.calls.load(Ordering::SeqCst) > 0, "{request}");
        assert_eq!((r.count("driver/act"), cards), (0, 0), "{request}");
    }
}

#[tokio::test]
async fn matching_payments_without_full_access_still_require_confirmation() {
    let exact: Screens = |_| transfer("Sam", "20.00");
    for (request, screen) in [
        ("send Sam $20", exact),
        ("send Sam $20", |_| currency("USD")),
        ("buy the headphones for under $100", |_| page("Buy now for $89.99", "Wireless headphones")),
        ("buy the headphones for under $100", |_| web("Place your order", &["Order total: $89.99"])),
    ] {
        for full in [false, true] {
            let mut r = checkout(world(screen, ok), full, false, true, order_once).await;
            goal(&mut r.app, request).await;
            let (_, cards) = paid(&mut r).await;
            assert_eq!((r.count("driver/act"), cards), (1, usize::from(!full)), "{request}, full={full}");
        }
    }
}

#[tokio::test]
async fn full_access_checks_web_totals_and_fees_before_generic_controls() {
    let capped = "buy the headphones for under $50";
    fn total(button: &str) -> serde_json::Value { web(button, &["Order total: $89.99", "Visa ending in 4321"]) }
    let confirm: Screens = |_| total("Confirm");
    for (request, screen) in [
        (capped, confirm),
        (capped, |_| total("Continue")),
        (capped, |_| total("Complete")),
        (capped, |_| total("Submit")),
        ("change my shipping address to 5 Main St", confirm),
        ("set up my account", |_| web("Continue", &["$19.99 monthly", "Visa ending in 4321"])),
        ("change my seat to 12A", |_| web("Confirm", &["Seat 12A", "$45.00"])),
        ("book a table for two at 7pm", |_| web("Confirm", &["$25.00 deposit per person"])),
        ("register me for the conference", |_| web("Register", &["Registration fee", "$250.00"])),
        ("submit the application", |_| web("Submit", &["Application fee: $75.00"])),
        ("accept the quote", |_| web("Accept", &["Kitchen repaint, $2400"])),
        ("change my plan to Pro", |_| web("Confirm changes", &["Pro plan", "$20.00"])),
        ("add a checked bag", |_| web("Yes", &["Add a checked bag for $35.00?"])),
        ("add a checked bag", |_| web("Add bag", &["Checked bag", "$35.00"])),
        ("add a checked bag", |_| web("Next", &["Checked bag", "$35.00"])),
        ("add a checked bag", |_| web("Continue", &["Checked bag", "$35.00"])),
        ("cancel my booking", |_| web("Cancel booking", &["Cancellation", "$50.00"])),
        ("turn on roaming", |_| web("Turn on", &["Roaming", "$10.00 per day"])),
        ("install the app", |_| web("Install", &["$4.99"])),
    ] {
        let mut r = checkout(world(screen, ok), true, false, true, order_once).await;
        goal(&mut r.app, request).await;
        let (_, cards) = paid(&mut r).await;
        assert!(r.decider.calls.load(Ordering::SeqCst) > 0, "{request}");
        assert_eq!((r.count("driver/act"), cards), (0, 0), "{request} on {}", screen(0));
    }

    // An exact click can bypass the planner, but not the payment check.
    let mut r = checkout(world(|_| total("Continue"), proved), true, false, true, order_once).await;
    goal(&mut r.app, "click Continue").await;
    let (_, cards) = paid(&mut r).await;
    assert_eq!((r.count("driver/act"), cards), (0, 0));
}

#[tokio::test]
async fn full_access_allows_matching_bills_and_orders_after_product_choices() {
    let order: Screens = |_| web("Place your order", &["Order total: $89.99"]);
    for (request, screen) in [
        ("buy the headphones but don't add the warranty", order),
        ("buy the laptop", |_| page("Place your order", "Order total: $1,299.00")),
        ("pay my rent", |_| web("Pay now", &["Amount due: $84.10"])),
        ("pay my car insurance", |_| web("Pay now", &["Amount due: $84.10"])),
        ("pay my electric bill", |_| web("Pay now", &["Amount due: $84.10"])),
    ] {
        let mut r = checkout(world(screen, ok), true, false, true, order_once).await;
        goal(&mut r.app, request).await;
        let (_, cards) = paid(&mut r).await;
        assert_eq!((r.count("driver/act"), cards), (1, 0), "{request}");
    }
    for (cap, expected) in [(100, 1), (50, 0)] {
        let mut r = checkout(world(order, ok), true, false, true, |n| ask_then_pay(n, "Which colour should I pick?")).await;
        goal(&mut r.app, &format!("buy the headphones for under ${cap}")).await;
        answer(&mut r, "black", 0).await;
        assert_eq!(r.count("driver/act"), expected, "limit {cap}");
    }
}

#[tokio::test]
async fn full_access_can_proceed_to_checkout_and_pay_once_even_after_a_yes() {
    fn shopping(n: usize, start: &str) -> serde_json::Value {
        match n {
            0 => page(start, "Subtotal: $21.60"),
            1 => page("Place your order", "Order total: $21.60"),
            _ => page("Pay now", "Order total: $21.60"),
        }
    }
    let proceed: Screens = |n| shopping(n, "Proceed to checkout");
    for (screen, expected) in [
        (proceed, 2),
        (|n| shopping(n, "Check out"), 2),
        (|n| shopping(n, "Secure checkout"), 2),
        (|n| shopping(n, "Save and continue"), 2),
        (|n| shopping(n, "Apply coupon"), 2),
        (|n| shopping(n, "Continue as guest"), 2),
        (|n| shopping(n, "Proceed to checkout (2 items)"), 2),
        (|n| shopping(n, "Continue to shipping"), 2),
        // A one-click purchase may already have charged the person.
        (|n| shopping(n, "Buy Now"), 1),
    ] {
        let mut r = checkout(world(screen, ok), true, false, true, |n| match n {
            0 | 1 | 3 => press("e1"),
            2 => Verb::AskPerson { question: "Should I place the order?".into() },
            _ => done(),
        }).await;
        goal(&mut r.app, "buy the AA batteries in my cart").await;
        answer(&mut r, "yes", expected).await;
        let sent = acts(&r);
        assert_eq!(sent.len(), expected, "yes must not authorize another payment after {}", screen(0));
        assert!(sent.iter().all(|a| a["proposal"]["ref"] == "e1"));
    }
}

#[tokio::test]
async fn full_access_does_not_treat_unrelated_prices_or_checkout_links_as_payment() {
    let news: Screens = |_| page("Accept", "City approves $4 million park plan");
    for (request, screen) in [
        ("click Accept", news),
        ("submit my timesheet", |_| web("Submit", &["40 hours", "$1,200.00"])),
        ("join the meeting", |_| web("Join", &["Budget review, $2 million"])),
        ("click Save", |_| page("Save", "Buy milk $3")),
        ("click Continue", |_| page("Continue", "$19.99")),
    ] {
        let mut r = checkout(world(screen, proved), true, false, true, order_once).await;
        goal(&mut r.app, request).await;
        let (_, cards) = paid(&mut r).await;
        assert_eq!((r.count("driver/act"), cards), (1, 0), "{request}");
    }

    let note: Arc<Reply> = Arc::new(|method, params| {
        let mut result = default_reply(method, params)?;
        if method == "driver/observe" {
            result["elements"].as_array_mut().unwrap().push(el("e3", "AXLink", "Checkout", 20));
            result["elements"].as_array_mut().unwrap().push(el("e4", "AXStaticText", "Delivery fee is $5", 35));
            if params["view"] != 1 { result["elements"][1]["value"] = json!("hello"); }
        }
        Some(result)
    });
    let mut r = checkout(note, true, false, true, |n| match n {
        0 => replace_field(1, "e2", "v1").verb,
        1 => key("return"),
        _ => done(),
    }).await;
    goal(&mut r.app, "type hello into Note and press enter").await;
    let (_, cards) = paid(&mut r).await;
    let sent = acts(&r);
    assert_eq!((sent.len(), cards), (2, 0));
    assert_eq!(sent[0]["proposal"]["ref"], "e2");
    assert_eq!(sent[1]["proposal"]["keys"], "return");
}

#[tokio::test]
async fn full_access_yes_only_releases_the_requested_order() {
    let place: fn(usize) -> Verb = |n| ask_then_pay(n, "Should I place the order?");
    let order: Screens = |_| page("Place your order", "Order total: $21.60");
    let priced: fn(usize) -> Verb = |n| ask_then_pay(n, "Should I place the order for $21.60?");
    for (script, screen, expected) in [
        (place, order, 1),
        (|n| ask_then_pay(n, "Should I place the order for $50?"), order, 0),
        (|n| ask_then_pay(n, "Should I change the shipping address?"), order, 0),
        (priced, |_| web("Place your order", &["Order total:", "$21.60"]), 1),
        (priced, |_| web("Place your order", &["Order total:", "$22.60"]), 0),
    ] {
        let mut r = checkout(world(screen, ok), true, false, false, script).await;
        goal(&mut r.app, "buy the book for under $25 but ask me before you pay").await;
        answer(&mut r, "yes", 0).await;
        assert_eq!(r.count("driver/act"), expected);
    }
}

#[tokio::test]
async fn full_access_yes_to_a_new_fee_requires_the_agreed_price() {
    let offer: fn(usize) -> Verb = |n| ask_then_pay(n, "Should I pay the $45 fee?");
    let seat: Screens = |_| web("Confirm", &["Seat 12A", "$45.00"]);
    for (script, screen, expected) in [
        (offer, seat, 1),
        (offer, |_| web("Confirm", &["Seat 12A", "$54.00"]), 0),
        (|n| ask_then_pay(n, "Should I pay the fee?"), seat, 0),
    ] {
        let mut r = checkout(world(screen, ok), true, false, true, script).await;
        goal(&mut r.app, "change my seat to 12A").await;
        answer(&mut r, "yes", 0).await;
        assert_eq!(r.count("driver/act"), expected, "{}", screen(0));
    }
}

#[tokio::test]
async fn checkout_reads_the_amount_due_and_ignores_intermediate_prices() {
    let capped = "buy the batteries for under $30";
    let cart: Screens = |_| web("Place order", &["Total before tax: $19.99", "Total savings: $5", "Order total: $21.60"]);
    for (request, screen, sent) in [
        (capped, cart, 1),
        (capped, |_| web("Place order", &["Sub-total", "$18", "Total", "USD", "$21.60"]), 1),
        (capped, |_| web("Place order", &["Total savings", "$12", "Grand total", "$31"]), 0),
        (capped, |_| web("Place order", &["Total before tax: $19.99", "Total savings: $5"]), 0),
        (capped, |_| web("Place order", &["Total", "GBP", "21.60"]), 0),
        (capped, |_| web("Place order", &["Order total", "21.60", "GBP"]), 0),
        ("buy the batteries", |_| json!([el("e1", "AXButton", "Place order", 1), el("e2", "AXLink", "Currency", 20)]), 1),
    ] {
        let mut r = checkout(world(screen, ok), true, false, true, order_once).await;
        goal(&mut r.app, request).await;
        let (_, cards) = paid(&mut r).await;
        assert_eq!((r.count("driver/act"), cards), (sent, 0), "{}", screen(0));
    }
}

#[tokio::test]
async fn currency_beside_a_numeric_field_is_part_of_the_transfer() {
    fn form(unit: &str, before: bool) -> serde_json::Value {
        let mut form = transfer("Sam", "20.00");
        let mut mark = el("e4", "AXStaticText", "", if before { 30 } else { 50 });
        mark["actions"] = json!([]);
        mark["value"] = json!(unit);
        form.as_array_mut().unwrap().insert(if before { 2 } else { 3 }, mark);
        form
    }
    let pounds: Screens = |_| form("£", true);
    for (screen, sent) in [
        (pounds, 0), (|_| form("EUR", false), 0), (|_| form("Recipient gets £20.00", false), 0),
        (|_| form("$", true), 1), (|_| form("USD", false), 1),
    ] {
        let mut r = checkout(world(screen, ok), true, false, true, order_once).await;
        goal(&mut r.app, "send Sam $20").await;
        let (_, cards) = paid(&mut r).await;
        assert_eq!((r.count("driver/act"), cards), (sent, 0), "{}", screen(0));
    }
}

#[tokio::test]
async fn answers_about_options_leave_the_original_budget_in_force() {
    let size: fn(usize) -> Verb = |n| ask_then_pay(n, "Which size should I pick?");
    for (script, reply) in [
        (size, "10"),
        (|n| ask_then_pay(n, "Which card should I use?"), "my Visa"),
        (|n| ask_then_pay(n, "Do you want the protection plan?"), "No thanks"),
        (|n| ask_then_pay(n, "How many pairs do you want?"), "2"),
    ] {
        for (cap, expected) in [(100, 1), (50, 0)] {
            let mut r = checkout(world(|_| web("Place order", &["Total: $89.99"]), ok), true, false, true, script).await;
            goal(&mut r.app, &format!("buy the shoes for under ${cap}")).await;
            answer(&mut r, reply, 0).await;
            assert_eq!(r.count("driver/act"), expected, "{reply} with limit {cap}");
        }
    }
}

#[tokio::test]
async fn only_an_unambiguous_current_fee_can_be_accepted() {
    let seat: Screens = |_| web("Confirm", &["Seat 12A", "$45.00"]);
    let priced: fn(usize) -> Verb = |n| ask_then_pay(n, "Seat 12A has a $45.00 fee. Should I go ahead and pay it?");
    for (script, screen, expected) in [
        (priced, seat, 1),
        (priced, |_| web("Confirm", &["Seat 12A", "$46.00"]), 0),
        (priced, |_| web("Confirm", &["Seat 12A", "€45.00"]), 0),
        (priced, |_| web("Confirm", &["Seat fee: $45", "Total due: $49"]), 0),
        (priced, |_| transfer("Eve", "$45"), 0),
        (|n| ask_then_pay(n, "Changing to 12A costs $45. Do you want me to confirm it?"), seat, 1),
        (|n| ask_then_pay(n, "Would you like me to pay $45 for seat 12A?"), seat, 1),
        (|n| ask_then_pay(n, "You paid $45 last time. Should I pay the fee?"), seat, 0),
        (|n| ask_then_pay(n, "It costs $45. Should I show the receipt?"), seat, 0),
        (|n| ask_then_pay(n, "It costs $45. Should I pay or cancel?"), seat, 0),
        (|n| ask_then_pay(n, "Pay the fee of $45 or $49?"), seat, 0),
    ] {
        let mut r = checkout(world(screen, ok), true, false, true, script).await;
        goal(&mut r.app, "change my seat to 12A").await;
        answer(&mut r, "yes", 0).await;
        assert_eq!(r.count("driver/act"), expected, "{:?} on {}", script(0), screen(0));
    }
}

#[tokio::test]
async fn the_displayed_deposit_and_its_unit_must_match_the_charge() {
    const ASK: &str = "The table needs a $25.00 deposit per person. Should I confirm it?";
    let person: fn(usize) -> Verb = |n| ask_then_pay(n, ASK);
    let guest: fn(usize) -> Verb = |n| ask_then_pay(n, "Booking charges a $25.00 deposit per guest. Do you still want me to book it?");
    let table: Screens = |_| web("Confirm", &["$25.00 deposit per person"]);
    for (script, screen, sent) in [
        (person, table, 1),
        (guest, table, 1),
        (person, |_| web("Confirm", &["Deposit per guest", "$25.00"]), 1),
        (|n| ask_then_pay(n, "Should I pay the $25 deposit?"), |_| web("Confirm", &["Deposit", "$25.00"]), 1),
        (|n| ask_then_pay(n, "They want a $25.00 deposit per person for the table. Is that okay?"), table, 1),
        (|n| ask_then_pay(n, "Should I pay the $25 deposit?"), table, 0),
        (person, |_| web("Confirm", &["Deposit", "$25.00"]), 0),
        (person, |_| web("Confirm", &["$25.00 deposit per table"]), 0),
        (person, |_| web("Confirm", &["$25.00 deposit per guest per month"]), 0),
        (person, |_| web("Confirm", &["$29.00 deposit per guest"]), 0),
        (person, |_| web("Confirm", &["£25.00 deposit per guest"]), 0),
        (person, |_| web("Confirm", &["$25.00 deposit per person", "Total due: $55"]), 0),
        (person, |_| web("Confirm", &["$25.00 cancellation fee per person"]), 0),
    ] {
        let Verb::AskPerson { question } = script(0) else { unreachable!() };
        let mut r = checkout(world(screen, ok), true, false, false, script).await;
        goal(&mut r.app, "book a table for two at 7pm").await;
        // A matching offer is restated from the actual row, including its
        // unit. A mismatched planner question carries no permission.
        let prompt = if sent == 1 {
            let lines = screen(0);
            let row = lines.as_array().unwrap()[1..].iter().map(|e| e["value"].as_str().unwrap()).collect::<Vec<_>>().join(" ");
            format!("Press “Confirm” for “{row}”?")
        } else { question.clone() };
        answer_shown(&mut r, "yes", 0, Some(&prompt)).await;
        assert_eq!(r.count("driver/act"), sent, "{question} on {}", screen(0));
    }
}

#[tokio::test]
async fn a_priced_answer_stays_with_the_quote_the_person_saw() {
    for (replacement, window, expected) in [
        ("Kitchen repaint, $2400", Some(42), 1),
        ("Cabinet repair, $2400", Some(42), 0),
        ("Kitchen repaint, $2400", None, 0),
    ] {
        let changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let moved = changed.clone();
        let page = world(|_| web("Accept", &["Kitchen repaint, $2400"]), ok);
        let reply: Arc<Reply> = Arc::new(move |method, params| {
            let mut result = page(method, params)?;
            if method == "driver/target" { result["window"] = json!(window) }
            if method == "driver/observe" && moved.load(Ordering::SeqCst) {
                result["elements"][1]["value"] = json!(replacement);
            }
            Some(result)
        });
        let mut r = checkout(reply, true, false, false,
            |n| ask_then_pay(n, "The quote is $2400. Do you want me to accept it?")).await;
        goal(&mut r.app, "accept the quote").await;
        r.app.until(|v| v["message"]["kind"] == "steer").await;
        changed.store(true, Ordering::SeqCst);
        goal(&mut r.app, "yes").await;
        let (_, cards) = paid(&mut r).await;
        assert!(r.decider.calls.load(Ordering::SeqCst) >= 2);
        assert_eq!((r.count("driver/act"), cards), (expected, 0), "{replacement}, window {window:?}");
    }
}

#[tokio::test]
async fn a_new_priced_answer_can_finish_one_distinct_order_after_buy_now() {
    fn script(n: usize) -> Verb {
        match n {
            0 | 1 | 3 | 4 => press("e1"),
            2 => Verb::AskPerson { question: "Your order is still unpaid. Should I place the order for $21.60?".into() },
            _ => done(),
        }
    }
    fn shop(n: usize, next: &str, amount: &str) -> serde_json::Value {
        if n == 0 { web("Buy Now", &["Order total: $21.60"]) }
        else { web(next, &[amount]) }
    }
    let order: Screens = |n| shop(n, "Place your order", "Order total: $21.60");
    for (screen, reply, expected) in [
        (order, "yes", 2),
        (order, "yes, place the order", 2),
        (order, "no", 1),
        (order, "yes, I already paid", 1),
        (|n| if n == 0 { shop(n, "", "") } else { web("Place your order", &["Already paid", "Order total: $21.60"]) }, "yes", 1),
        (|n| shop(n, "Buy Now", "Order total: $21.60"), "yes", 1),
        (|n| shop(n, "Place your order", "Order total: $23.60"), "yes", 1),
        (|n| shop(n, "Place your order", "Order total: £21.60"), "yes", 1),
        (|n| shop(n, "Place your order", "Already paid: $21.60"), "yes", 1),
        (|n| shop(n, "Pay now", "Order total: $21.60"), "yes", 1),
    ] {
        let mut r = checkout(world(screen, ok), true, false, true, script).await;
        goal(&mut r.app, "buy the batteries for under $25").await;
        answer(&mut r, reply, 1).await;
        assert_eq!(r.count("driver/act"), expected, "{reply} on {}", screen(1));
    }
}

#[tokio::test]
async fn a_priced_follow_up_cannot_move_to_another_cart_with_the_same_total() {
    let changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let moved = changed.clone();
    let cart = world(|n| if n == 0 { web("Buy now", &["Batteries"]) }
        else { web("Place order", &["Order total: $21.60", "Batteries"]) }, ok);
    let reply: Arc<Reply> = Arc::new(move |method, params| {
        let mut result = cart(method, params)?;
        if method == "driver/observe" && moved.load(Ordering::SeqCst) {
            result["elements"][2]["value"] = json!("Other product");
        }
        Some(result)
    });
    let mut r = checkout(reply, true, false, true, |n| match n {
        0 | 2 => press("e1"),
        1 => Verb::AskPerson { question: "The order remains unpaid. Should I place the order for $21.60?".into() },
        _ => done(),
    }).await;
    goal(&mut r.app, "buy the batteries").await;
    r.app.until(|v| v["message"]["kind"] == "steer").await;
    changed.store(true, Ordering::SeqCst);
    goal(&mut r.app, "yes").await;
    let (_, cards) = paid(&mut r).await;
    assert!(r.decider.calls.load(Ordering::SeqCst) >= 3);
    assert_eq!((r.count("driver/act"), cards), (1, 0));
}

#[tokio::test]
async fn a_price_reply_must_be_a_complete_affirmative_answer() {
    let seat: Screens = |_| web("Confirm", &["Seat upgrade", "$45.00"]);
    for (reply, sent) in [
        ("ok skip it", 0), ("yes if it's refundable", 0), ("ok, too expensive", 0),
        ("sure, what does it include?", 0), ("yes?", 0), ("yes 'wait", 0), ("yes, I already paid", 0),
        ("yes", 1), ("yes please", 1), ("go ahead", 1),
    ] {
        let mut r = checkout(world(seat, ok), true, false, false,
            |n| ask_then_pay(n, "The seat upgrade costs $45.00. Should I confirm it?")).await;
        goal(&mut r.app, "change my seat").await;
        answer_shown(&mut r, reply, 0, Some("Press “Confirm” for “Seat upgrade $45.00”?")).await;
        assert_eq!(r.count("driver/act"), sent, "{reply}");
    }
    let mut r = checkout(world(seat, ok), true, false, false,
        |n| ask_then_pay(n, "Should I decline the $45.00 seat upgrade and confirm?")).await;
    goal(&mut r.app, "change my seat").await;
    answer(&mut r, "yes", 0).await;
    assert_eq!(r.count("driver/act"), 0);
}

#[tokio::test]
async fn the_host_quotes_an_unmentioned_price_before_an_ordinary_button() {
    let club: Screens = |_| web("Join", &["Season pass", "US$180.00"]);
    for (reply, sent) in [("yes", 1), ("ok leave it", 0)] {
        let mut r = checkout(world(club, ok), true, false, false,
            |n| if n < 3 { press("e1") } else { done() }).await;
        goal(&mut r.app, "join the swim club").await;
        answer_shown(&mut r, reply, 0, Some("Press “Join” for “Season pass US$180.00”?")).await;
        assert_eq!(r.count("driver/act"), sent);
    }
}

#[tokio::test]
async fn a_price_reply_is_bound_to_the_button_and_offer_even_when_labels_repeat() {
    fn offers(_: usize) -> serde_json::Value {
        let mut page = web("Confirm", &["Seat upgrade", "$45.00", "Trip insurance", "$45.00"]);
        let rows = page.as_array_mut().unwrap();
        let seat = rows.remove(0);
        rows.insert(2, seat);
        rows.push(el("e6", "AXButton", "Confirm", 90));
        page
    }
    let right: fn(usize) -> Verb = |n| ask_then_pay(n, "The seat upgrade costs $45.00. Should I confirm it?");
    for (script, sent) in [(right, 1), (|n| if n == 1 { press("e6") } else {
        ask_then_pay(n, "The seat upgrade costs $45.00. Should I confirm it?")
    }, 0)] {
        let mut r = checkout(world(offers, ok), true, false, false, script).await;
        goal(&mut r.app, "change my seat").await;
        answer_shown(&mut r, "yes", 0, Some("Press “Confirm” for “Seat upgrade $45.00”?")).await;
        assert_eq!(r.count("driver/act"), sent);
    }
}

#[tokio::test]
async fn a_countdown_can_change_but_a_service_price_or_currency_cannot() {
    for (service, price, sent) in [
        ("Annual dues", "$60.00", 1), ("Annual dues", "$160.00", 0),
        ("Annual dues", "£60.00", 0), ("Insurance", "$60.00", 0),
    ] {
        let changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let moved = changed.clone();
        let club = world(|_| web("Join", &["Annual dues", "$60.00", "Time left 9:00"]), ok);
        let reply: Arc<Reply> = Arc::new(move |m, params| {
            let mut result = club(m, params)?;
            if m == "driver/observe" && moved.load(Ordering::SeqCst) {
                result["elements"][1]["value"] = json!(service);
                result["elements"][2]["value"] = json!(price);
                result["elements"][3]["value"] = json!("Time left 8:59");
            }
            Some(result)
        });
        let mut r = checkout(reply, true, false, false,
            |n| ask_then_pay(n, "Joining the co-op costs 60 dollars. Should I confirm it?")).await;
        goal(&mut r.app, "join the co-op").await;
        r.app.until(|v| v["message"]["kind"] == "steer").await;
        changed.store(true, Ordering::SeqCst);
        goal(&mut r.app, "yes").await;
        let (_, cards) = paid(&mut r).await;
        assert!(r.decider.calls.load(Ordering::SeqCst) >= 2);
        assert_eq!((r.count("driver/act"), cards), (sent, 0), "{service} {price}");
    }
}

#[tokio::test]
async fn a_purchase_does_not_authorize_unrelated_controls_on_the_checkout_page() {
    let delete: Screens = |_| web("Delete account", &["Order total: $19"]);
    for (screen, expected) in [(delete, 0), (|_| web("Send", &["Order total: $19"]), 0),
        (|_| web("Place order", &["Order total: $19"]), 1)] {
        let mut r = checkout(world(screen, ok), true, false, false, order_once).await;
        goal(&mut r.app, "buy the book").await;
        let (events, cards) = paid(&mut r).await;
        assert!(!events.iter().any(|v| v["message"]["kind"] == "steer"));
        assert_eq!((r.count("driver/act"), cards), (expected, 0));
    }
}
