//! One native check on one dedicated connection. There is no listener, Deck
//! command, or projection-to-gesture adapter here. An exchange ending cleanly
//! (including a refusal) is never evidence of membership. Consult the journal.
use super::{Channel, Connection, Frame, WAIT};
use crate::devices::now_ms;
use apex_provenance::{
    alfred_membership::{
        installed::{ComputerService, Desktop, Presentation},
        roster::{
            enrollment::{Action, Enrollment, Installation, Prompt, Store},
            Computer, Roots, Site,
        },
    },
    Journal,
};
use futures::StreamExt;
use iroh::endpoint::ConnectionError;
use std::{
    future::{poll_fn, Future},
    task::Poll,
    time::Duration,
};
use tokio::{
    sync::Mutex,
    time::{timeout, timeout_at, Instant},
};

const CHECK_MS: u64 = 10 * 60 * 1000;
const DONE: u32 = 1;
const ABORT: u32 = 2;
const UNEXPECTED: &str = "Unexpected step in Alfred enrollment";

/// Locally pinned identities only. The computer keeps the signing key inside
/// the service. In particular it cannot use the phone installation path.
pub enum Native<'a> {
    Phone {
        local: Installation<'a>,
        device: Computer,
    },
    Computer {
        service: &'a ComputerService,
        roots: Roots,
    },
}

/// A trusted native callback returns the exact view it presented with the
/// button press. This type has no wire representation.
pub struct Gesture {
    pub displayed: Prompt,
    pub action: Action,
}

impl<'a> Native<'a> {
    async fn open<F>(
        self,
        connection: Connection,
        store: &'a Mutex<Store<F>>,
        recovery: bool,
    ) -> Result<Session<'a, F>, String> {
        let (phone, peer) = match &self {
            Self::Phone { local, device } if local.site == Site::Phone => (true, device.endpoint),
            Self::Phone { .. } => return Err("Expected a native Alfred phone".into()),
            Self::Computer { roots, .. } => (false, roots.phone_endpoint),
        };
        // QUIC exposes a stream to the other end only after the first write.
        // The phone sends Start, but the computer leads durable redelivery.
        let channel = Channel::open(connection, peer, phone != recovery).await?;
        let binding = channel.binding()?;
        let enrollment = match self {
            Self::Phone { local, device } => {
                Enrollment::connect(local, device, channel.peer(), binding)?
            }
            Self::Computer { service, roots } => service.connect(roots, channel.peer(), binding)?,
        };
        Ok(Session {
            channel,
            enrollment,
            phone,
            store,
        })
    }

    /// Start only after an explicit native request. Dropping a callback future
    /// must dismiss its prompt. Never feed renderer or transport events to it.
    pub async fn check<F, G, A>(
        self,
        connection: Connection,
        store: &'a Mutex<Store<F>>,
        gesture: G,
    ) -> Result<(), String>
    where
        F: FnMut(&mut Journal) -> Result<(), String>,
        G: FnMut(Prompt) -> A,
        A: Future<Output = Result<Gesture, String>>,
    {
        if !matches!(self, Self::Phone { .. }) {
            return Err("Computer confirmations require the installed app".into());
        }
        self.open(connection, store, false)
            .await?
            .check(None, gesture)
            .await
    }

    /// Run inside the service owning the computer signer and authoritative
    /// store. The app can only answer the service's current presentation.
    /// No IPC request can create a session or supply trust or transport pins.
    pub async fn check_desktop<F>(
        self,
        connection: Connection,
        store: &'a Mutex<Store<F>>,
        desktop: &Desktop,
        authority: [u8; 32],
    ) -> Result<(), String>
    where
        F: FnMut(&mut Journal) -> Result<(), String>,
    {
        if !matches!(self, Self::Computer { .. }) {
            return Err("Expected the installed computer service".into());
        }
        self.open(connection, store, false)
            .await?
            .check(Some((desktop, authority)), |_| std::future::pending())
            .await
    }

    /// Reconnect on both sides with the original public pins. One call
    /// reconciles one pending exchange. A withdrawal that raced a committed
    /// join can leave a separate removal to deliver on the next connection.
    pub async fn recover<F>(
        self,
        connection: Connection,
        store: &'a Mutex<Store<F>>,
    ) -> Result<(), String>
    where
        F: FnMut(&mut Journal) -> Result<(), String>,
    {
        self.open(connection, store, true).await?.recover().await
    }
}

