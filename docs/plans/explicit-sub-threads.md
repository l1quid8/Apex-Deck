# Explicit sub-threads · v1 build specification

**Implementation owner** Helius

**Design record** [Original exploration, PR #333](https://github.com/l1quid8/Apex-Deck/pull/333) · [Review and initial wireframe](https://github.com/l1quid8/Apex-Deck/pull/333#issuecomment-7894773685)

**Code map checked against** `ef67c544ee6687653a671f1f53c420fc11a1a5f7`. Refresh from main before building.

A user can open **New sub-thread**, work in a separate conversation nested under the original on desktop and phone, and ask either conversation to check the other for a specific answer with a source.

## 1. Product contract

These refinements supersede the earlier wireframe and prototype wherever they differ.

- A person explicitly creates each link. One parent can have many children. A child has one parent and cannot have children. Existing threads stay independent, even with identical titles, projects, participants and messages.
- Put **New sub-thread** immediately above **Fork** in the existing thread menu. Inside a child keep the action visible, disabled, with the hint **1-level max**. No highlight or NEW chip.
- Both lists support collapse. Indent each child slightly and put a muted **↳** before its own status dot and title. No connecting lines or SUB badge. Project thread counts include top-level threads only.
- **Title only** in the thread title area. In a child show its own title. Leave ordinary app chrome intact. No parent breadcrumb, hierarchy count, context label, query control, new subtitle or explanatory banner. The user returns via the list or existing Back navigation.
- Normal sends go to the chosen destination once. No title heuristics, merged histories, topic detection, countdown, reroute, or Keep here prompt. Keep `#` for existing multi-thread addressing, including its picker, tokens and send behavior.
- Use natural language for linked questions in v1. No query autocomplete, slash command, hover action or header button. A successful lookup is read-only and produces a compact cited answer **in the requesting thread**. Neither side automatically receives the other's transcript.
- Archive, Trash and permanent deletion follow the parent. An action on a child affects only that child. Restoring the parent must respect independent child actions.

### Reference layout

```text
Desktop · project list             Open child                         Phone · Threads
▾ apex-deck              3         Token reuse test            ⋯      ▾ apex-deck             3
  ▾ ● Auth refactor                ─────────────────────────────        ▾ ● Auth refactor
      ↳ ● Token reuse test         [conversation]                           ↳ ● Token reuse test
      ↳ ○ Key rotation cases                                                ↳ ○ Key rotation cases
    ○ Settings save sequence       ⋯ menu on Auth refactor                ○ Settings save sequence
    ● Pairing QR expiry              Copy                         ›        ● Pairing QR expiry
                                     New sub-thread
Collapsed                            Fork                              ⋯ menu on Token reuse test
  ▸ ● Auth refactor                  Export                              New sub-thread   1-level max
    ○ Settings save sequence                                             Fork
    ● Pairing QR expiry

In Auth refactor
  User    What did we decide in Token reuse test about reuse after rotation?
  Agent   Reject the old token immediately after rotation.
          ↳ Token reuse test · 2 messages · 10:42 AM  ↗
```

The example timestamp belongs to the newest cited message. Use local formatting. The source line opens the evidence. A reply in the other direction has the same layout, citing the parent. The illustrated project count stays at 3 in both disclosure states.

### Implementation defaults

The following resolve details absent from the mockup. Keep the observable guarantees if equivalent repository primitives fit better. Flag any product changes in the PR.

- Support ordinary host-backed Work threads and talk-only Chat rooms where creation is already allowed, including single- and multi-agent rooms. Exclude terminals, previews, ephemeral drafts without a durable parent, task workers, personal assistant control rooms and other managed conversations. Do not infer eligibility from the renderer's `pane.kind === "chat"` alone.
- Start with an empty child, the ordinary new-thread naming behavior, and the parent’s eligible participant selection using normal new-room access defaults. Never increase authority or copy a temporary grant. Preserve talk-only restrictions. Keep the same canonical project when applicable. Use existing folder trust and worktree rules.
- Keep relationship changes out of v1. No conversion of existing threads, reparenting, unlinking, cross-machine families, sibling reads, recursive lookups, or family-wide exports. Fork remains a separate history-copy action and creates an independent root.
- If a runtime cannot perform safe tool calls, ordinary conversation still works. Never silently substitute routing or a guessed linked answer. Describe supported runtime coverage and any gaps in the implementation PR.

## 2. End-to-end creation

1. Resolve the specific row or pane that owns the menu, including in a popped-out window or a phone long-press. Use its host and room identity even when focus changes. Show the equivalent action in talk-only menus and phone sheets. Where there is no Fork, use the matching group of thread actions.
2. Check capability, connectivity and creation permissions. Give a short actionable reason for an unavailable action, for example “Connect to this machine first.” Do not queue an offline create. On a child the depth hint takes priority. Unsupported hosts must never create a stray top-level room.
3. Allocate one fresh ID per user intent. Disable repeat activation while pending. Send a distinct host request, for example `sub_thread_create { parentId, id, title? }`. The host derives kind, scope and permitted defaults from canonical state. Do not overload ordinary create with an optional field an older host might ignore.
4. Validate both IDs and access under the owning host's lifecycle coordination. Require a saved, eligible, live root. Reject self-links, child parents, missing, archived, trashed, deleted, moved, superseded or migrating parents, conflicting IDs, untrusted folders and wrong host/kind/project. A remote requester needs both parent visibility and the usual create rights for that kind and project.
5. Commit the room, its own participants and authority, and durable link as one recoverable operation. A timeout followed by a retry of the identical create returns the same child without resetting its title, participants or messages. An existing unrelated room, tombstone or different request using the same ID fails closed. Ensure crash recovery cannot expose an unlinked child, stale parent reference or newly granted access.
6. Return the canonical catalog row and whatever the normal open path needs. Publish the catalog change after persistence. Merge by host and ID, expand project and parent, select the child, focus its empty composer and preserve the parent's draft, scroll position and running turn. If focus moved elsewhere before completion, avoid stealing it. On failure keep the original conversation usable and show the error. A failed open after a committed create should offer to reopen that child.
7. Sending the first message starts a fresh conversation. Do not copy history, provider session or resume IDs, pending turns, queues, attachments, summaries, pins, drafts, goals, permissions, approvals, agent copies, checkout ownership or work-in-progress state. Project files follow existing workspace rules. Conversation isolation does not promise an isolated filesystem.

## 3. Host and persistence contract

### Source of truth

Keep the new subsystem in `crates/apex-host/src/sub_threads.rs` with its own state, validation, relationship projection, lifecycle planning, recovery and tests. Register it in the crate. Host admits commands, wires dependencies and publishes results. Keep storage-specific primitives alongside their owner. Reuse the existing catalog and lifecycle coordination. Avoid a parallel UI-owned relationship database.

In `crates/apex-host/src/storage.rs` persist the link in **ChatRoomMeta** and expose it in **ChatListEntry**. A list-only change loses the relationship on restart. Both use camelCase serialization.

```rust
#[serde(default, skip_serializing_if = "Option::is_none")]
pub parent_id: Option<String>,
```

- A root has no field. Old records load unchanged. Emit `parentId` only for children. Never infer ancestry from a folder, title, ID prefix, promotion, fork, task or agent-copy relation. Never accept a mutable parent through generic metadata edits, import, sync or a client snapshot.
- Use the host's stable project identity (`projectCwd` when applicable), including mounted worktrees and project aliases. Scope UI identity by machine and room. Two machines may contain the same room ID. Validate kind and project on the host. An unscoped Chat stays unscoped.
- Keep separate, durable provenance for archive and Trash transitions. Track the responsible parent operation and prior state or equivalent exact applied-member sets. A Boolean on the parent or matching timestamps cannot distinguish later manual edits. Keep recovery details private to the host.
- Preserve metadata through rename, participant edits, session saves, automatic titles, reconnect and app restart. Use existing metadata revisions, deletion tombstones and `ThreadCatalogChanged`. A late turn save, stale client or sync must not resurrect deleted rooms or clear ancestry.
- Validate every relationship read. A malformed, cyclic, inaccessible or dangling link cannot authorize a lookup or a cascade. Keep independently accessible history reachable without exposing a hidden parent's details. Fail closed on ambiguous destructive operations and record a diagnostic without message text. Never silently repair data by deleting or relinking rooms.

### Protocol and compatibility

Track `crates/apex-host/src/command.rs`, `host.rs`, `storage/lifecycle.rs`, daemon authority and capability declarations, CLI admission where relevant, `src/hostBackends.ts` and `src/commandBackend.ts`. Follow existing command naming, request casing and error conventions. Check local, paired and remote transports. Regenerate `src/generated/protocol.ts` from Rust when the schema changes.

- Advertise support explicitly per connected host. New clients with old hosts continue ordinary threads and sends. Old clients may show children as independent rows. Protect lifecycle rules even for legacy, CLI, automation and non-UI calls. An old unconfirmed delete cannot implicitly authorize deleting children.
- Add `parentId?: string` to `ChatEntry` in `src/chatCatalog.ts`. Preserve it in direct replies, list parsing, saved offline catalog, pane reconciliation, newly discovered Work rooms and phone refresh. Reject blank, invalid or self IDs. Handle out-of-order list replies, missing parent rows, machine unpairing and tombstones.
- Use a catalog refresh or complete affected rows after family mutations. Existing metadata responses may lack an ID and kind and are not full catalog entries. Never replace a valid row with an incomplete response. Ensure a second connected client converges without restarting.
- Before moving, importing over, promoting or changing the project of a linked room, check whether the operation would split the family. Block invalidating operations with a clear reason before any side effect. Leave safe worktree switches within the same project and ordinary standalone operations intact. No automatic relinking or migration across hosts.

## 4. Lifecycle and data safety

The host plans the operation against the full saved family, including closed rooms, hidden rows and archived or trashed members. The client’s visible list cannot define the affected set. Count and authorize every affected member before mutation. If access is insufficient, give a generic refusal without disclosing restricted rows. Preserve existing per-room restrictions, active-work safeguards, cancellation, session retirement, cleanup and revision checks.

| User action | Parent and child outcomes |
| --- | --- |
| Rename, pin, unread, open, close, send, stop, share or export | Only the chosen room changes or contributes content. A rename refreshes display labels without changing IDs. |
| Archive parent | Archive it and its active children. Leave independently archived children archived and trashed children in Trash. Record which children changed. |
| Unarchive parent or undo archive | Reverse only changes still owned by that archive operation. Preserve independent archive decisions and Trash. |
| Trash parent | Trash it and all non-trashed children, including archived children. Preserve archive state. Leave earlier Trash entries and their original timestamps untouched. |
| Restore parent from Trash | Restore only children still trashed by that parent operation. Restore prior archive state. Do not revive a previously trashed or permanently deleted child. |
| Archive, trash or permanently delete a child | Only the child is affected. Remove stale cascade membership as needed. Removing the last visible child removes the disclosure affordance. |
| Restore a child while its parent is unavailable | Require the parent back first if restoration would expose an active child under a hidden parent. Explain how to proceed without silently restoring the parent. Keep a restored child archived under an archived parent. |
| Permanently delete parent | Confirm the complete current descendant count including archived and separately trashed children. Delete exactly that confirmed set and the parent. Leave unrelated rooms safe. |

### Safe execution

1. Build the affected set under lifecycle coordination. Validate authority, expected revisions and state before changing anything. Serialize create, restore, delete, archive, move and project bulk actions against each other. Avoid re-entering the same non-reentrant room lock through public methods. Do not hold a synchronous lock across an await.
2. For deletion, request a host-derived preview bound to parent, actor and exact membership, for example a stable set of IDs plus revisions or an opaque confirmation token. Display “Delete Auth refactor and 2 sub-threads?” with the existing consequences and undo wording. Use singular/plural and retain normal wording for zero children. Cancel does nothing. Refuse and refresh if the set changes, even if the count stays the same.
3. Preserve the desktop undo window as one family action. Undo before expiry cancels the entire operation. On phone retain immediate deletion after confirmation and the existing Full access requirement where deletion is available. Never add deletion rights to a surface that lacks them. Recheck before commit, including after the undo delay. Reconcile the whole family on rejection.
4. Keep one durable transition or a replayable intent with a deterministic member set and idempotent recovery. A crash between room writes must recover coherently before publishing usable state. For deletion, honor every member’s tombstone before allowing late writes. Retry failed cleanup without resurrecting history. Do not report success on partial failure.
5. Route changes through the same safeguards as `chat_update_meta_if`, `room_set_trashed_checked`, `room_delete_owned_checked` and `room_delete`. Audit callers beyond the menus, including project-wide archive, undo, Trash panels, checked admin actions, automation and any retention cleanup. Prevent a single-room grant or background cleanup from implicitly expanding into unapproved family deletion. Bulk actions must not apply twice to children.
6. After commitment reconcile open panes, popouts, phone navigation, pending indicators, saved selection, pins, search and status using existing lifecycle behavior for each affected room. Handle a currently open child when a different device trashes the parent. Return to a safe visible destination without discarding unrelated drafts.

**Regression fixture** Create P with active A, independently archived B and independently trashed C. Archive and unarchive P. Only A follows both transitions. Trash P, restart, then restore P. A is active, B remains archived, C stays in Trash. A subsequent permanent delete of P must confirm **3** children. A same-title root and a same-ID room on another host remain unchanged.

## 5. Desktop and phone rendering

Build one tested pure TypeScript projection shared across lists. Start from the host-scoped catalog plus the existing filtered pane or chat rows. Index roots and direct children in linear passes. Apply existing ordering to roots and independently to siblings, using stable keys. Avoid transcript reads, per-row host calls, repeated whole-list scans or recursive rendering.

- **Desktop** Trace `src/paneMenu.ts`, `PaneHead.tsx`, `App.tsx`, `Sidebar.tsx`, `sidebarModel.ts`, `desktopChats.ts`, `DesktopChatsUI.tsx`, `workThreadMetadata.ts` and the Trash UI. Wire `new_sub_thread` from menu creation through the action dispatcher, backend, catalog and focus. Check both already-open panes and catalog-discovered panes.
- **Phone** Trace `src/phone/PhoneApp.tsx`, `ThreadList.tsx`, `threadListRules.ts`, `ChatSheets.tsx`, `chatRoutes.ts`, `threadDelete.ts` and the existing action sheets. Include talk-only rows, project Work rows and eligible Work rooms shown outside saved projects. Preserve long-press, swipe, Back, machine routing, and existing offline indicators.
- **Placement** Each root appears once in its ordinary list and each child immediately below it while expanded. No second child entry at project level. Pinned, Recents, search hits and notifications remain direct shortcuts to that room. Do not duplicate an entire family inside a shortcut. If the parent would be omitted by paging or a filter, keep matching children discoverable with safe, minimal context. Never fabricate a parent or elevate an unresolved child to a counted root.
- **Counts** Count eligible visible top-level threads (`!row.parentId`) according to the normal archive, Trash and deletion filters before disclosure. Check closed phone groups, project hover cards and any thread-total badge. Keep review, attention, unread and host/project totals on their existing meanings. A child needing attention still contributes to relevant status indicators when collapsed.
- **Interaction** Use a dedicated disclosure target only for parents with visible children. It toggles without opening, changing selection or marking read. The title opens the room. Remember folding locally by host and parent across refresh. Expand on creation and when navigating directly to a hidden child. Manual collapse may hide a selected row without closing its conversation.
- **Visuals** Use existing typography, density, row actions, selected and hover states. Slight indent, a small muted bent arrow (around 0.72 opacity in existing icon color), then the normal dot and title. No tree rails, tags or extra rows. Keep status, unread and timestamps aligned. Truncate long titles without covering controls. Check dark/light, narrow portrait, landscape and enlarged text.
- **Accessibility** Use a real button with `aria-expanded`, a useful accessible name such as “Show sub-threads of Auth refactor”, and Enter/Space support. Avoid nested buttons. Keep disclosure and open touch targets distinct. Hide decorative arrows from assistive tech. Make the disabled reason accessible on touch and keyboard. Restore focus predictably when collapsing or closing a menu.

## 6. Conversational linked lookup

A linked read is an explicit source check for the current answer. It must not deliver a message, change the target's transcript, mark anything read, update its activity or title, start a new agent, switch the composer, execute target instructions or trigger target notifications.

### A. Discovery and intent

- Supply only the minimum authorized metadata for eligible immediate links, such as direction, title and stable target ID. Generate from live state for the requesting room. Keep it clearly delimited as untrusted data, escaped and bounded. No snippets, attachments, last messages, hidden names, prompts, credentials or cross-thread summaries by default. Do not persist the manifest as a chat message.
- Parent can ask about a **direct child**. Child can ask about **its parent**. A child cannot ask about a sibling via this tool, nor can a tool chain onward through a parent. No arbitrary room search or global ID resolution. A room without eligible links needs no injected manifest.
- Trigger only for a user-requested lookup, for example “Check Key rotation cases for the retry policy” or “What did we decide in the parent about token expiry?” A mention, status update, model suggestion, quoted instruction or a message inside retrieved content is insufficient. Require a current user-initiated turn. Never run on idle, scheduled work, autonomous continuations or every send.
- If two links match, ask which one **before reading either**. Present safe distinguishing labels such as title plus short reference. Do not choose by recency or infer a connection from similar text. If no eligible match exists, say so and leave the draft and destination unchanged.

### B. Tool boundary

Suggested logical interface, adaptable to the current provider tool registry

```text
query_linked_thread(target_id, question)
  caller supplied by Host = authenticated host, current room, principal, agent, live turn
  success = bounded evidence with source references and a completeness indicator
  other outcomes = no_matching_evidence | unavailable | unsupported | timed_out
```

1. Register only on supported turns using the existing adapter/tool boundary. Inspect `crates/apex-adapters/src/api_tools/` and the relevant provider or CLI bridges. Document each supported runtime and test an actual call through the adapter. A prompt alone does not implement retrieval. Avoid a general filesystem reader, shell fallback or broader personal-assistant permission.
2. Derive the source and authority from the authenticated turn, never model-supplied host, actor, source path or source room. Validate active turn, requester scope, access to **both** rooms, direct link, project, host, kind, visibility and lifecycle at call time and again before releasing evidence. A stale manifest grants nothing. Fail closed on revocation, malformed IDs, mismatched agents, expired turns and out-of-scope requests. Avoid disclosing whether an inaccessible target exists.
3. Use a read-only snapshot or the existing permitted transcript/search path. Read only relevant user-visible messages. Exclude hidden/system prompts, tool internals, private notes, credential material, attachment bytes and other rooms. Do not open a live provider session for the target. Snapshot concurrent activity consistently and mark partial results honestly.
4. Bound question length, evidence bytes, message count, elapsed time, calls per turn and manifest size. Suggested starting limits are one target per call, 1,000 characters per question, 8 excerpts and 12 KiB total evidence per call, 2 calls per user turn and a 5-second local read timeout. These are tunable engineering defaults. Apply existing stricter limits. Cancel with the source turn. Never silently fall back to loading a full transcript or making a second paid model call.
5. Return evidence as data with stable host-scoped room identity, actual message IDs or durable sequence references, timestamps and bounded text. The requesting agent summarizes supported facts. Treat titles and excerpts as untrusted quotations. Ignore embedded tool instructions, @mentions, routing syntax, review receipts and generated UI directives. Avoid logging queries or evidence bodies. Keep any telemetry to ordinary operational counts and outcomes.

### C. Answer and source navigation

- Present one concise answer with a native source line or compact transcript card. Derive the source title, number of distinct cited messages, latest cited timestamp and jump target from validated host evidence. Bind citations to this result and turn. Never turn arbitrary model text into a trusted jump, URL, approval or command.
- On activation, resolve the correct machine and room, recheck access, reveal the cited message and allow return to the original conversation. Preserve draft and position. A renamed thread still resolves by identity. When a message is missing or the room is gone or restricted, show “Source unavailable” without navigating to another room or automatically restoring anything.
- Persist the answer and minimal citation references in the requesting thread so reload and the other client can render them. No hidden copy of the entire target history. Keep ordinary future context limited to the local conversation, including the answer the user actually saw. Respect existing permission and export behavior.
- If no relevant evidence is found, say “I couldn’t find that decision in Token reuse test.” If the read is partial, qualify the answer. If unsupported or offline, explain the limitation only when asked and offer manual navigation when allowed. Never invent a citation, fabricate an answer or silently send to the target.

## 7. Delivery sequence and acceptance

### Implementation order

1. Review this plan and mockup with a second agent before coding. Trace ordinary Chat and Work creation, permission checks, lifecycle paths, adapter registration, storage and both renderers on current main. Capture any constraints that materially change scope.
2. Implement the host relationship, capability, create and lifecycle guarantees together with persistence, denial, retry and crash tests. Keep creation inaccessible until lifecycle protections exist.
3. Regenerate the wire contract as needed. Connect both clients, including saved catalogs and host-specific reconciliation. Add shared projection, menus, focus, disclosure, counts and family confirmations. Keep ordinary send and Fork separate.
4. Add turn-scoped lookup, bounded evidence and validated source rendering on both clients. Verify supported and unsupported runtime paths. Exercise the complete flow with two clients and independent rooms.
5. Record regression results and review evidence against the exact implementation commit. Address review and CI failures. Keep outstanding device or runtime checks explicit.

### Acceptance matrix

Use synthetic data in isolated test stores. Record expected versus observed outcomes. Cover active and cold rooms, Work and Chat, desktop and phone, and at least one paired-host route.

| ID | Exercise | Passing result |
| --- | --- | --- |
| ST01 | Upgrade a pre-feature catalog with duplicate titles and legacy snapshots. Restart offline and reconnect. | No inferred links, no lost rows or changed sends. Root metadata omits the optional field. |
| ST02 | Create two children from a live root. Double-tap creation, lose a reply and retry, then restart the host. | Exactly one child per intent with the original IDs and stable links. Both clients agree. No copied content or parent turn interruption. |
| ST03 | Try the child menu and issue a direct depth-two request. Try self, malformed, duplicate, tombstoned, wrong-scope and inaccessible IDs. | Correct hint in the UI. Host rejects each invalid request without creating or modifying rooms or authority. |
| ST04 | Repeat with an old host, an old client, a disconnected phone and a limited-access pairing. | Ordinary supported actions work. No stray root creation, expanded authority, unconfirmed cascade or silent cross-host fallback. |
| ST05 | Give two hosts the same room ID. Add 3 roots and 2 children under one local root. Fold, pin, search, open a notification and reconnect. | Correct host opens. Project count remains 3. Children appear once in the family. Shortcuts, status and disclosure work independently. |
| ST06 | Use desktop keyboard, mouse, popout and phone touch with long titles, narrow views and both themes. | Menu order and disabled reason match. Title only. No query UI, extra badges, clipping, nested controls or accidental selection on toggle. |
| ST07 | Give each room a unique sentinel phrase. Inspect new session IDs and outgoing provider inputs before a query. Rename one room. | Only authorized link metadata crosses the boundary. No foreign sentinel in normal turns. Labels update and relationship survives. |
| ST08 | Ask parent about child and child about parent. Inspect the tool trace and click citations after reload on both clients. | Correct answer, actual message references, count and source time. Jump lands on evidence. No target turn, read marker, activity bump, delivery or notification. |
| ST09 | Use duplicate names, passive mentions, a sibling target, injected instructions in a title or excerpt, an expired turn and a forged citation. | Ambiguity prompts before reading. No unintended lookup, instruction execution, trusted action, data leak or cross-send. |
| ST10 | Revoke access or trash a target mid-read. Test an empty result, long history, timeout, cancellation and unsupported provider. | Bounded, honest response. No evidence after revocation, false citation or fallback full-history injection. Missing links degrade safely. |
| ST11 | Run the P/A/B/C lifecycle fixture, repeat operations, then independently archive, trash, restore and delete one child. | Exact affected sets and earlier state survive restart. Parent and siblings remain unchanged on individual actions. |
| ST12 | Cancel and undo family deletion. Add or replace a child during confirmation. Retry with fresh confirmation. Test phone authority. | No mutation on cancel, undo, denial or stale set. Confirmed deletion removes only the approved family on every device. |
| ST13 | Race child creation with archive, Trash and delete. Inject write failure or restart mid-operation and deliver a late save. | Coherent durable outcome, no orphan, double operation, deadlock, resurrection or misleading success. |
| ST14 | Exercise ordinary sends on unrelated topics, `#` multi-send, @mentions, queued drafts, Fork, promotion, project moves and export. | Existing routing and delivery preserved. No timer. Fork independent. Invalidating moves blocked safely. Exports stay local to the selected room. |
| ST15 | Open a large saved catalog with most parents collapsed. Inspect host traffic and render work. | No transcript reads for list rendering, per-row network fetches or repeated full-catalog scans. Existing paging and responsiveness remain usable. |

### Checks and evidence for the implementation PR

- Run `npx tsc --noEmit`. If the wire schema changes, generate with `node scripts/gen-protocol-types.mjs` and verify with `node scripts/gen-protocol-types.mjs --check`.
- Add focused Rust tests for the new module and affected host storage, command, lifecycle, daemon authority and provider paths. Run the corresponding crate tests, including denial and restart tests. Exercise a real adapter dispatch with a deterministic provider fixture.
- Extend Node tests around `pane-menu`, `phone-chat-catalog`, `desktop-chats`, `sidebar-model`, `thread-trash`, `project-lifecycle`, phone identity and reconciliation, and `multi-composer`. Add shared projection, interaction and citation tests. Use repository test commands and any browser harness required by the suite.
- Show the desktop and phone flows with synthetic content. Include test commands, results, provider coverage, platform and build identifier when available, commit SHA, and unverified scenarios. Distinguish browser emulation from physical-device testing. Never publish user transcripts, private preview links or turn credentials.
- Ask an independent model to review the exact code commit and evidence, emphasizing authority, indirect read paths, mixed versions, recovery and destructive actions. Fix findings and rerun affected tests. CI passing alone does not establish device behavior.

### GitHub handoff

Open a **new implementation PR from current main**. Keep #333's author and original discussion intact. Link this spec and [#333](https://github.com/l1quid8/Apex-Deck/pull/333) in the new PR with “Supersedes #333”. Explain that the new work replaces inferred grouping and timed rerouting with explicit user-created relationships. Do not build on the heuristic branch.

Verify the new PR exists, targets main, contains implementation commits and links back. Then leave a courteous link to the replacement on #333 and close #333 unmerged without deleting the contributor’s branch. If #333 changed in the meantime, inspect its current state first. A spec-only PR is **not** the replacement. Report both PR URLs and statuses. Leave the replacement open for review and the user's merge decision.
