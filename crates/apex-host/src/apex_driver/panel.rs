//! One display acknowledgement after a manual cue. Owned by one session.
use tokio::sync::oneshot;

#[derive(Default)]
pub(super) struct Panel {
    layout: u64,
    pending: Option<Pending>,
}

struct Pending {
    id: String,
    generation: u64,
    intent: u64,
    reply: oneshot::Sender<u64>,
}

impl Panel {
    pub(super) fn changed(&mut self) { self.layout = self.layout.wrapping_add(1); }
    pub(super) fn current(&self, layout: u64) -> bool { self.layout == layout }
    pub(super) fn cancel(&mut self) { self.pending = None; }

    pub(super) fn begin(&mut self, id: &str, generation: u64, intent: u64) -> oneshot::Receiver<u64> {
        let (reply, result) = oneshot::channel();
        self.pending = Some(Pending { id: id.to_owned(), generation, intent, reply });
        result
    }

    pub(super) fn accept(&mut self, id: &str, generation: u64, intent: u64) {
        if self.pending.as_ref().is_some_and(|pending| {
            pending.id == id && pending.generation == generation && pending.intent == intent
        }) {
            if let Some(pending) = self.pending.take() { let _ = pending.reply.send(self.layout); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_single_live_request_can_confirm_the_current_layout() {
        let mut panel = Panel::default();
        let mut first = panel.begin("first", 5, 7);
        panel.accept("other", 5, 7);
        panel.accept("first", 4, 7);
        panel.accept("first", 5, 6);
        assert!(matches!(first.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
        panel.changed();
        panel.accept("first", 5, 7);
        let layout = first.try_recv().unwrap();
        assert!(panel.current(layout));
        panel.changed();
        panel.changed();
        assert!(!panel.current(layout));
        let mut next = panel.begin("second", 6, 8);
        panel.accept("first", 5, 7);
        panel.cancel();
        panel.accept("second", 6, 8);
        assert!(matches!(next.try_recv(), Err(oneshot::error::TryRecvError::Closed)));
    }
}