// Private and consumed by check/recover. No caller can pair an old controller
// with a replacement stream, or continue after any failed save, read or write.
struct Session<'a, F> {
    channel: Channel,
    enrollment: Enrollment<'a>,
    phone: bool,
    store: &'a Mutex<Store<F>>,
}

impl<F> Drop for Session<'_, F> {
    fn drop(&mut self) {
        if self.channel.connection.close_reason().is_none() {
            self.channel.connection.close(ABORT.into(), b"");
        }
    }
}

impl<F: FnMut(&mut Journal) -> Result<(), String>> Session<'_, F> {
    // Hold the store only through a single synchronous controller operation.
    // Local Off must remain possible during all network and human waits.
    async fn local<T>(
        &mut self,
        perform: impl FnOnce(&mut Enrollment<'_>, &mut Store<F>, u64) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut store = tokio::select! {
            biased;
            _ = self.channel.connection.closed() => return Err("Alfred enrollment disconnected".into()),
            lock = timeout(WAIT, self.store.lock()) => lock.map_err(|_| "Alfred enrollment store is busy")?,
        };
        self.channel.ensure_open()?;
        let now = now_ms();
        if now == 0 {
            return Err("Alfred enrollment clock unavailable".into());
        }
        perform(&mut self.enrollment, &mut store, now)
    }

    async fn receive(&mut self, frame: Frame) -> Result<Option<Frame>, String> {
        self.local(|e, s, now| e.receive(s, frame, now)).await
    }

    async fn check<G, A>(
        mut self,
        desktop: Option<(&Desktop, [u8; 32])>,
        mut gesture: G,
    ) -> Result<(), String>
    where
        G: FnMut(Prompt) -> A,
        A: Future<Output = Result<Gesture, String>>,
    {
        let start = if self.phone {
            self.local(|e, s, now| e.start(s, now)).await?
        } else {
            self.channel.receive().await?
        };
        let Frame::Start { issued, .. } = &start else {
            return Err(UNEXPECTED.into());
        };
        let age = now_ms()
            .checked_sub(*issued)
            .filter(|age| *age < CHECK_MS)
            .ok_or("Expired Alfred enrollment")?;
        // One monotonic deadline from the original start, shared by both
        // prompts. The controller also checks local wall time on each edit.
        let deadline = Instant::now() + Duration::from_millis(CHECK_MS - age);
        let first = if self.phone {
            start
        } else {
            self.receive(start).await?.ok_or(UNEXPECTED)?
        };
        self.channel.send(first).await?;
        for step in 0..2 {
            let frame = self.channel.receive().await?;
            if !matches!(
                (self.phone, step, &frame),
                (true, 0, Frame::Offer { .. })
                    | (false, 0, Frame::Lock(_))
                    | (_, 1, Frame::Reveal(_))
            ) {
                return Err(UNEXPECTED.into());
            }
            if let Some(reply) = self.receive(frame).await? {
                self.channel.send(reply).await?;
            }
        }

        // Choose -> Waiting on the phone. ShowNumber -> Confirm on the
        // computer. Every transition replaces the previous native callback.
        let connection = self.channel.connection.clone();
        let mut prepared = None;
        for _ in 0..2 {
            let (prompt, mut presented) = match prepared.take() {
                Some(next) => next,
                None => self.local(|e, s, now| question(e, s, now, desktop)).await?,
            };
            let next = timeout_at(deadline, async {
                let peer = receive_during_prompt(&mut self.channel);
                let local = async {
                    let displayed = prompt.clone();
                    match &mut presented {
                        Some((receive, _lease)) => {
                            let action = receive.await.map_err(|_| "Alfred prompt dismissed")?;
                            Ok(Gesture { displayed, action })
                        }
                        None => gesture(displayed).await,
                    }
                };
                // Prefer a queued refusal when both futures are ready. Waiting
                // and ShowNumber only allow Cancel and Later, respectively.
                if matches!(prompt, Prompt::Waiting { .. } | Prompt::ShowNumber { .. }) {
                    tokio::select! {
                        biased;
                        _ = connection.closed() => Err("Alfred enrollment disconnected".to_owned()),
                        answer = local => answer.map(Answer::Local),
                        frame = peer => frame.map(Answer::Peer),
                    }
                } else {
                    tokio::select! {
                        biased;
                        _ = connection.closed() => Err("Alfred enrollment disconnected".to_owned()),
                        frame = peer => frame.map(Answer::Peer),
                        answer = local => answer.map(Answer::Local),
                    }
                }
            })
            .await
            .map_err(|_| "Alfred enrollment prompt expired")??;
            match next {
                Answer::Local(answer) => {
                    if answer.displayed != prompt || !prompt.allows(&answer.action) {
                        return Err("Stale or invalid Alfred gesture".into());
                    }
                    let reply = self
                        .local(|e, s, now| {
                            if Instant::now() >= deadline
                                || e.prompt(s, now)?.as_ref() != Some(&prompt)
                            {
                                return Err("Alfred enrollment prompt changed".into());
                            }
                            e.decide(s, prompt.attempt_id(), answer.action, now)
                        })
                        .await?;
                    if matches!(reply, Frame::Selection(_)) {
                        self.channel.send(reply).await?;
                    } else {
                        return self.deliver(reply, false).await;
                    }
                }
                Answer::Peer(frame) => {
                    if !matches!(
                        (&prompt, &frame),
                        (_, Frame::Cancel { .. })
                            | (Prompt::ShowNumber { .. }, Frame::Selection(_))
                            | (Prompt::Waiting { .. }, Frame::Join(_))
                    ) {
                        return Err(UNEXPECTED.into());
                    }
                    if !matches!(frame, Frame::Selection(_)) {
                        let reply = self.receive(frame).await?;
                        return self.answer(reply, false).await;
                    }
                    // A local Later can arrive after select! while the phone
                    // selection waits on the store. Honor it before replacing
                    // the number with Confirm under the same journal lock.
                    let cancelled = self
                        .local(|e, s, now| {
                            if let Some((receive, _)) = &mut presented {
                                match receive.try_recv() {
                                    Ok(Action::Later) => {
                                        return e
                                            .decide(s, prompt.attempt_id(), Action::Later, now)
                                            .map(Some)
                                    }
                                    Err(tokio::sync::oneshot::error::TryRecvError::Empty) => (),
                                    _ => return Err("Alfred prompt dismissed".into()),
                                }
                            }
                            e.receive(s, frame, now)?;
                            prepared = Some(question(e, s, now, desktop)?);
                            Ok(None)
                        })
                        .await?;
                    if let Some(frame) = cancelled {
                        return self.deliver(frame, false).await;
                    }
                }
            }
        }
        Err(UNEXPECTED.into())
    }

    async fn recover(mut self) -> Result<(), String> {
        let saved = self.local(|e, s, now| e.recover(s, now)).await?;
        if !self.phone {
            return self
                .deliver(saved.ok_or("No pending Alfred delivery")?, false)
                .await;
        }
        // The computer's durable record determines what needs a reply. The
        // phone controller rechecks its saved selection (including cancellation)
        // against that exact join, or returns the already committed revision.
        let frame = self.channel.receive().await?;
        if !matches!(
            frame,
            Frame::Join(_) | Frame::Cancel { .. } | Frame::Withdraw(_) | Frame::Remove(_)
        ) {
            return Err(UNEXPECTED.into());
        }
        let removal = matches!(frame, Frame::Remove(_));
        let reply = self.receive(frame).await?;
        self.answer(reply, removal).await
    }

    async fn answer(&mut self, reply: Option<Frame>, removal: bool) -> Result<(), String> {
        match reply {
            Some(frame) => self.deliver(frame, removal).await,
            None => self.done(),
        }
    }

    fn done(&self) -> Result<(), String> {
        // The final reader closes *after* persisting. The sender must not
        // drop the QUIC connection while its last write is still buffered.
        self.channel.ensure_open()?;
        self.channel.connection.close(DONE.into(), b"");
        Ok(())
    }

    async fn deliver(&mut self, mut outgoing: Frame, removal: bool) -> Result<(), String> {
        // Longest legal chain is Join -> Cancel -> Withdraw -> Update, with
        // an additional crossed input possible when the phone backed out.
        for _ in 0..4 {
            let sent = match outgoing {
                Frame::Join(_) => Sent::Join,
                Frame::Remove(_) | Frame::Withdraw(_) => Sent::Departure,
                Frame::Cancel { .. } => Sent::Cancel,
                Frame::Update(_) => Sent::Update,
                Frame::Applied(_) => Sent::Receipt,
                _ => return Err(UNEXPECTED.into()),
            };
            self.channel.send(outgoing).await?;
            let mut crossed = false;
            loop {
                let incoming = match self.channel.receive().await {
                    Ok(frame) => frame,
                    Err(error) => {
                        // A clean close can never replace a signed update or
                        // required removal receipt.
                        let terminal = matches!(sent, Sent::Cancel | Sent::Receipt)
                            || matches!(sent, Sent::Update) && !removal;
                        if terminal
                            && matches!(self.channel.connection.close_reason(),
                            Some(ConnectionError::ApplicationClosed(c)) if c.error_code.into_inner() == u64::from(DONE))
                        {
                            return Ok(());
                        }
                        return Err(error);
                    }
                };
                match (&sent, &incoming) {
                    (Sent::Join, Frame::Update(_) | Frame::Cancel { .. })
                    | (Sent::Departure, Frame::Update(_))
                    | (Sent::Update, Frame::Applied(_))
                    | (Sent::Cancel, Frame::Cancel { .. } | Frame::Withdraw(_)) => {}
                    // A refusal can cross an already-sent selection, or a
                    // phone cancellation can cross a saved Yes. In the latter
                    // case the first Cancel already triggers the withdrawal.
                    (Sent::Cancel, Frame::Selection(_)) if !self.phone && !crossed => {
                        crossed = true;
                        continue;
                    }
                    (Sent::Cancel, Frame::Join(_)) if self.phone && !crossed => {
                        if !matches!(self.receive(incoming).await?, Some(Frame::Cancel { .. })) {
                            return Err(UNEXPECTED.into());
                        }
                        crossed = true;
                        continue;
                    }
                    _ => return Err(UNEXPECTED.into()),
                }
                match self.receive(incoming).await? {
                    Some(reply) => outgoing = reply,
                    None => return self.done(),
                }
                break;
            }
        }
        Err(UNEXPECTED.into())
    }
}

