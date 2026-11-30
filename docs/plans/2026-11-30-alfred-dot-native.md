# Alfred, Dot-style, in the real iPhone app — build plan

Written 2026-11-30 by Jigga. Status: **awaiting Null's plan review. No code yet.**

## What the user should see when it works

On the iPhone, Alfred has his own bottom tab that looks and behaves like the v39 canvas: menu left, his real avatar and name centred, Call right, Dot-style bubbles, today's message box unchanged, and his avatar opens the Dot-style menu (browser, Computers, Edit, memory, start screen, Pause).

## Source of truth

- Design: Alfred Dot canvas v39 (`mockups/alfred-dot-review-2026-11-27/` in the main checkout, untracked; `canvas-source/*.dc.html`, `boards/R13-*.png`, `side-by-side/25-round13.png`). Notes `rebuild`, `kept`, `qa`, `memory`, `callkb` in `canvas-source/canvas.json` list every decision.
- Real UI to build from: `src/phone/PhoneApp.tsx`, `src/phone/phone.css`, `src/ApexAgentAll.tsx` (today's Alfred chat, opened as the `personalOpen` overlay), `src/PersonalPanels.tsx` (memory + rules), `src/phone/VoiceCall.tsx` + `voice-call.css` (call in the box), `src/QuestionForm.tsx` (question card).

## The one architectural rule

**The canvas is a prototype; the Host is the engine.** Rounds 5–13 spent most of their effort making a localStorage fake behave like the Host (settle windows, Web Locks, claimOnce, session expiry, posting records). None of that is ported. Every decision, queue, Stop/Resume, delivery and answer goes through the Host paths that already exist (question settlement, `src/turnQueue.ts`, PR #118/#119 participant hold). The phone build is presentation plus routing. If a board needs a behaviour the Host doesn't have, it becomes a separate Host slice, not phone-side state.

## Slices (one PR each, in order)

| # | Slice | Boards | New Host work? |
|---|---|---|---|
| 1 | **Alfred tab + Dot chrome.** Add `alfred` to the phone `Tab` type and tab bar; render today's `ApexAgentAll phone` inside a Dot shell instead of the `personalOpen` overlay. Header: round glass Menu (left), avatar + name pill top-centre with the chat blurring under it, round Call (right). Bubbles: dark grey for Alfred, mint-to-cyan pill for you with "Seen", no tails, day/time dividers. Message box **unchanged** (round +, TL;DR pill, mic when empty, Send when typed). Keyboard up hides the tab bar (existing `:root[data-keyboard]`). Every control in the canvas `kept` note stays: live work steps, "N steps", Next steps line, Plan chip, quotes, @ picker, Queue for…, in-call strip. Old entry points to the overlay (Agents/Tasks) open the tab instead. | 1, 12 | No |
| 2 | **Avatar menu.** Glass dropdown from the avatar: Alfred's browser (opens today's browser view), Computers (collapsed; expands to real hosts with reachability, from the session host list), Edit Alfred (today's `AssistantEditor`), Alfred's memory (slice 3), Set as start screen (phone-local setting, opens the app on the Alfred tab), Pause. No Delete. | 2, 3 | Pause: **check first** (see Open questions) |
| 3 | **Memory screen.** Full-screen view over the chat, two sections — What he remembers / How he handles work — re-hosting `PersonalPanels` memory and rules panels as-is. Back returns to the chat with the draft intact. | 10 | No |
| 4 | **Call in the header.** Header Call starts today's `VoiceCall` for Alfred's room; the box turns into the existing call pill (Mute · wave + clock · End). End returns to the same chat and draft. | 11 | No |
| 5 | **Continuity.** Alfred's check-in links open the thread at the pending question with today's question card; Back returns to Alfred with the draft. A lock-screen notification that lands on the question. | 6–9 | **Yes** — background push is not built (`apex-push` crate missing, see memory). Separate plan. |

Slices 1–4 are UI-only and can ship one at a time. Slice 5 waits for its own plan.

## Out of scope

- Any port of canvas storage, lock or settle logic.
- Mac app changes. The canvas is iPhone-only; the Mac keeps today's Alfred pane.
- Changing the TL;DR pill or the message box (Tyler kept it as-is on 2026-11-27).

## Tests and evidence per slice

- Unit/DOM tests next to the touched components; `npx tsc --noEmit`; existing phone tests.
- Screenshot the real phone build (Deck Phone tab simulator, `"$APEX_DECK_BIN" phone help`) at iPhone 16 Pro size against a throwaway daemon, side by side with the matching `boards/R13-*.png`. Real-UI DOM, no hand styling.
- Slice 1 checklist: tab opens Alfred; draft survives tab switches and app relaunch; keyboard up hides tab bar and keeps the newest reply in view; every `kept` control is present; Face ID relaunch still lands on the chosen start screen.
- Review: Null reviews this plan; Mythos (different model) reviews each PR.

## Open questions (Null: please check these against the code)

1. Does the Host have an assistant-level Pause? If not, slice 2 ships without Pause and Pause becomes a Host follow-up.
2. Is reusing `ApexAgentAll phone` inside a tab safe (it assumes an overlay with `onClose`), or should slice 1 extract the chat body first?
3. Anything in the canvas `kept` list that `ApexAgentAll phone` doesn't render today?

## Owners

Jigga: plan and integration. Null (+ three Luna agents): implementation, one slice per PR. Mythos: independent review of each PR. Wiseup2Riseup: tests each build on the iPhone.
