# Unified Computer Use

Unified Computer Use lets Deck bots read and control granted Mac applications through one bundled, signed helper. It uses your existing model connections; there is no separate agent desktop or model subscription to install.

## Setup

1. Open **Settings → Machines → Computer use** and enable it.
2. Choose **Open Unified Computer Use**. Grant that exact helper Accessibility and Input Monitoring in macOS when requested. Screenshots also need Screen Recording. macOS may require quitting and reopening the helper after a grant.
3. Use an API, Claude Code or Codex bot with tools enabled in a Work thread. Ask it to use `apex-computer`, request an app by its bundle identifier, read the screen, and act on a fresh observation. Approve the requested app in the helper's native dialog. For a first task: “Open TextEdit, create a new document and type Hello Tyler. Do not save it.”
4. There is no per-bot switch: every supported bot in a Work thread can ask for these tools, including API, Claude, Codex and Muse bots. For API models, Deck sends approved screenshots unless the provider’s model list says the model takes no images, the same rule as an attached image. If the server then refuses a picture, Deck swaps it for a note, retries once, and keeps screenshots off for the rest of that reply. A bot without image support shows a notice in its work steps when it uses these tools, and carries on with accessibility text.

## App access

The helper asks before a bot first uses an app. **Allow Once** ends with that bot's turn. **Allow Agent in This Thread** lets that bot keep using the app in this thread, including on follow-up turns, with no more prompts. It is held in memory for that agent and thread only, and the app's identity is rechecked on every request and action. Other bots in the same thread still ask separately. A read-only approval does not cover a turn that can control the app. Stopping that bot, removing it, or changing its access clears only that bot's remembered approvals without disrupting other bots in the thread; stopping the whole thread, switching App permissions to **Ask for each app**, turning on Plan, closing the thread, turning the feature off, and restarting Deck's service or the helper clear every bot's approvals.

The helper ships inside `Apex Deck.app/Contents/Resources/Unified Computer Use.app`. Approve the copy inside the installed Deck application, rather than an older prototype or a source-tree build. The macOS permission-list name is **Unified Computer Use**. Changing from the earlier Spike app requires new grants; the old app's grants do not establish permission for this one.

## Share selected TextEdit text with a paired Alfred

On a Mac already linked through Alfred’s folder settings, keep the packaged Deck app and Unified Computer Use helper running with Accessibility enabled. Compatible versions show a TextEdit tip in the folder settings. The link routes requests to this Mac. Each selection needs separate approval, even if you enabled **Skip prompts for Full-access agents**.

1. In the paired Alfred chat, ask “Summarize the text I selected in TextEdit on my Mac.” Check the machine and choose **Allow once**. You have 30 seconds to finish on that Mac.
2. Bring TextEdit to the front, select one short excerpt of up to 512 UTF-8 bytes, then choose **Preview on this Mac**. The helper reads the selection locally. Large or unsupported selections may require a shorter excerpt.
3. Check the exact text, assistant and paired host. **Send once** saves the excerpt with the task on that host. Its configured AI provider may process it. Use **Stop** to cancel before sending.

A changed selection or window, a locked Mac, a lost link or an expired review ends the request. Ask again to try a new selection. This action never opens an app, edits a document, takes a screenshot or uses the clipboard.

## App permissions

**Settings → Machines → Computer use → App permissions** is one choice for the whole Mac:

- **Ask for each app** (the default): the helper shows its approval card before an agent first uses an app.
- **Skip prompts for Full-access agents**: asks you to confirm once. After that, an agent on Full access:
  - opens and controls any Mac app without the approval card, in every Work thread it joins;
  - can send Cmd and Control shortcuts: the helper brings the app to the front first. Quit (Cmd-Q and variants) and Force Quit stay blocked.

Agents on Read-only, Ask or Edit access always ask, whichever choice is set. There is no per-agent switch. A turn already running when you choose Skip keeps asking until its next turn. Choosing **Ask for each app** takes effect at once: it ends every computer-use turn and forgets every thread's "allow for this thread" approvals. If that change can't be saved, it still applies now and Settings warns that it may switch back after a restart.

The choice is kept when you turn Unified Computer Use off and on, and across restarts. While prompts are skipped, the menu bar icon shows a dot and its tooltip reads "app prompts skipped".

The same choice exists on Windows. There the helper has no allow-once card to fall back on, so a Full-access turn with prompts skipped simply takes the app: it is focused when that is unambiguous and its windows are used without asking. Every other access level still asks, one Windows dialog per app. Password fields the helper recognizes stay protected and Plan stays read-only, but no app or sign-in window is blocked by name. Windows has no menu bar icon, so the tray only offers Stop for the turn.

No app is blocked by name: with prompts skipped, that includes System Settings, Keychain, Passwords and sign-in windows. These still apply: password fields the helper recognizes, app identity checks, Plan staying read-only, and macOS's own Accessibility and Screen Recording permissions. Changing an agent's access applies after its current reply finishes and clears its remembered app grants before its next turn; pressing Stop cuts off a running reply at once. Personal assistants keep their own Full-trust setting.