enum Answer {
    Local(Gesture),
    Peer(Frame),
}

type DesktopReply = (tokio::sync::oneshot::Receiver<Action>, Presentation);

fn question<F: FnMut(&mut Journal) -> Result<(), String>>(
    enrollment: &Enrollment<'_>,
    store: &mut Store<F>,
    now: u64,
    desktop: Option<(&Desktop, [u8; 32])>,
) -> Result<(Prompt, Option<DesktopReply>), String> {
    let Some((desk, authority)) = desktop else {
        return Ok((enrollment.prompt(store, now)?.ok_or(UNEXPECTED)?, None));
    };
    let (send, receive) = tokio::sync::oneshot::channel();
    let (prompt, lease) = enrollment.present_desktop(store, desk, authority, move |action| {
        send.send(action).map_err(|_| "Alfred prompt ended".into())
    })?;
    Ok((prompt, Some((receive, lease))))
}

enum Sent {
    Join,
    Departure,
    Cancel,
    Update,
    Receipt,
}

// Silence while a human is deciding is legal. As soon as part of a frame
// arrives, switch to the ordinary bounded read using the same codec buffer.
async fn receive_during_prompt(channel: &mut Channel) -> Result<Frame, String> {
    let ready = poll_fn(|cx| match channel.input.poll_next_unpin(cx) {
        Poll::Ready(line) => Poll::Ready(Some(line)),
        Poll::Pending if !channel.input.read_buffer().is_empty() => Poll::Ready(None),
        Poll::Pending => Poll::Pending,
    })
    .await;
    match ready {
        Some(line) => channel.decode(line),
        None => channel.receive().await,
    }
}

