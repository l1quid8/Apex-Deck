# One Alfred device check

## What works in this change

On a computer, open Settings → Machines → Phones → Pair a phone. Scan the invitation with Deck on a phone. Both screens show the Apex Deck computer, Alfred on the phone and the six digits from the existing pairing protocol. Compare both screens before pressing Approve. If the numbers differ, press Deny. The approval screen still warns about a previously removed device.

Ordinary pairing keeps its existing access rules. It cannot create a One Alfred membership. Installed apps do not yet exchange chat, memory, work, credentials or notifications through One Alfred.

## Existing computers

The separate number match for devices paired before the update is under test. Its React views, native Rust enrollment controller, protected journal transitions and direct phone transport are available to tests. The installed broker can establish its own public identity and record local Off. No remote command, settings switch or broker operation can activate sharing yet.

1. The installed service starts one attempt per protected scope. Both clients independently check the pinned identities, list revision and list digest. A saved host, transport key, QR label, operating system hint or SSH connection alone cannot supply these pins.
2. Each side commits to its own random value before learning the other value. The number covers the same attempt, both devices, protected service, Alfred, home, link identity and device list. The phone shows three choices. It must retain the same choices through a redraw.
3. Choosing the matching number produces a phone selection. A wrong answer, **None of these**, **Later** or cancellation ends that check. Only a verified selection can prepare **Was that you?** on the computer. That question names the phone and explains that approval shares chat and permits work on this computer.
4. The service checks both signed decisions against the pending attempt and local clock. The attempt expires after ten minutes. A signed match alone cannot open a session.
5. For this initial implementation a current list requires the main phone and every other computer with removal rights to confirm the exact list and original issue time. A sleeping computer can delay renewal. The deadline stays 24 hours from issuance even when a message is delayed or relayed. Any list or identity change invalidates this evidence.
6. Local Off invalidates a match without a network connection. Persist before acknowledging. Display removal as pending until the main phone confirms that exact removal. An older device list cannot re-enable it. Rejoining requires a newer list and a fresh agreement.

## Installed computer identity and local Off

The installed macOS, Linux and Windows brokers handle two local requests. Neither request is a Deck command. The installed daemon can request the public service and link identities. The installed app can switch off one exact attempt. The CLI, a renderer, an unpinned daemon and ordinary paired devices have neither role. No application path invokes these operations automatically.

- The identity reply binds the installation channel, authenticated user, canonical data directory and a fresh challenge. On Windows the kernel SID selects the private directory and the authority key. The computer's transport endpoint remains a separate pin. The phone must verify the computer independently before using these identities.
- The broker generates separate service and link keys under its private root. The file names use a digest of the channel and scope. Only public pins and retirement state go into the protected installation document. Generic document reads and writes cannot access it. Missing or changed established keys stop enrollment.
- Local Off needs the current attempt ID. It works without a connection or either key. The membership change and retirement marker are committed together. The broker then replaces the private link with an empty file. On interrupted cleanup, replaying the same Off or opening the retired installation retries disposal. A verified remote removal also retires the link in the journal. The service key and original public link identity survive to finish removal delivery after restart.
- An interrupted save yields no success reply. Windows loads the authoritative journal for each request. The Unix service exits on an uncertain Alfred save so it must reopen from disk before handling another request. A new check cannot reuse a retired link. No re-enrollment operation is exposed yet.

The disk test exercises the broker transaction and enrollment controller with disposable phone and service keys. It simulates a lost confirmation response, service restart, offline Off and a second restart before the phone receives the removal. It does not install a service or test a real native button press.

## Direct enrollment for an existing computer

The staged controller in `apex-provenance` runs on each side of the comparison. It requires independently pinned identities and the signing key for that installation. The phone signs a start for one proposed list change. The computer verifies the start and signs its offer. Both messages cover the direct connection, so a different connection needs a fresh exchange. A saved device, QR code, generic Deck command or home server cannot provide these inputs.

The native caller must obtain the authenticated peer and connection binding from the same open channel, and discard its controller on disconnect. The new `apex-deck/alfred-enrollment/1` channel has its own protocol and accepts bounded enrollment frames. No production endpoint advertises it. The transport timeout applies to each read or write. The caller waits for a local decision separately, within the ten-minute check.

