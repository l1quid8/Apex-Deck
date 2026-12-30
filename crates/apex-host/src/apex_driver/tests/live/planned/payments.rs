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

/// Wait for the actual question and for the planner to attempt the next step
/// after the reply. A missing proposal mustn't pass a refusal test.
async fn answer(r: &mut Rig, text: &str, prior_acts: usize) {
    let seen = r.app.until(|v| is_confirm(v) || v["message"]["kind"] == "steer").await;
    assert!(!seen.iter().any(is_confirm), "{seen:?}");
    assert_eq!(r.count("driver/act"), prior_acts, "{text}");
    let before = r.decider.calls.load(Ordering::SeqCst);
    goal(&mut r.app, text).await;
    let (_, cards) = paid(r).await;
    assert_eq!(cards, 0, "{text}");
    assert!(r.decider.calls.load(Ordering::SeqCst) > before, "{text}");
}

#[tokio::test]
async fn full_access_checks_the_answer_and_corrections_against_the_transfer() {
    fn ask_then_pay(n: usize, question: &str) -> Verb {
        match n {
            0 => Verb::AskPerson { question: question.into() },
            1 => press("e1"),
            _ => done(),
        }
    }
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
        ("go to checkout and stop there", |_| page("Place your order", "Order total: $21.60")),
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
        ("buy the headphones for under $100", |_| page("Buy now for $89.99", "Wireless headphones")),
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
async fn full_access_can_proceed_to_checkout_and_pay_once_even_after_a_yes() {
    fn shopping(n: usize) -> serde_json::Value {
        match n {
            0 => page("Proceed to checkout", "Subtotal: $21.60"),
            1 => page("Place your order", "Order total: $21.60"),
            _ => page("Pay now", "Order total: $21.60"),
        }
    }
    let mut r = checkout(world(shopping, ok), true, false, true, |n| match n {
        0 | 1 | 3 => press("e1"),
        2 => Verb::AskPerson { question: "Should I place the order?".into() },
        _ => done(),
    }).await;
    goal(&mut r.app, "buy the AA batteries in my cart").await;
    answer(&mut r, "yes", 2).await;
    let sent = acts(&r);
    assert_eq!(sent.len(), 2, "yes must not authorize another payment");
    assert!(sent.iter().all(|a| a["proposal"]["ref"] == "e1"));
}

#[tokio::test]
async fn full_access_does_not_treat_unrelated_prices_or_checkout_links_as_payment() {
    let news: Screens = |_| page("Accept", "City approves $4 million park plan");
    for (request, screen) in [
        ("click Accept", news),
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
    fn offer(n: usize, question: &str) -> Verb {
        match n {
            0 => Verb::AskPerson { question: question.into() },
            1 => press("e1"),
            _ => done(),
        }
    }
    let place: fn(usize) -> Verb = |n| offer(n, "Should I place the order?");
    for (script, expected) in [
        (place, 1),
        (|n| offer(n, "Should I place the order for $50?"), 0),
        (|n| offer(n, "Should I change the shipping address?"), 0),
    ] {
        let screen: Screens = |_| page("Place your order", "Order total: $21.60");
        let mut r = checkout(world(screen, ok), true, false, false, script).await;
        goal(&mut r.app, "buy the book for under $25 but ask me before you pay").await;
        answer(&mut r, "yes", 0).await;
        assert_eq!(r.count("driver/act"), expected);
    }
}