#[cfg(test)]
mod tests {
    mod desktop;
    use super::super::ALPN;
    use super::*;
    use apex_provenance::{alfred_membership::roster::signing_identity, new_key};
    use iroh::{endpoint::presets, Endpoint, EndpointAddr, RelayMode};
    use std::{
        cell::{Cell, RefCell},
        future::pending,
    };
    use tokio::sync::watch;

    async fn endpoint() -> Endpoint {
        Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .alpns(vec![ALPN.to_vec()])
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .unwrap()
            .bind()
            .await
            .unwrap()
    }

    async fn dial(phone: &Endpoint, computer: &Endpoint) -> (Connection, Connection) {
        let addr = EndpointAddr::new(computer.id()).with_ip_addr(computer.bound_sockets()[0]);
        let (outbound, inbound) = timeout(WAIT, async {
            tokio::join!(phone.connect(addr, ALPN), async {
                computer.accept().await.unwrap().await
            })
        })
        .await
        .unwrap();
        (outbound.unwrap(), inbound.unwrap())
    }

    #[derive(Default)]
    struct Disk {
        snapshot: RefCell<Vec<u8>>,
        lose_ack: Cell<bool>,
    }

    impl Disk {
        fn journal(&self, key: &[u8; 32]) -> Journal {
            let bytes = self.snapshot.borrow();
            if bytes.is_empty() {
                Journal::new()
            } else {
                Journal::open(&bytes, key).unwrap()
            }
        }