- The phone starts one check at a time. A later explicit start supersedes an interrupted comparison. The computer remembers the last accepted sequence even after cancellation.
- The view receives only the current step, attempt ID and display numbers. The phone sees three stable choices. Only the computer sees a field identifying the correct number. The selection and the separate computer confirmation must come from trusted native gestures. A renderer event alone has no signing authority.
- The controller persists the phone selection before sending it. A wrong choice, refusal or cancellation ends that attempt. The computer persists both decisions before returning a join. The phone checks the saved selection again before committing the change. A retry returns the existing signed revision.
- Random values for the comparison stay in memory. After a service restart, an unfinished comparison is cancelled and its phone is released. A saved confirmation can be delivered again. If a cancellation crossed a confirmation, the computer withdraws the proposal or removes the exact agreement that already committed.
- Local Off needs no key or network. This direct channel accepts only the enrolled computer's own departure. Other removals belong to the list protocol.

The store adapter groups changes to the two protected documents into one journal transaction. A failed validation rolls back. If a save might have reached disk, the adapter withholds the response and refuses further work until the authoritative store is reopened. The Unix service test exercises its actual snapshot and append log in temporary directories.

## How the machines agree

The staged backend has three roles. The main phone orders changes, the home relays them, and each computer has its own protected service. Every replica verifies the same history starting with independently pinned Alfred, phone and home identities. The home cannot enroll a computer, renew access or acknowledge delivery on another computer's behalf.

- **Join.** The two decisions cover the proposed computer and the previous list. The phone commits one successor. A replica checks each decision and the phone's commitment, then retains the original agreement across unrelated changes. A duplicate is harmless. A gap needs the missing entries. Two different signed successors suspend the replica until the conflict is resolved.
- **Leave.** A local Off survives loss of the network and the private link key. If a join is still in flight, the phone can retire its proposed revision without admitting the computer. If the join won the race, the computer remains off and requests removal of that exact agreement. A new agreement needs a fresh link key. Removing the main phone or home stops this list.
- **Confirm delivery.** Any verified pending removal suspends new links and existing links on that replica. The phone's signed removal resolves the change. Each computer and the home must separately acknowledge the exact revision. The waiting set includes a removed computer until its own receipt arrives.
- **Renew.** A new revision requires a new set of signatures. The phone and every listed computer must sign the same revision and issue time. A sleeping computer can hold up renewal. A stale list stops working within 24 hours of issuance even if the home withholds a removal. This trades availability for a bounded period of stale access.
- **Connect.** The daemon adapter uses a dedicated iroh protocol. Both sides check the authenticated peer. The home challenges the computer to prove possession of the service key and a separate link key on that exact connection. A new connection needs a new proof. The link carries membership updates only. No production listener advertises it.

The protected journal owns both the local decision and the replicated history. Commit the entire journal change before sending any answer, including a conflict or a clock invalidation. Retry a failed transmission from the last verified revision. Never replace the journal with a peer's snapshot. The current bounds are 32 active computers and 128 join or withdrawal slots per list. Reaching the limit blocks additions and leaves removal available.

## Native integration under test

The native session driver owns one authenticated connection per comparison. The ten-second transport deadline starts when a frame begins. A person has the rest of the ten-minute check to decide. A lost confirmation can be delivered on a new connection using the original pins and a reopened journal. The native caller still needs to supply the installed signers and dismiss the exact prompt on disconnect.

The iOS identity uses a device-only, unlocked Keychain item with a protected installation pin. Android 9 or newer uses a device-unlocked Keystore wrapping key and a private record outside backups. A failed creation can leave a reservation. The client must stop for recovery in that case. Neither phone has a general signing bridge or an automatic replacement path.

### Trusting a headless home

The staged iPhone client opens a private SSH connection with a required host fingerprint and no reconnect. The server and phone each contribute a fresh nonce on the same encrypted exec stream. This identifies the exchange within SSH. It cannot authenticate a plain stream. The SSH fingerprint, Deck endpoint and phone identity must be independently pinned before the exchange. A saved host entry, a generic command and a renderer-controlled SSH handle cannot supply them.

The phone checks the signed offer against both pins, the current exchange and the ten-minute expiry. The native Trust button stays disabled for the first half second. A biometric check is required. Only this one decision, including the signed title, button and displayed SSH and Deck identities, can use the phone key. The phone saves the expected receipt in its device-only Keychain before sending. After an uncertain send, a new login can recover only the original receipt, wrapped for the fresh connection. The client stays blocked if it saved a decision that never reached the server. It cannot silently start again.

