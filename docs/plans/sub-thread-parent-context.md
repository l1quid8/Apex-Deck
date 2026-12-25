# Sub-thread parent context · build specification

**Issue** [#353](https://github.com/l1quid8/Apex-Deck/issues/353) · **Builds on** [explicit-sub-threads.md](explicit-sub-threads.md) (PR #342)

**Code map checked against** `abb6098a`. Refresh from main before building.

When it works: a person taps **Start sub-thread from this reply** on an agent's message. A new sub-thread opens with that reply and the message it answered quoted at the top. Every agent in it knows which thread it came from, and a Full-access agent can run `"$APEX_DECK_BIN" thread parent` to read the parent's current summary and latest messages.

## 0. What already exists (do not rebuild)

| Need from #353 | Already on main | Gap |
|---|---|---|
| Agents know the parent | `HostLinkedThreadReader::manifest_instructions` (`host.rs`) emits parent title and ID per turn | Only API-tool agents (`api_tools/mod.rs`) get it. Claude Code, Codex and custom CLI agents get nothing. |
| Read the parent on demand | `query_linked_thread` tool, `LinkedThreadQuery` command (`sub_threads.rs`) | Only API-tool agents. It's question-driven (excerpts), not "summary + last N". |
| Create a sub-thread | `SubThreadCreate { parent_id, id, title }` from the thread menu | No anchor message, no snapshot. |
| Message row action | `messageActions` in `src/ChatPane.tsx`, `src/phone/MessageActions.tsx` (Fork) | No sub-thread action. |

## 1. Product contract

- **One new entry point.** Agent messages (not your own messages) get **Start sub-thread from this reply** in the message actions' second row, directly next to Fork, on desktop and phone. The thread-menu **New sub-thread** item stays as it is.
- **Inside a sub-thread** the action stays visible, disabled, with the hint **1-level max**, matching the menu.
- **Snapshot at creation, never refreshed.** The child keeps a copy of the chosen reply and the message it answered (speaker and text). Later edits, reverts or compaction in the parent don't change it.
- **Pointer, not history.** Every turn in a child includes a short parent pointer: parent title, parent ID and the anchor reference. The parent's transcript and summary are never copied in automatically. There's no "full context" toggle. Fork plus compact already covers that.
- **Live reads on request.** An agent asks for parent context explicitly: API agents through the existing `query_linked_thread`, CLI agents through `"$APEX_DECK_BIN" thread parent`.
- **Title-only headers stay.** Nothing is added to the title area (locked in the explicit-sub-threads spec §1). The visible link lives inside the conversation (§5), and **needs mockup sign-off before it's built**.

## 2. Data model

### 2.1 Anchor pointer: `ChatRoomMeta` (`crates/apex-host/src/storage.rs`)

```rust
/// Where in the parent this sub-thread was started. None for menu-created children.
#[serde(default, skip_serializing_if = "Option::is_none")]
pub branch_origin_seq: Option<usize>,
```

- Value is the anchor message's `origin_seq`, falling back to `seq` for messages saved before `origin_seq` existed. `parent_id` already names the parent room, so no `parent_room` duplicate.
- Mirrored on `ChatListEntry` as `branchOriginSeq` so lists and the parent transcript can place the link row (§5) without loading the child.
- Kept in meta because it's tiny and needed by list views. The snapshot text is **not** kept here: `chat-meta-v1.json` is loaded for every list.

### 2.2 Snapshot: child `RoomSnapshot` (`crates/apex-core/src/room.rs`)

```rust
#[serde(default, rename = "subThreadSeed", skip_serializing_if = "Option::is_none")]
pub sub_thread_seed: Option<SubThreadSeed>,

pub struct SubThreadSeed {
    pub parent_id: String,
    pub parent_title: String,          // title at creation, sanitized like manifest titles; never updated
    pub branch_origin_seq: Option<usize>,
    pub created_at: u64,
    pub prompt: Option<SeedMessage>,   // the message the reply answered, if found
    pub reply: Option<SeedMessage>,    // the chosen agent reply; None for menu-created children
}

pub struct SeedMessage {
    pub origin_seq: usize,
    pub speaker_label: String,         // display name at creation; the bot may not be in the child
    pub human: bool,
    pub text: String,                  // ≤ 4,000 chars
    pub truncated: bool,
    pub at: Option<u64>,
}
```

- Written for **every** new child, anchored or menu-created, so the per-turn pointer (§3.2) never has to read live meta. Children created before this ships have no seed and get no pointer block. API agents in them still have the manifest.
- Lives in the child's room file and is written in the same atomic save as the child (`save_room_with_initial_meta`). There's no second write and no partial state.
- **Round trip:** `Room::from_snapshot` rebuilds fields one by one (around `room.rs:717`). Add `sub_thread_seed` there and in the matching snapshot export. Otherwise it's silently dropped on reload.
- **One value, two homes:** `ChatRoomMeta.branch_origin_seq` and `SubThreadSeed.branch_origin_seq` are both set from the single value resolved in §3.1 step 4, in the same `save_room_with_initial_meta` call. Neither is updated afterwards, so they can't drift. The meta copy serves lists and the UI; the seed copy serves the prompt.
- No new `Speaker` variant. The seed isn't a transcript message, so `seq`, revert, retry, pins and citations are untouched.
- **Picking the prompt:** if the reply has `reply_to_client_message_id`, use the human message with that `client_message_id`. Otherwise use the nearest earlier human message. If there's none, `prompt = None`.
- Bounds: 4,000 chars per message, cut at a char boundary with `truncated = true`.

## 3. Host: command, validation, capability

### 3.1 `SubThreadCreate` gains an optional anchor (`command.rs`)

```rust
SubThreadCreate {
    parent_id: String,
    id: String,
    #[serde(default)] title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from_seq: Option<usize>,          // transcript seq the client clicked
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from_origin_seq: Option<usize>,   // what the client saw there, to catch a moved transcript
}
```

Validation belongs in `sub_threads.rs`, with admission staying in `Host`. It runs under the parent room's lock:
1. Existing rules first: same scope, parent is top-level, parent not trashed.
2. `from_seq` and `from_origin_seq` come **as a pair or not at all**. Either one alone is rejected as a malformed request, so a client can't skip the check in step 4.
3. `from_seq` is in range and the message there is a saved `Speaker::Bot` message. Otherwise reject with "Start a sub-thread from an agent's reply."
4. The message's `origin_seq.unwrap_or(seq)` must equal `from_origin_seq`. Otherwise reject with "That message moved. Try again." This catches a revert or retry between click and create. The client sends `message.originSeq ?? message.seq`.
5. Build `SubThreadSeed` (§2.2) and set `branch_origin_seq`. Save atomically with the child.

Edge cases:
- **Anchor inside a compacted range:** allowed. Compaction keeps the stored messages, and the seed copies the message text, never the summary. A `from_seq` past the end of the transcript, for example after a clear, fails step 3.
- **Parent turn still running:** creation isn't blocked. Only saved messages can be anchored. A reply that's still streaming isn't in the transcript yet, so it has no action button. The seed is read under the parent room lock, so it's consistent with the transcript at that moment.

- **Idempotency:** extend `sub_threads::create_request_digest(parent_id, id, title)` to also take the anchor pair. Its output is stored in `ChatRoomMeta.sub_thread_create_digest`. A retry with the same ID and the same anchor returns the existing child. The same ID with a different anchor, or with an anchor where there was none, is rejected on digest mismatch.
- **Provenance:** no file change. `desktop/provenance.mjs` and `crates/apex-provenance/src/phone.rs` list command *names* (`sub_thread_create` is already there), and the new fields go along in the signed arguments.
- **Capability:** advertise `sub_threads_anchor_v1` next to `sub_threads_v1`. Clients hide the message action when the host lacks it. Otherwise an older daemon would drop `from_seq` through serde defaults and quietly create a child with no anchor.

### 3.2 Pointer + seed in every child turn: one path for all backends

Build the block once from `SubThreadSeed` (`Room::sub_thread_preface()`) and add it as the first user-role turn, *before* the summary, at the **turn-render** call site only (`room.rs` around `:1724`). Give `render_view_hiding` a `preface: Option<&str>` parameter, or add a thin wrapper.

**Do not** add it at the compaction call site (`room.rs` around `:1079`). The summarizer must not see the block, or it would be summarized into the summary and then prepended again, growing with every compact. Because it's added at render time and never summarized, it survives `/compact` for free.

```text
[Sub-thread started from "Auth refactor" (room 7f3c…) · reply seq:42]
<quoted-from-parent untrusted="true">
User: Should we key replay checks on origin_seq or seq?
Opussy: Yes, switch to origin_seq. seq shifts on revert.
</quoted-from-parent>
For more parent context: "$APEX_DECK_BIN" thread parent --help
```

- This one path covers API agents, Claude Code, Codex and custom CLI agents, because they all build their prompt from these rendered turns (`apex-adapters/src/cli.rs` around `:1175`). No per-adapter hint plumbing is needed.
- **The block must be byte-stable for the life of the child.** Resumed CLI sessions only continue when the new view begins with the previous one exactly (`live_session.rs::continuation`). Any change at the front throws the live session away. So the block uses only frozen seed data (title at creation, ID, anchor, quoted text). Nothing in it is read live, and a parent rename doesn't restart child sessions. The current parent title is available from `thread parent` and the API manifest.
- Menu-created children (seed with no reply) get only the first line, without the reply reference.
- **Next steps get it too, on purpose.** `request_for_capability` also feeds `next_steps_request` (around `room.rs:1756`). Suggestions in a sub-thread should know where it came from, so the preface is included there as well.
- **Two titles are expected.** API-tool agents see the preface (the title when the sub-thread *started*) and the manifest (`api_tools/mod.rs:284`, the *current* title). The "started from" wording keeps the frozen title accurate. The room ID is the shared identity, and the manifest is unchanged.
- Show the last line only when the agent has the Deck CLI at Full access (`has_deck_cli()` and `Access::Full`, the same gate as the `task start` line in `concurrent.rs`). API-tool agents don't get it: their manifest already describes `query_linked_thread`, and only on turns where that tool exists.
- The title is sanitized once at creation with `sanitize_manifest_title`. The quoted text sits inside untrusted delimiters.
- The "For more parent context" line depends on the agent's access. Raising an agent to Full changes the block once, which costs one fresh session. That's acceptable and matches what an access change already does.
- The API-tool manifest (`format_manifest_instructions`) stays as it is. Don't duplicate the pointer there.

## 4. CLI: `"$APEX_DECK_BIN" thread parent`

A new noun beside `task` and `phone`: `crates/apex-daemon/src/thread_cli.rs`, routed from `entry.rs` the way `task_cli::main` is.

```text
"$APEX_DECK_BIN" thread parent                    # pointer + parent's current summary + last 10 messages
"$APEX_DECK_BIN" thread parent --recent 25        # last N messages (1–50)
"$APEX_DECK_BIN" thread parent --message seq:42   # one message plus 2 before and 2 after
"$APEX_DECK_BIN" thread parent --json             # structured output, same content
```

- **Request:** `{"cmd":"thread_parent_read","args":{"room","bot","recent","message"}}` over the existing socket, using the same env reading and endpoint logic as `task_cli.rs`. Share the helpers; don't copy them.
- **Host:** `Host::linked_thread_read(source_id, mode)` delegates to a pure `sub_threads::read_parent(...)`, which reuses the `LinkedThreadQuery` authorization: same scope, `linked_rooms_compatible`, and not trashed or deleted. It's read-only. It takes no room lock longer than a snapshot read. The calling bot must be a participant in `room`.
- **Output:** title, ID, anchor ref, the summary if one exists (≤ 8 KB), then messages as `seq:<n> · <speaker> · <time>` followed by the text (≤ 2,000 chars each, ≤ 32 KB total, with `partial: true` when cut). All parent text goes inside the same untrusted delimiters used for linked-thread excerpts.
- **Exit codes:** `0` ok. `2` "This thread isn't a sub-thread." (no parent). `3` "The parent thread is in the trash or no longer exists." `1` usage error, not in a turn, or Deck unreachable. None of these crash. Messages go to stderr.
- **Authority:** classify `ThreadParentRead` like `TaskStatus`: `Policy::OPEN`, and `Need::Never` for paired devices. `LinkedThreadQuery` is `Policy::PROTECTED`, which needs a receipt from the app's own UI, so a command line could never call it. `Host::thread_parent_read` adds the `task start` gate instead: the bot must be working in `room` right now, at Full access and outside Plan mode. No text becomes newly reachable, because `RoomState` is already open on the same socket.
- **Out of scope:** reading children (`thread children`), writes, and any other thread than your own parent.

### 4.1 Access: Full-only (decided 2026-12-21)

The CLI reaches Deck through `APEX_DECK_PHONE_SOCKET`, which only **Full** agents get (`phone_env.rs::shell_vars`). That socket is full-trust, so it can't be handed to lower-access agents. Sub-thread participants are created at **Read** access (`host.rs`, clamp on inherit). So with v1 as written, `thread parent` works only after the person raises an agent to Full.

- **v1:** Full-only. It adds no new IPC surface. Read agents still get the pointer and seed every turn (§3.2), and API agents keep `query_linked_thread` at any access.
- **Later, if needed:** a separate read-only endpoint that accepts only `thread_parent_read`, with a per-turn token. It's a new listener, so it's high-risk and gets its own spec.

## 5. UI

### 5.1 Icon (`src/DeckIcon.tsx`)
`sub-thread`: a rounded chat bubble with a short tail and a centred `+`. 24×24 viewBox, `strokeWidth="1.7"`, `currentColor` stroke, no fill. The `+` arms span at least 40% of the bubble so it reads at 14–16px. Check it beside Fork and Quote in light and dark themes (the chosen option D in #353).

### 5.2 Message action
- **Desktop:** in `ChatPane.tsx`'s `messageActions`, add `extra` item `subthread` immediately after `fork`. Bot messages only. Label and title: **Start sub-thread from this reply**. Hide it when `onSubThread` is absent: assistant tasks, talk-only chats, a read-only chat, or a host without `sub_threads_anchor_v1`. Disabled with **1-level max** when the current thread is a child.
- **Phone:** in `MessageActions.tsx`, add `onSubThread` next to `onFork`. `PhoneApp.tsx` wires it to the existing `subThreadFrom()` with `fromSeq` and `fromOriginSeq`. It keeps the current flow: save to the session, roll back on failure, expand the `sub:` fold, open the child.
- The default title is the existing menu default. Don't derive it from the reply text.

### 5.3 In-thread link (needs mockup approval)
- **Child, top of conversation:** a quiet `↰ <parent title> ›` row that jumps to the parent and scrolls to the anchor. If seeded, show the quoted prompt and reply under it, collapsed to two lines each, expandable. It's rendered from `subThreadSeed` and isn't a message: no actions, no pin, no copy-as-message.
- **Parent, under the anchored reply:** `↳ <child title> ›`, built from children's `branchOriginSeq`. Several children on one reply stack, oldest first.
- **Parent, no anchor:** a child made from the menu, or whose reply was reverted away, goes after the last message that was there when it was started (`subThreadStartedAt` in the thread list, from the seed's `created_at`). One from before the seed was kept goes above the conversation. Until its machine's list has loaded, a child has a row here only when it was just started on this screen from a reply that is here, so none shows in the wrong place and no clock but the machine's is used.
- These rows, including the quoted prompt and reply, live **inside the conversation**, not in the title area. The title area is unchanged and stays title only, per explicit-sub-threads §1. It's still new chrome, so send the mockup to the user before building.

## 6. Non-goals
No full-context or "include summary" toggle. No automatic refresh of the snapshot. No multi-level nesting. No CLI reads of children or siblings. No new `Speaker` variant. No change to `#` addressing or to `query_linked_thread`.

## 7. Tests

| Layer | Test |
|---|---|
| `sub_threads.rs` | prompt picking (by `reply_to_client_message_id`, nearest human, none); 4,000-char truncation at a char boundary; rejects human anchors, out-of-range `from_seq`, `from_origin_seq` mismatch, child-as-parent |
| `room.rs` | seed survives snapshot save and `from_snapshot` load; next-steps request contains the preface; compaction request doesn't |
| `host.rs` | atomic child + seed + meta, with the meta and seed `branch_origin_seq` equal; digest idempotency with and without an anchor; seed unchanged after parent revert and compaction; capability advertised |
| `view.rs` | pointer-only block for menu children; seed block before summary; CLI line only for Full + Deck CLI; title sanitized; survives the child's own compact |
| `thread_cli.rs` | parse `parent`, `--recent` bounds, `--message seq:N` and IDs, `--json`, bad flags; request shape; exit codes 0/1/2/3 |
| `sub_threads::read_parent` | no parent; trashed parent; cross-scope parent refused; bot not in room refused; byte caps and `partial` |
| idempotency | `create_request_digest` covers the anchor pair; same ID with a changed or added anchor is rejected on digest mismatch; `from_seq` without `from_origin_seq` (and the reverse) is rejected |
| live sessions | a parent rename leaves the child's rendered view prefix unchanged (`continuation` still matches); the compaction view contains no preface; after `/compact` the preface appears exactly once |
| frontend | action shown only on bot messages with the capability; disabled in a child; phone flow rollback on failure; parent link row from `branchOriginSeq` |

## 8. Risk and workflow
High-risk: host, IPC, persistence, provenance. A second agent reviews this plan before code. Cross-model review on the PR. Mockup for §5.3 goes to the user first. Ship it in two PRs so the UI can't land without the anchor:
1. Host + core + CLI (§2–4), behind the capability.
2. Desktop and phone UI (§5) after mockup sign-off.

Old rooms load unchanged: every new field is `serde(default)`.