Every bot also benefits from two reliability changes: a call that arrives while another bot's action is running now waits up to eight seconds instead of failing with `action_busy`, and a screen reading that is too large is cut at a line boundary instead of failing with `engine_output_too_large`.

## Keep working while I'm away

Agents stop using the computer when your Mac locks. To let Full-access agents with prompts skipped keep going while you step away, choose **Keep Working While I'm Away** from the Unified Computer Use menu bar icon and confirm. It can only be turned on there, on the Mac itself, never from Deck's settings, your phone or remote access. Deck's settings show whether it is on.

While it is on and at least one such agent has a turn running:

- the Mac does not lock or sleep its display when idle;
- after 5 minutes with no keyboard or mouse input, a black shield covers every display (hidden from screen sharing and screenshots);
- any keyboard or mouse input while the shield is up locks the Mac at once, the same way **Lock Screen** does. If macOS refuses the lock, the shield stays until you confirm with Touch ID or your password, and no new computer-use turn starts until then;
- when the last such turn ends, the Mac locks if the shield was up, and normal idle locking resumes.

Before the shield goes up, the desktop is unlocked as it would be before your normal idle lock. If you lock the Mac yourself (Control-Command-Q, the lid, the menu), bots stop as usual; resuming work on a locked Mac is a separate, later feature. Nothing is installed in macOS: there is no authorization plug-in or root service. Apps whose windows are covered may refresh web content more slowly, as with any covered window.

## Request it with !

In a Work thread, type `!` and select **Unified Computer Use**, or send
`!unified-computer-use Open TextEdit and type hello.` The existing tool picker
adds the token for you. This requests the bundled desktop tools from the addressed
bot; it does not enable the feature or grant app permissions. If the
feature is off, Deck explains which setting to change before sending.
The older `!apex-computer` spelling is also recognized.

## Models and apps

The native engine is model-neutral. API models need reliable tool calling, and screenshot use needs image input. Claude Code and Codex receive the same tool server through their existing Deck adapters. Gemini, Grok and custom CLI bots do not receive the native capability in this release. Talk-only Chat rooms and personal-assistant text-only inference also do not receive it.

`apex-computer` and `apex_computer` are reserved server names. An existing HTTP MCP server with either name can prevent Codex from starting; rename that external server if Codex reports a transport conflict. Deck does not fall back to trusting that server.

Text-only notice: **This model can’t read screenshots and relies on accessibility text. Some controls may be missing or interpreted incorrectly, making computer use less reliable.**

App coverage depends on the application's accessibility support. A successful package or unit test does not establish that every app or model works. Screenshots are bounded, in-memory captures of the granted app's selected window, not continuous screen recording.

## Permissions and stopping

Reading requires an app grant too. Read-only and Plan turns cannot open, focus or mutate an app. Control permissions belong to the bot's current host-authorized turn; an old background worker cannot reuse its token in a later turn. A disconnected or ended turn loses its capability.

Only one bot controls the desktop at a time. Actions use observations tied to the app and retained native controls. If the screen changes or you use the keyboard or mouse, the bot must observe again. A refusal does not return screen content.

There are two ways to stop. To stop one agent, stop its output with the normal thread Stop button: that ends its computer use, reads as well as input. To stop everything, switch **Enable Unified Computer Use** off in Settings. Quitting the helper from its menu bar icon ends the turns running at that moment but is not an off switch: the next reply that needs the computer opens the helper again. Nothing stays stopped: there is no Resume, and the next message starts a new turn. If switching off can't be saved, it still applies now and Settings warns that it may switch back on after a restart. System permission/security applications, password fields and the controller's own surfaces are protected. This is not a sandbox against an unrestricted shell running as your macOS user.

## Privacy

The helper builds observations and screenshots in memory. It does not use upstream's disk-backed refmaps, screenshot temporary files or clipboard helpers. Deck redacts computer tool arguments/results from its work feed, approval details and provider diagnostics.

App content is still sent to the model you chose, including its cloud provider. Claude/Codex transcripts and the model's own replies may retain or repeat content. Grant only the apps appropriate to the task.

## Dependency and optional decisions helper

Native apps no longer go through an embedded accessibility engine. The helper reads a window as a bounded list of numbered elements with frames (`read_screen`), captures the window itself (`get_screenshot`), and acts with the real mouse and keyboard: `click`, `click_point` (left, right or middle, up to a triple click), `drag`, `scroll`, `type_text` and `press_key`. These run in the background by default: events go straight to the app's process through macOS's private SkyLight functions (the method Cua Driver uses), so the person's pointer, keyboard and front app stay theirs. If the app pulls itself forward anyway, as Chromium does on Cmd-T, the reply says so and the person's app is put back in front. An agent can pass `foreground: true` on an action to bring the app forward and use the real pointer and keyboard; touching them then stops the action. Background never falls back to foreground on its own: if it can't run (minimized window, hidden app, SkyLight unavailable) the action is refused with a reason. No app is blocked by name; below Full access an agent cannot click the helper's own permission prompts. Deck's background browser keeps its element tools unchanged. See `docs/plans/2026-11-28-ucu-lean-native.md`.