The isolated SSH adapter attaches one authenticated exec to the running daemon. It checks the authenticated account, negotiated SSH host key, exact installation path and channel, data folder lock, current Deck endpoint, Linux trust epoch and pairing revision. A second sign-in cannot open another prompt. Remote Off or revocation ends the exchange. The daemon holds the remote controller and pairing locks during publication, never during the human wait. It never creates an endpoint or replaces a saved home.

The Swift fixture uses disposable signers. The optional SSH test runs two independently authenticated connections over private socket pairs and restarts the daemon fixture between them. It substitutes a successful Linux confinement probe, a test sign-in account and an in-memory decision for the installed service, Keychain and biometric prompt. The installed command is still disabled. Native pin provisioning, account and installation selection, a trusted SSH subsystem callback and physical sign-in tests remain outstanding.

### Shared history and work

The separate read protocol binds a proof to the live connection. An isolated home sends a bounded page of quotes and memory on an authenticated stream. It rechecks membership, privacy, revision and memory expiry on every write and on FIN. The phone or computer checks its own pinned home, membership, list revision and original deadline. It presents the whole page under its local guard only after a clean FIN. A reset, malformed row, expiry or local Off discards the page. No shared page is cached by this adapter. Live text and in-app alerts have a per-item gate. Ordinary sessions, push subscriptions and production delivery remain disconnected.

The staged Host handoff saves a local pause before sealing a copy. The isolated `apex-deck/alfred-transfer/1` protocol verifies the service and link keys on each new stream. A transfer covers the agreement, stream binding, content and cursor. The home checks the complete frame and commits the archive reference before signing a receipt. The source remains quiet after an uncertain outcome. The next stream can request a receipt without resending chat or memory.

- The source stages memory references and reloads words from current facts. It checks privacy after signing and before releasing more bytes. Each new transfer prioritizes unacknowledged withdrawals over queued chat. A signed check withdraws changed or expired facts by position. The home invalidates open pages before replacing the affected words in its active archive with their commitments. A retry finishes interrupted cleanup. This does not erase chat quotations, unrelated copies or backups.
- If the home never committed the old seal, a signed withdrawal first bars that seal from arriving late. Only its exact retirement receipt permits a fresh snapshot. A replacement reuses the old archive space for the same route. The source remains paused. Exhausting the 256-entry retirement budget cannot block withdrawals from committed copies.
- Untouched plain messages received after sealing can move in order as quoted history. A pending message stopped before dispatch sends only its cursor and a stop marker. Both the event and its stop survive pruning until the receipt arrives. If it already arrived, the home acknowledges its original position. Quotes cannot trigger model replies or approve work.
- The archive limit is 8 MiB. The additional inbox holds at most 256 entries and 1 MiB. Delivery pauses at capacity. The trial uses disposable native keys. Automatic synchronization, installed answering, incremental copying, offline cache cleanup and recovery after removal still need integration.

#### New messages in the isolated trial

Only a separate service-signed Send can request an answer. The note names the exact text, optional thread, button, Alfred, home, agreement, history seal, device list revision and digest, a random message ID and a seven-day window. A joined source can save a message while offline if its list is still current. The source and home verify that the agreement remained active through every later list revision. A plain pairing, an old quote and a transfer proof cannot supply a Send.

The home acknowledges a saved message separately from its answer. On a lost receipt the source keeps the same note and reconnects with a fresh transfer proof. The home checks the sender, ID and payload before acknowledging a duplicate. Each queue retains at most 64 entries, including replay records. A signed Send is limited to 16 KiB.

The next queue scan after urgent withdrawals removes expired payloads. After a durable local Off, the trial can clear undelivered payloads for that exact agreement offline, even after a restart. Both paths keep the ID, digest and an explicit discard reason. Discarding a message cannot confirm delivery or restart the old chat owner. The original local history and facts stay in place.

On reconnect, a native transfer connection can deliver up to eight items per pass. Each item requires a new proof, including the empty exchange that signals there is no remaining work. A withdrawal takes priority over queued chat. Failure ends the pass with the unconfirmed item still pending.

The home claims one tool-free reply at a time. It checks current membership, model restrictions, spending, paused state and memory at Host dispatch and publication. The prompt can include current home facts, up to 100 recent shared memories and earlier completed exchanges within the character budget. Both the reader and the model see shared memories only from current agreements. The home filters sources before deduplication and pagination. Even if the same computer rejoins, its old agreement stays retired.