        fn open(
            &self,
            key: &[u8; 32],
        ) -> Mutex<Store<impl FnMut(&mut Journal) -> Result<(), String> + '_>> {
            let journal = self.journal(key);
            Mutex::new(
                Store::new(journal, |j| {
                    self.snapshot.replace(serde_json::to_vec(j).unwrap());
                    if self.lose_ack.replace(false) {
                        Err("Lost save acknowledgement".into())
                    } else {
                        Ok(())
                    }
                })
                .unwrap(),
            )
        }
    }

    // Only the test supplies a disposable service signer directly. The public
    // computer path above accepts only the installed ComputerService.
    async fn computer<'a, F>(
        local: Installation<'a>,
        connection: Connection,
        store: &'a Mutex<Store<F>>,
        recovery: bool,
    ) -> Session<'a, F> {
        let Site::Computer(device) = local.site else {
            panic!()
        };
        let channel = Channel::open(connection, local.roots.phone_endpoint, recovery)
            .await
            .unwrap();
        let enrollment =
            Enrollment::connect(local, device, channel.peer(), channel.binding().unwrap()).unwrap();
        Session {
            channel,
            enrollment,
            store,
            phone: false,
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Case {
        Agree,
        Wrong,
        Stale,
        Disconnect,
        LostSave,
        Off,
        Cancel,
    }

    async fn exercise(case: Case) {
        let (mobile, pc) = tokio::join!(endpoint(), endpoint());
        let phone_key = new_key().unwrap();
        let service = new_key().unwrap();
        let roots = Roots {
            phone: signing_identity(&phone_key),
            phone_endpoint: *mobile.id().as_bytes(),
            alfred: [7; 16],
            home: [8; 32],
        };
        let device = Computer {
            endpoint: *pc.id().as_bytes(),
            service: signing_identity(&service),
            link: [9; 32],
        };
        let phone = || Native::Phone {
            device,
            local: Installation {
                uid: 1,
                folder: "/phone",
                roots,
                site: Site::Phone,
                signer: &phone_key,
            },
        };
        let desktop = Installation {
            uid: 1,
            folder: "/pc",
            roots,
            site: Site::Computer(device),
            signer: &service,
        };
        let phone_disk = Disk::default();
        let pc_disk = Disk::default();
        let phone_store = phone_disk.open(&roots.phone);
        let pc_store = pc_disk.open(&device.service);
        let (outbound, inbound) = dial(&mobile, &pc).await;
        let (shown, number) = watch::channel(None::<Prompt>);
        let (yes, confirming) = watch::channel(false);
        let confirm = Cell::new(false);

        let select = phone().check(outbound, &phone_store, |displayed| {
            let mut number = number.clone();
            let mut confirming = confirming.clone();
            async move {
                let Prompt::Choose {
                    challenges,
                    attempt_id,
                } = &displayed
                else {
                    assert!(matches!(displayed, Prompt::Waiting { .. }));
                    if case == Case::Cancel {
                        confirming.wait_for(|started| *started).await.unwrap();
                        return Ok(Gesture {
                            displayed,
                            action: Action::Cancel,
                        });
                    }
                    return pending().await;
                };
                let Some(Prompt::ShowNumber {
                    code,
                    attempt_id: other,
                }) = number.wait_for(Option::is_some).await.unwrap().clone()
                else {
                    panic!()
                };
                assert_eq!(*attempt_id, other);
                assert!(challenges.contains(&code));
                if case == Case::Agree {
                    // The computer is showing a number, not expecting a
                    // transport response within ten seconds.
                    tokio::time::pause();
                    tokio::time::advance(WAIT + Duration::from_secs(1)).await;
                    tokio::time::resume();
                }
                let choice = if case == Case::Wrong {
                    challenges.iter().find(|c| *c != &code).unwrap().clone()
                } else {
                    code
                };
                Ok(Gesture {
                    displayed,
                    action: Action::Choose(choice),
                })
            }
        });
        let answer = async {
            let socket = inbound.clone();
            let session = computer(desktop, inbound, &pc_store, false).await;
            session
                .check(None, |displayed| {
                    let socket = &socket;
                    let shown = &shown;
                    let confirm = &confirm;
                    let yes = &yes;
                    let pc_disk = &pc_disk;
                    let pc_store = &pc_store;
                    async move {
                        match &displayed {
                            Prompt::ShowNumber { .. } => {
                                shown.send(Some(displayed)).unwrap();
                                pending().await
                            }
                            Prompt::Confirm { .. } => {
                                assert!(!confirm.replace(true));
                                match case {
                                    Case::Wrong => panic!("wrong selection reached confirmation"),
                                    Case::Stale => {
                                        return Ok(Gesture {
                                            // Same attempt and number, wrong step.
                                            displayed: shown.borrow().clone().unwrap(),
                                            action: Action::Yes,
                                        });
                                    }
                                    Case::Disconnect => socket.close(ABORT.into(), b""),
                                    Case::LostSave => pc_disk.lose_ack.set(true),
                                    Case::Off => pc_store.lock().await.off(1, "/pc").unwrap(),
                                    Case::Cancel => yes.send(true).unwrap(),
                                    Case::Agree => {
                                        tokio::time::pause();
                                        tokio::time::advance(WAIT + Duration::from_secs(1)).await;
                                        tokio::time::resume();
                                    }
                                }
                                Ok(Gesture {
                                    displayed,
                                    action: Action::Yes,
                                })
                            }
                            _ => panic!("unexpected desktop prompt"),
                        }
                    }
                })
                .await
        };
        let (p, d) = timeout(Duration::from_secs(45), async {
            tokio::join!(select, answer)
        })
        .await
        .unwrap();
        assert_eq!(confirm.get(), case != Case::Wrong);
        match case {
            Case::Agree | Case::Wrong | Case::Cancel => {
                p.unwrap();
                d.unwrap();
            }
            _ => {
                assert!(p.is_err());
                let failure = d.unwrap_err();
                if case == Case::Stale {
                    assert!(failure.contains("Stale"));
                }
                if case == Case::LostSave {
                    assert!(failure.contains("Lost save"));
                }
            }
        }
        drop((phone_store, pc_store));

        let check = |revision, joined| {
            let mut left = phone_disk.journal(&roots.phone);
            let mut right = pc_disk.journal(&device.service);
            let phone = left
                .alfred_replica(1, "/phone", roots, Site::Phone)
                .unwrap();
            let pc = right.alfred_replica(1, "/pc", roots, desktop.site).unwrap();
            assert_eq!(phone.head(), pc.head());
            assert_eq!(pc.head().revision, revision);
            assert_eq!(pc.target(device.service), phone.target(device.service));
            assert_eq!(pc.target(device.service).is_some(), joined);
            if revision == 2 {
                assert_eq!(pc.awaiting_off(), None);
                assert_eq!(phone.awaiting(phone.head()).unwrap().len(), 1);
            }
        };
        if case == Case::Wrong {
            check(0, false);
            return;
        }
        if case == Case::Cancel {
            // Yes was saved at the computer but the phone cancelled. The
            // proposal consumes one revision without admitting a member.
            check(1, false);
            return;
        }
        if case != Case::Agree {
            check(0, false);
        }
        let recover = || async {
            let phone_store = phone_disk.open(&roots.phone);
            let pc_store = pc_disk.open(&device.service);
            let (outbound, inbound) = dial(&mobile, &pc).await;
            let (p, d) = tokio::join!(phone().recover(outbound, &phone_store), async {
                computer(desktop, inbound, &pc_store, true)
                    .await
                    .recover()
                    .await
            });
            p.unwrap();
            d.unwrap();
        };
        if case != Case::Agree {
            recover().await;
            if case != Case::LostSave {
                check(0, false);
                assert!(pc_disk
                    .journal(&device.service)
                    .alfred_replica(1, "/pc", roots, desktop.site)
                    .unwrap()
                    .join_request()
                    .is_err());
                return;
            }
        }
        check(1, true);
        pc_disk
            .open(&device.service)
            .lock()
            .await
            .off(1, "/pc")
            .unwrap();
        recover().await;
        check(2, false);
    }

    #[tokio::test]
    async fn loopback_gestures_outlast_frame_timeout_then_off_reaches_phone() {
        exercise(Case::Agree).await;
    }

    #[tokio::test]
    async fn loopback_wrong_number_never_requests_confirmation() {
        exercise(Case::Wrong).await;
    }

    #[tokio::test]
    async fn loopback_cancellation_crossing_confirmation_retires_the_proposal() {
        exercise(Case::Cancel).await;
    }

    #[tokio::test]
    async fn loopback_stale_gesture_disconnect_and_local_off_invalidate_yes() {
        for case in [Case::Stale, Case::Disconnect, Case::Off] {
            exercise(case).await;
        }
    }

    #[tokio::test]
    async fn loopback_ambiguous_confirmation_save_recovers_without_reprompting() {
        exercise(Case::LostSave).await;
    }
}