Window choice: `read_screen`, `get_screenshot` and `get_app_state` take an optional `window_id`, either the `w-N` number `list_windows` prints or the plain number a screenshot prints. A named window that has closed, or a number belonging to another app, is refused with `window_not_found` rather than quietly swapped for another window of the same app. Captures include the window's own child windows, so a dropdown, sheet or popover appears the way it does on screen. A sheet, dialog or popover the window shows is read even when another process owns its controls, because macOS runs Open and Save panels and app extensions in XPC services of their own; anything else with a foreign process ID is still another app's surface and is skipped. Actions on those controls are allowed through the same ancestry rule, which permits exactly one process change and only across such a surface.

### Single-line replacement on macOS

ApexDriver is the helper's internal engine for the UCU action `enter_text(snapshot, element, text, submit=false)`. It works with a fresh, numbered `AXTextField` from a granted Mac app, including a browser running as a Mac app. Deck's own background browser uses its existing tools. This is a write with the usual approvals. Approval text discloses a possible focus click and whether Return was requested. It omits the input.

- Send one nonempty line up to 512 UTF-16 units. Longer input is refused before focus or selection changes. The eight-second deadline still applies. If an app stalls during delivery, the field can contain a partial edit. Tabs, line breaks, secure fields, cross-process fields and graphemes longer than one 16-unit event are refused.
- ApexDriver checks the saved value and requests focus through Accessibility. A new Electron or Chromium window can report focus on the field while the app reports no focused window or element. Only in that case, after a short wait, ApexDriver can send one background click to the same field. The app must still report both destinations absent and its hit test must identify the exact field. A different destination or failed hit test prevents the click. The keyboard stays idle until the app confirms the exact window and field. A posted click is reported as `focus_click=posted` even if subsequent verification fails.
- During this action, macOS focus, value and selection notifications wake the verifier. It also checks every 20 ms if notifications are missing. The observer ends with the action. No frames or field values stream to a model.
- ApexDriver selects the whole value through Accessibility. It verifies focus, selection and subsequent text before continuing with each background keyboard event. A missing keyboard authentication facility, changed window, takeover, cancellation or an unverifiable edit stops the action. There is no foreground fallback.
- `field=verified` describes the exact field readback and caret only. With explicit `submit=true`, `return=posted submission=unknown` means the agent must check the actual destination or application result. Never repeat an uncertain action automatically. An already matching field does not trigger Return. Read the window again before continuing.

Run `computer-helper/spike/scripts/benchmark-typing.sh` on an unlocked Mac with Accessibility and Input Monitoring access. It builds a disposable, uniquely identified AppKit and SwiftUI fixture, grants the in-process test server only that app and exercises background actions. No installed helper or user app is targeted. Use `APEX_TYPING_TRIALS=1` for a smoke run or leave the default of ten trials per method and field.

Each trial starts with a fresh read and a focus check outside the timer. The focused comparison uses `set_value` plus Return, Cmd-A plus `type_text` ending in a newline, and `enter_text` with submit. A separate 512-unit trial starts with the other field focused, so the timed action must acquire focus. Set `APEX_TYPING_LIMIT_ONLY=1` to run just these trials. These local timings exclude model latency. The fixture does not exercise browser autocomplete, React or Electron.

The fixture reports the field name, digest and monotonic time from the actual submit handler. The benchmark counts exactly one matching submission, duplicate trials and two median latencies in milliseconds for correct trials. `submit_p50_ms` measures time to the application callback. `tool_p50_ms` measures time until the tool sequence returns, including its own observation waits. `tool_max_ms` reports the slowest correct trial. The maximum-length test fails if the helper refuses the action or the app receives anything other than one matching submission. Check the BENCH lines for the focused comparison.

### Direct writes and combined reads

`set_value` writes into a numbered field from `read_screen` with `AXSetValue`: no pointer, no keystrokes, and no need for the app to be in front. Password fields never take it, a control that won't accept a value is refused with `attribute_not_settable` so the agent can fall back to `type_text`, and the reply says whether the field reads the value back. `get_app_state` does a reading and a capture in one call: naming an app asks for the grant exactly as `request_app` does, and a minimized window or missing Screen Recording returns the reading with a `screenshot_unavailable` note instead of no answer at all. A model Deck has marked as unable to read images is sent the same call with `include_screenshot: false`, so it still gets the accessibility tree.

Upstream JEV/CLEF decision automation is optional and is not enabled in this release. Its `scripts/jev/policy.mjs` accepts `TYPESAFE_BASE_URL` and `TYPESAFE_MODEL`, but sends a structured decisions protocol. A generic OpenAI-compatible chat endpoint does not imply compatibility. The normal Deck tools require no extra decisions connector or credentials.

## Release verification

The release handoff records the exact commit, DMG hash, signature results, focused checks and any native behaviors not exercised on the final packaged helper. The DMG includes the app and a native upgrade installer. Use the included installer to update the protected application, backend and provenance service together; dragging only the app does not update an existing protected service. Installing or replacing the running Deck is a separate human action; packaging does not alter it.