An earlier answer can include remembered words. If the membership revision, the set of included memories or their expiry changes, that exchange stays in display history but drops out of model context. Archived quotes stay out of the prompt. Starting a new conversation also excludes earlier exchanges and stops publication of an unfinished answer.

An answer is plain text, even if it resembles a task or approval. The home reports a lost claim as unconfirmed and never automatically replays it. Startup leaves an active claim alone. On restart, a claim with no provider result counts as an unknown cost, even if the process exited just before the call. A reported cost survives interruption while waiting for the membership journal. With a daily limit, helpers and new paid avatar reservations wait for the reply to settle.

The home can select one completed exchange by message reference or rebuild all completed and unconfirmed exchanges after restart. Every recipient needs a fresh read proof. Each reader tracks displayed IDs separately for each assistant on that installation. A full catch-up starts with the selected assistant's digest and the exact row count. Only a complete matching stream and successful display replace the checkpoint. This lets a restored home replace a row in a full chat. A partial page or failed display leaves the prior checkpoint intact, and a late answer to an earlier question remains eligible.

The reader has ten seconds for the whole page after proof. When QUIC has no send credit, the home can register for a wake without loading protected records or releasing any content. For catch-up it can write up to 16 chat lines or 32 KiB under the same pair of locks, checking the live proof for each line or fragment. A short write or blocked stream releases both locks. The next write reopens the protected records. Memory rows stay separate and retain their individual expiry checks.

The native reader stores only exchange IDs and digests identifying the installation and assistant in the protected `alfred-checkpoints-v1.json` record. It loads the record before answering the challenge. Under the membership lock it rejects a stale revision before display, rechecks the read session after display and saves only then. Two concurrent readers on one installation share this document revision, even across assistants. The losing reader needs a fresh stream. A failed save requires reopening the journal. The display must update rows by ID in case the app closed between display and save.

The record holds up to 32 assistants with 64 exchange IDs each. Generic broker requests cannot access it. Local Off clears the active record without a phone or a connection. Confirmed removal, shutdown of the shared Alfred and conflicting membership histories also clear it. This does not erase previous journal entries or backups. The trial has no persistent notification service or offline chat cache.

The loopback tests use a simulated native press, disposable signers and a held model response. No production Send signer, listener or automatic reply worker is enabled. A verified native Send control, offline retention and cleanup, visible queue status and physical-device acceptance remain outstanding. Real provider setup, the last check before provider I/O and provider-internal retries need separate verification.

#### Read-only routing trial

The native scheduler accepts current connections and the home assistant. It finds unassigned signed requests in the saved chat. For one request at a time it asks every current contributor to that chat to compare a fresh, stream-specific digest against local thread IDs. A computer checks permissions only on a matching thread. Other computers receive no thread name, chat text or folder path. A digest is a matching aid and does not authorize a read.

New assignments wait for all current contributors to respond. An offline computer that belongs only to another assistant does not block the search. A missing or disallowed copy contributes no match. A failed exchange invalidates the search. Exactly one eligible match is required. The home rechecks the signed request, list and contributors before saving the target and agreement in `alfred-home-jobs-v1.json`. An existing assignment can resume with only its own computer online. A retry cannot silently move the job elsewhere. The only operation checks whether a thread is working or idle.

The trial recognizes a separate signed **Check status** action. An ordinary Send with the same words and thread is still only a message. The home chooses an offer for that home assistant, saves the ticket commitment in chat, then advances one step on the matching computer's connection. If the queue loses that assignment, the outcome stays unconfirmed. The target verifies the original sender's agreement, signed action, thread and home assistant independently. The one-day start limit runs from the signed action, including time spent offline.

Only a saved, acknowledged result can produce a status answer. A chat reset or a departed sender retires pending delivery. One pass takes at most eight steps, alternating new searches with assigned work. A full pass yields to other services. The next pass resumes the scan, skipping unresolved requests it already checked. A later wake can retry them after the scan finishes. A deferred request waits for clock skew or capacity to resolve. The installed service still needs to schedule passes and surface ambiguous results. These checks use no model or command execution.

The native session supplies connections in arrival order. A replacement takes priority over an older connection that still looks live. The worker can wait on an idle session until disconnect or cancellation. The ten-second exchange deadline starts when the worker accepts a stream and includes the proof, request and reply.

