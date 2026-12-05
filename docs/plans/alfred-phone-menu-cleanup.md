# Alfred phone ☰ cleanup — build plan (rev 2)

Date: 2026-12-05. Mock-up: `mockups/alfred-menu-cleanup-2026-12-05-v2.html` (private Tailscale `/alfred-menu-cleanup/v2/`).
Decisions (l1quid8): layout **A — 4 items** (Tasks, Notifications, Scheduled, Costs). Both Tasks doors open **one all-assistants list** that shows who owns each task, read the **same count**, and **Back returns to where you came from**.
Reviews: Gayble (mock-up), asstra (plan rev 1 → this revision).

**What l1quid8 should see when it works:** on the iPhone, Alfred's ☰ shows four items with counts; the ☰ button carries an amber dot when something needs them; ☰ → Tasks and More → Tasks open the same list with the same number; Back from that list returns to Alfred or More, whichever you came from, with any unsent Alfred draft still there; Scheduled, Costs, Rules and Connections each open a phone screen with one back arrow, and the full-screen desktop panel never opens on the phone.

Scope: phone only. Desktop ⋯ menu and desktop panel unchanged.

## Current code (facts)

- Phone ☰: `src/ApexAgentAll.tsx` (`phoneTab` header). Tasks/Notifications switch the in-chat `view`; then the shared `assistantMenuItems` adds Activity, Scheduled, Memory, Rules, Assistant settings, Costs, Connections (all via `openPanel` → `PersonalPanels`, the 9-tab desktop panel), Pause, and one "Watch …" row per workspace. The phone caller passes `onSetUp={() => {}}`, so those Watch rows do nothing. It passes no `onClear`, `onCustomize` or `onHide`, so Clear conversation, Quiet hours and Hide never show on the phone.
- The composer Tools button also opens the desktop panel (`setPanelOpen('connections')`).
- Two Tasks counts: ☰ uses `needsCount` (in-chat rows grouped `needsYou`); the More tile uses `taskRows.filter(group === 'waiting')` from `collectPhoneTasks` (`PhoneApp.tsx`). Different sources → the "1 needs you" vs "Nothing needs you" mismatch.
- The phone Tasks tab (`PhoneTasks` → `WorkspaceTasks`) already lists every assistant's tasks and shows `assistantName` on each row and in the detail. Its header Back is hard-wired to More.
- Edit Alfred Dev (`AssistantEditor` in `PhoneAssistantEditor`) opens Rules/Connections/Schedules/Notices as embedded sub-views inside the sheet, not the desktop panel. Those routes already work on the phone.
- Alfred's task-aware chat (open a task from a message, compose a follow-up in that task's context) runs through `openTask` / `onOpenProjectTask` and the in-chat tasks view. It is separate from the ☰ item.

## PR 1 — menu, one Tasks list, dot, phone screens

1. **One Tasks list, one count.** `PhoneApp` passes `phoneTasks={ count, onOpen }` to Alfred's `ApexAgentAll`. `count` is the same `waiting` count the More tile reads. ☰ → Tasks calls `onOpen`, which opens the phone Tasks tab (all assistants, owner on each row). Only the ☰ destination changes: `openTask`, `onOpenProjectTask` and task-context follow-ups are untouched. Desktop and tests that don't pass `phoneTasks` keep the in-chat view.
2. **Back returns to the origin.** A `tasksReturn` ref in `PhoneApp` records `alfred` or `more` when Tasks opens; the Tasks header Back is labelled and routed from it. Alfred's composer draft lives in the per-assistant draft store, so it survives the round trip.
3. **Phone ☰ = 4 items** (plus "Set up assistant" before setup): Tasks · Notifications · Scheduled · Costs with right-aligned counts, amber when Tasks needs you. The phone header no longer renders `assistantMenuItems`, which drops Activity, Memory, Rules, Assistant settings, Connections, Pause and the dead Watch rows. Clear/Quiet hours/Hide are not added anywhere (the phone never had them).
4. **Amber dot on the ☰ button** when `count > 0`, the same token as the More tab dot, with the count in the button's label for VoiceOver.
5. **No desktop panel on the phone.** On `phoneTab`, every `panelOpen` renders a phone screen (`AlfredPanelScreen`: one section, one back arrow, title; same dialog shell as Memory) instead of `.apex-agent-panels-sheet`. This covers Scheduled and Costs from ☰, Connections from the composer Tools button, and Rules/Connections/Activity from any future caller, so the replacement routes exist before the trap is closed. Memory keeps its own screen.
6. **Costs phone layout.** Today and Last 7 days as two figures; rows grouped by day; priced rows read "Reply · 12:16 AM" with the provider name; unknown-cost entries fold into one line per day ("3 replies, cost not reported"). The cost record has no model field, only the endpoint, so the row shows the provider derived from the endpoint host (Anthropic, OpenAI, …) or the host itself. Model names need a daemon field; flagged, not in this PR.

## PR 2 — Edit Alfred Dev

Move "Tools & rules" to the top as full-width rows (Rules, Connections). Rules leaves Memory's "How he handles work" tab on the phone. Remove Notices (☰ → Notifications covers it). Remove Schedules only once ☰ → Scheduled has every control the embedded view has (it renders the same `scheduledView`, so it does) — l1quid8 to confirm.

## PR 3 — Stop on the delegated working line (own PR)

Keep "‹agent› is working… · Stop" under Alfred's reply after a hand-off. Reuse the handoff pill's existing Stop (task id + expected revision). Tests: two simultaneous jobs, stop one, the other continues; a job that finishes between render and tap fails cleanly. Plain stop, never in the composer row. Pause stays only in the avatar menu.

## PR 4 — readable task titles · PR 5 — ••• message row

Titles ship in the **same user-test build** as PR 1 (Tasks becomes ☰ item 1), as a separate PR. The ••• row (mock-up section 7) is independent.

## Tests (PR 1)

- Component: phone ☰ renders exactly Tasks, Notifications, Scheduled, Costs; ☰ Tasks calls `onOpen` and shows the shared count; dot present iff count > 0; no `.apex-agent-panels-sheet` on the phone for Scheduled/Costs/composer Tools; desktop ⋯ menu labels unchanged.
- Unit: Costs grouping (N unknown → one line per day; provider from endpoint).
- `npx tsc --noEmit`, `npm test`.
- Live (WebDriverAgent, iPhone simulator, throwaway daemon with **two assistants**): only the second assistant has a waiting task → ☰ shows 1, More shows 1, ☰ → Tasks shows it with its owner; Back → Alfred with an unsent draft intact; More → Tasks → Back → More; open a task from an Alfred message and send a follow-up that reaches the same task; Scheduled/Costs open phone screens with a working back arrow.

## Open

- Model names in Costs need a daemon field (PR 1 shows provider only).
- Schedules removal from Edit Alfred Dev (PR 2) awaits l1quid8.
- The Mac sidebar's "1 needs you" source is still untraced.
