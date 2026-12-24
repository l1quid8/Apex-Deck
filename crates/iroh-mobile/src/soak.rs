//! The phone memory test's stand-in for a host (tests/phone-memory). Only in a
//! library built with the `soak` feature, which no app build turns on.
//!
//! `connect("soak:<bytes>:<lines per second>:<seconds>")` makes an ordinary
//! handle whose lines are made here instead of read from the network. From
//! `Slot::push` on they take the same path as a real host's.
use crate::{close, Bridge};
use serde_json::json;
use std::{sync::Arc, time::Duration};

const TICK: Duration = Duration::from_millis(20);

pub(crate) fn start(bridge: &Bridge, plan: &str) -> Result<u64, String> {
    let parts: Vec<u64> = plan.split(':').map(|p| p.parse().map_err(|_| "soak:<bytes>:<lines per second>:<seconds>".to_string())).collect::<Result<_, _>>()?;
    let [bytes, rate, seconds] = parts[..] else { return Err("soak:<bytes>:<lines per second>:<seconds>".into()) };
    let (slot, _out) = bridge.allocate(true)?;
    let handle = slot.handle;
    let inner = Arc::clone(&bridge.0);
    let work = Arc::clone(&slot);
    bridge.run(slot, async move {
        work.push(&inner, json!({ "type": "opened", "handle": handle }));
        // Text that needs escaping, as a real line of JSON does.
        let filler = "\"text\": \"soak\", ".repeat(bytes as usize / 16);
        let mut tick = tokio::time::interval(TICK);
        let mut sent = 0u64;
        for ticks in 1..=seconds * 1000 / TICK.as_millis() as u64 {
            tick.tick().await;
            while sent < ticks * rate * TICK.as_millis() as u64 / 1000 {
                work.push(&inner, json!({ "type": "line", "handle": handle, "line": format!("{sent} {filler}") }));
                sent += 1;
            }
        }
        (close::CLOSED, format!("sent {sent}"))
    });
    Ok(handle)
}