The native build includes the isolated `apex-deck/alfred-status/1` transport. No installed endpoint advertises it. Both the home queue and target reject unsigned work by default. The older unsigned fixture requires a test build and explicit selection on each end. Each step uses a fresh proof bound to the authenticated stream, one bounded request and one response, each up to 16 KiB. Both endpoints recheck the link on every write and at stream finish. Neither holds its journal or Host lock across the network wait. The computer checks its current folder permission, local policy and daily budget at dispatch and before releasing a report.

A stop that arrives first survives restart. A computer that restarts with accepted work requires a fresh signed confirmation. Missing evidence of acceptance blocks dispatch. An interrupted attempt has an unknown outcome and never restarts automatically. A delayed acceptance cannot undo cancellation or expiry. A signed terminal result still describes what happened. The home saves that result before acknowledging it, and can find a completed ticket after an uncertain final save. Expired unstarted work needs a new request. The trial retains at most 256 jobs, including acknowledged results, to protect against replay. Production work transport, ledger compaction and broader execution remain disconnected.

## What must precede activation

- Obtain installed service and native phone identities independently of the screen presenting a number. Wire the native signing paths to the exact displayed action. Authenticate a server separately. An unsigned renderer, a developer preview and an old phone grant must never become a signer.
- Connect live enrollment sessions to the broker and mobile key stores using independently verified pins and native gestures. Add production delivery scheduling, key disposal, clock checks and the authenticated server enrollment path. Exercise recovery from a lost main phone, a changed installation key, a restored backup and divergent signed histories. The trial uses disposable identities and has no recovery UI.
- Close unauthorized live sessions and subscriptions before the first copy. Cover reads, search, streaming, files, terminals, agents and notifications. Clear cached shared data and queued work locally when leaving.
- Keep a single chat owner. Finish or fence in-flight replies before transferring the final revision. Preserve attempted deliveries. After a lost completion receipt, keep the source paused even on local Off until ownership is reconciled.
- Exercise cancellation before arrival, restart recovery and unknown job outcomes on disposable hosts. Verify the full join, removal and offline paths on actual phones, desktops and a server before enabling the shared experience.

## Local checks

- `cargo test --locked -p apex-provenance --lib alfred_membership` exercises both sides of the check, lost saves, stale decisions, cancellation, independent replicas and removal.
- On macOS and Linux, `cargo test --locked -p apex-provenance --bin apex-provenance alfred_` checks private key isolation and reopens the service journal after a lost confirmation reply and again after offline Off.
- `cargo test --locked -p apex-daemon --lib --features remote alfred_link` runs disposable connection, sign-in, revocation and recovery tests. The iroh tests disable relays. The macOS test uses the local Swift compiler.
- On macOS, in an isolated Python environment with AsyncSSH 2.26.0, run `cargo test --locked -p apex-daemon --lib --features remote native_transcript_over_authenticated_ssh -- --ignored` to exercise the optional SSH test. It uses no listening SSH server, shell, real credentials or installed profile.
- `RUST_MIN_STACK=8388608 cargo test --locked -p apex-host --lib one_alfred` covers chat handoff, memory, privacy, job routing and restart behavior with disposable data. Use the same 8 MiB test stack as CI for unoptimized worker tests.
- `RUST_MIN_STACK=8388608 cargo test --locked -p apex-daemon --lib --features remote alfred_link::transfer::tests::chat` runs signed delivery and reply recovery on disposable hosts.
- `RUST_MIN_STACK=8388608 cargo test --locked -p apex-daemon --lib --features remote alfred_link::transfer::tests::routing` exercises read-only routing, reconnects, cancellation, loss of acceptance evidence and offline removal.
- `RUST_MIN_STACK=8388608 cargo test --locked -p apex-daemon --lib --features remote -- alfred_link::transfer::tests::signed_status alfred_link::transfer::tests::drain alfred_link::reads::tests::archive` exercises two computers, a home and a phone with disposable identities, automatic selection, ambiguous and unavailable threads, offline batches and membership changes.
- `node --experimental-strip-types --test tests/alfred-enrollment-identity.test.mjs tests/alfred-device-match.test.mjs tests/pair-sheet-component.test.mjs tests/phone-pairing-sheet.test.mjs` checks the matching controls and existing pairing sheets.
