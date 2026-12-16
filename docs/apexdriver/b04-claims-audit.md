# B04 (first half): what Unified Computer Use promises, checked against the code

Wiseup2Riseup, this is a read-only audit. It takes every promise the product makes about Unified Computer Use (UCU), to people and to agents, and checks it against what the helper and the adapters actually do.

## Summary

Most promises hold. App grants, Stop, identity checks, the eight-second wait and away mode all match the code. Three promises are wrong: Cmd and Control shortcuts are not brought to the front first, no app is protected by name (System Settings, Keychain and Passwords are not blocked), and a reading is not invalidated by the person's own input except for `enter_text`.

| Verdict | Count |
|---|---|
| Confirmed | 41 |
| Contradicted | 6 |
| Conditional | 9 |
| Unverified | 8 |

Scope and method:

- Line numbers are from this worktree (branch `feat/apexdriver-pr0-baseline`, with the uncommitted PR 0 trace hooks in `Server.swift` and `Input.swift`). `git diff` shows those hooks only wrap existing calls; no behaviour in this audit depends on them.
- Short names: `D` = `docs/unified-computer-use.md`, `S` = `src/ComputerUseSettings.tsx`, `Srv` = `computer-helper/spike/Sources/SpikeApp/Server.swift`, `In` = `Sources/SpikeApp/Input.swift`, `TR` = `Sources/SpikeApp/TurnRegistry.swift`, `AX` = `Sources/SpikeApp/AX.swift`, `Core` = `Sources/SpikeCore/Core.swift`, `AC` = `Sources/SpikeCore/ActionCheck.swift`, `L` = `Sources/SpikeCore/Latch.swift`, `AM` = `Sources/SpikeApp/AwayMode.swift`, `main` = `Sources/SpikeApp/main.swift`, `CH` = `crates/apex-host/src/computer.rs`, `AT` = `crates/apex-adapters/src/api_tools/mod.rs`. Every helper path is under `computer-helper/spike/`.
- Left out on purpose, because they are not helper behaviour: cursor-overlay styling strings (S 311-389), model and screenshot routing for API providers (D 10, D 59-63, S 399-400), the Windows strings (S 275, S 283), JEV/CLEF (D 107) and the release notes (D 111).
- There is no `Sources/SpikeApp/Latch.swift`. The latch lives only in `Sources/SpikeCore/Latch.swift`.

## Promise table

| # | Promise (exact wording, source) | What the code does | Verdict |
|---|---|---|---|
| 1 | "**Allow Once** ends with that bot's turn." (D:14) | A once grant goes into the turn's own `grants` (TR:116). `end` deletes the turn (TR:112). `identity` looks there first (TR:140). | **Confirmed** |
| 2 | "**Allow for This Work Thread** lets every supported bot in that thread use the app, including on follow-up turns, with no more prompts." (D:14) | A thread grant is stored per thread under the daemon's `grantScope` (TR:117-118). Any turn in that thread with the same scope finds it (TR:141-144). | **Confirmed** |
| 3 | "It is held in memory for that thread only, and the app's identity is rechecked on every request and action." (D:14) | The grants are an in-memory dictionary (TR:41). Every call except `list_apps` runs `checkProofHost`, which revalidates signature and path (Srv:568, Srv:58-67, TR:324-350). Window reads and `verify` call `verifyIdentity` as well (Srv:301-305, AX:441, AX:531). | **Confirmed** |
| 4 | "A read-only approval does not cover a turn that can control the app." (D:14) | A thread grant records `control` (TR:118) and is refused to a controlling turn unless it was given with control (TR:142-143). | **Confirmed** |
| 5 | "Stopping the agent's output, switching App permissions to **Ask for each app**, revoking access (...) all clear it." (D:14) | Stop calls `revoke(thread, participant)` (`crates/apex-host/src/host.rs:2856`). That bumps the whole thread's generation (CH:277-280), so the scope changes (CH:271-272). The next registration replaces the thread's grants (TR:73), and old grants no longer match (TR:142). Ask revokes everything (CH:330-334). | **Confirmed** |
| 6 | "...and restarting Deck's service or the helper all clear it." (D:14) | Helper restart: grants live only in memory (TR:41). Service restart: the scope includes `self.instance` (CH:271-272), but I did not open where `instance` is made. Test: restart the service, then confirm a follow-up turn in the same thread is prompted again. | **Unverified** |
| 7 | "After that, an agent on Full access: opens and controls any Mac app without the approval card, in every Work thread it joins" (D:23-24); "Any agent with Full access can open and control Mac apps without asking first, including typing, shortcuts and clicks." (S:296) | Only turns registered after Skip was chosen carry `promptFree` (CH:38-40, CH:561; TR:63-64). Those skip the card (TR:125-131). "Any Mac app" includes the helper itself (Core:82-89). "Confirm once" exists only in the Settings UI (S:291-301). A paired phone may also send `ComputerSetAppPrompts` (`crates/apex-daemon/src/authority.rs:157`); I did not check whether the phone asks for confirmation. | **Conditional**: only for turns that start after Skip is saved |
| 8 | "can send Cmd and Control shortcuts: the helper brings the app to the front first." (D:25) | `press_key` takes its mode only from the agent's `foreground` flag (Srv:714-719, Srv:510-514). `deliveryMode` returns background unless foreground was requested (In:157-162). Background keys are posted to the app's process (In:394-405). `Policy.needsForeground` (Core:108) and `TurnRegistry.isPromptFree` (TR:153-158) have no caller outside tests. Shortcuts go out in the background for every agent that can control the app (Ask, Edit and Full). | **Contradicted** |
| 9 | "Quit (Cmd-Q and variants) and Force Quit stay blocked." (D:25); "Quit and force-quit are blocked." (Srv:811) | Any Cmd plus Q, and Cmd-Alt-Escape, are refused with `shortcut_blocked` (Core:110-116, AC:50-53). This applies to every access level and both modes. | **Confirmed** |
| 10 | "Agents on Read-only, Ask or Edit access always ask, whichever choice is set." (D:27); "Agents below Full access always ask." (S:288) | `promptFree` and `assistantFullAccess` both require `access == "full"` (TR:62, TR:64). Without one of them, `authorizeApp` shows the card (TR:125-135). | **Confirmed** |
| 11 | "A turn already running when you choose Skip keeps asking until its next turn." (D:27) | The stamp is fixed at registration (TR:63, TR:72). Choosing Skip does not revoke anything (CH:323-328). | **Confirmed** |
| 12 | "Choosing **Ask for each app** takes effect at once: it ends every computer-use turn and forgets every thread's \"allow for this thread\" approvals." (D:27) | `revoke_locked(None, None)` runs before the save (CH:330-334). It drops every active turn (CH:285-288), and the drop shuts each control socket (CH:117-124). The helper then ends the turn (Srv:144-151, TR:112). The generation change voids thread grants (TR:73, TR:142). | **Confirmed** |
| 13 | "While prompts are skipped, the menu bar icon shows a dot and its tooltip reads \"app prompts skipped\"." (D:29) | The icon redraws on `set-app-prompts` (Srv:194-199, main:30-35). I did not open `StatusBarIcon` for the dot or the tooltip text. Test: set Skip, then read the status item's tooltip. | **Unverified** |
| 14 | "These still apply: protected apps (System Settings, Keychain, Passwords, sign-in and security windows)" (D:31); "Protected apps (System Settings, Keychain, Passwords, sign-in windows) ... still apply." (S:296) | `Policy.target` checks only the format, plus the helper's own bundle below Full (Core:82-89). No bundle list exists in the helper sources (grep for systempreferences, keychain, Passwords, SecurityAgent, loginwindow found only a settings-URL opener). D:83 itself says "No app is blocked by name". | **Contradicted** |
| 15 | "...password fields..." still apply (D:31, S:296) | `set_value` refuses them (AX:484-485). `enter_text` requires a live `AXTextField` with safe ancestry (`Sources/SpikeApp/ApexDriver.swift:140-148`). A reading lists them without their value (AX:355-359). But a reading still numbers a password field with its frame (AX:357), and `click`, `type_text` with `element` and `press_key` act on that frame with no role check (Srv:409-413, Srv:700-713). | **Conditional**: true for `set_value` and `enter_text`. For `type_text` it depends on macOS (see #57). |
| 16 | "...Plan staying read-only..." (D:31) | The helper refuses actions for `access == "read"` (Srv:381-383, Srv:746, TR:100-104). The adapter marks every helper call `Need::Free` before it reaches the Plan refusal (AT:914-918), so the helper is the only guard. I did not confirm that the host registers a Plan turn as `"read"`. Test: start a Plan turn and assert that `effectiveAccess == "read"` reaches the helper, or that `click` returns `observation_only_access`. | **Unverified** |
| 17 | "...and macOS's own Accessibility and Screen Recording permissions." (D:31) | Missing Accessibility gives `accessibility_not_trusted` (AX:437). Missing Screen Recording refuses the capture (`Sources/SpikeApp/Screenshot.swift:99-101`). Missing Input Monitoring refuses every call (L:184, Srv:517). | **Confirmed** |
| 18 | "Lowering an agent's access ends its current authority at once." (D:31) | An access change calls `revoke` for that agent (`host.rs:3234`), which drops its turn (CH:285-288, CH:117-124). | **Confirmed** |
| 19 | "a call that arrives while another bot's action is running now waits up to eight seconds instead of failing with `action_busy`" (D:33) | The action slot is polled for 8 s (Srv:275-288). After that, `call` claims the 60-second lease (Srv:522-524). A second agent that can control apps is refused at once with `action_owner_busy` while the first holds the lease (`Sources/SpikeApp/ActionLease.swift:12-17`). | **Conditional**: the wait is for the slot only. A second controlling agent is still refused. |
| 20 | "a screen reading that is too large is cut at a line boundary instead of failing with `engine_output_too_large`" (D:33) | Whole lines are added until the byte budget runs out. Then the reading stops with a truncation line (AX:386-399, AX:464-466). | **Confirmed** |
| 21 | "Agents stop using the computer when your Mac locks." (D:37); "Off. Agents stop using the computer when this Mac locks." (S:394) | Screen lock, session resign and sleep all call `stopIsolatedRun` (main:39-43, main:71). New and existing turns fail while the session is locked (TR:57, TR:85, Srv:28-33). | **Confirmed** |
| 22 | "It can only be turned on there, on the Mac itself, never from Deck's settings, your phone or remote access." (D:37); "it can’t be switched on remotely." (S:394) | Only the menu item toggles it, behind a modal alert (main:57-69). No `unified/*` method sets it (Srv:162-260). The host only reads `awayMode` status. | **Confirmed** |
| 23 | "the Mac does not lock or sleep its display when idle" (D:41); "this Mac won't idle-lock" (S:393) | The helper takes `PreventUserIdleDisplaySleep` (AM:85-91). Whether that also stops a screensaver-driven lock is decided by macOS, not by this code. Test: with away mode on and a prompt-free turn live, idle past the screensaver and lock delay, then check `CGSSessionScreenIsLocked`. | **Unverified** |
| 24 | "after 5 minutes with no keyboard or mouse input, a black shield covers every display (hidden from screen sharing and screenshots)" (D:42) | Default 300 s, clamped to 60-3600 (AM:26-29). Black, shielding-level windows go on every screen with `sharingType = .none` (AM:99-125). | **Confirmed** (the capture hiding rests on macOS honouring `sharingType`) |
| 25 | "any keyboard or mouse input while the shield is up locks the Mac at once (...) If macOS refuses the lock, the shield stays until you confirm with Touch ID or your password, and no new computer-use turn starts until then" (D:43) | A 0.25 s tick sees hardware idle go backwards, then calls takeover and locks (AM:51, AM:70-73, AM:127-130). Takeover ends every turn and sets `takeoverHold` (main:37, TR:174-177). A failed lock keeps the shield up and asks for owner authentication (AM:139-150, AM:162-167). New turns are refused until the shield clears (TR:66, main:38, AM:153-160). | **Confirmed** |
| 26 | "when the last such turn ends, the Mac locks if the shield was up, and normal idle locking resumes." (D:44) | AM:74 (lock when no longer active), AM:80-81 and AM:93-97 (assertion released). | **Confirmed** |
| 27 | "Reading requires an app grant too." (D:69) | `read_screen` and `get_screenshot` pass `checkProofHost`, which requires `turns.identity` (Srv:568, Srv:60-61, TR:137-145). With no app chosen, `window()` refuses (AX:439). | **Confirmed** |
| 28 | "Read-only and Plan turns cannot open, focus or mutate an app." (D:69) | For `"read"`: every action needs `controlToken()` (Srv:381-383). Launching is refused (Srv:746). The lease is not claimed (Srv:522, Srv:741-742). Reads do not focus. The Plan half rests on #16. | **Conditional**: Plan depends on #16 |
| 29 | "an old background worker cannot reuse its token in a later turn. A disconnected or ended turn loses its capability." (D:69) | A new turn retires the same owner's older tokens (TR:68-70). Retired tokens cannot register again (TR:67). EOF ends the turn (Srv:144-151). | **Confirmed** |
| 30 | "Only one bot controls the desktop at a time." (D:71); "Only one agent controls the desktop at a time" (S:401) | `ActionLease` has one owner, renewed for 60 s on each claim (`ActionLease.swift:12-17`, Srv:522-524). Deck-browser calls skip the native queue (Srv:272), but they do not drive the desktop. | **Confirmed** |
| 31 | "If the screen changes or you use the keyboard or mouse, the bot must observe again." (D:71) | `click`, `scroll`, `type_text`, `set_value`, `drag` and `click_point` only check that the snapshot id matches the last reading or screenshot (Srv:403-419). They never compare the reading's epoch. Only `enter_text` does (Srv:624-640). Person input refuses an action only while that action is running (L:151-161, L:185), or when the window has moved or closed (AX:530-537). Test: read, type in the target by hand, then `click` with the old snapshot. Today that click succeeds. | **Contradicted** (true only for `enter_text`) |
| 32 | "A refusal does not return screen content." (D:71) | A refusal sends only its code (Srv:109, Srv:313-323). | **Confirmed** |
| 33 | "To stop one agent, stop its output with the normal thread Stop button: that ends its computer use, reads as well as input." (D:73); "Stopping an agent's output stops its computer use." (S:296) | Same chain as #5: the drop shuts the socket (CH:117-124), then `turns.end` and `latch.stop` run (Srv:145-146). Later checks fail with `cancelled_or_stopped` or `turn_unregistered_or_ended` (L:183, TR:87). | **Confirmed** |
| 34 | "To stop everything, switch **Enable Unified Computer Use** off in Settings." (D:73) | Off is stored, then every turn is revoked before the save (CH:305-310). | **Confirmed** |
| 35 | "Quitting the helper from its menu bar icon ends the turns running at that moment" (D:73) | Quit calls `stopIsolatedRun` and then terminates (main:80, Srv:70-79). | **Confirmed** |
| 36 | "the next reply that needs the computer opens the helper again." (D:73) | This is host-side launch code, which I did not open. Test: quit the helper, send a UCU request, and watch for the helper process. | **Unverified** |
| 37 | "System permission/security applications, password fields and the controller's own surfaces are protected." (D:73) | No app list exists (see #14). "Controller's own surfaces" means only the helper's bundle and windows, and only below Full (Core:84-86, In:189-216). Deck's own windows are not refused. | **Contradicted** |
| 38 | "It does not use upstream's disk-backed refmaps, screenshot temporary files or clipboard helpers." (D:77) | No `NSPasteboard` appears in `Sources`. The only disk write found is the custom cursor image (Srv:240). The new PR 0 trace file is off by default. | **Confirmed** |
| 39 | "so the person's pointer, keyboard and front app stay theirs." (D:83); "A bot works in this app in the background: your pointer, keyboard and front app stay yours." (Srv:738); "input goes to the app's process and the person's pointer, keyboard and front app are left alone." (Srv:792) | Background events are posted to the process only (In:179-184, In:247-279, In:394-405). Exceptions: (a) launching a stopped app can take the front. That is reported as `launch_took_focus` and is not undone (Srv:747-777). (b) A target that pulls itself forward is undone only in the cases in #40. (c) `foreground: true` takes both. | **Conditional** |
| 40 | "If the app pulls itself forward anyway, as Chromium does on Cmd-T, the reply says so and the person's app is put back in front." (D:83) | The note is always added (AC:186-189). The front app is restored only if the target is still in front at that moment and the person did not use it (AC:116-133, Srv:474-477). | **Conditional** |
| 41 | "An agent can pass `foreground: true` on an action to bring the app forward and use the real pointer and keyboard; touching them then stops the action." (D:83) | Foreground uses `ax.focus` and HID posts (In:222-227, In:281-295, AX:540-560). Real input that reaches the target during the action refuses it with `human_input_during_action` (L:112-127, L:185). Without a healthy event tap, nothing runs (L:184). | **Confirmed** |
| 42 | "Background never falls back to foreground on its own: if it can't run (minimized window, hidden app, SkyLight unavailable) the action is refused with a reason." (D:83) | In:151-172 | **Confirmed** |
| 43 | "No app is blocked by name; below Full access an agent cannot click the helper's own permission prompts." (D:83) | Core:82-89. Foreground point guard at In:189-205. Background self-target guard at In:214-216. | **Confirmed** |
| 44 | "A named window that has closed, or a number belonging to another app, is refused with `window_not_found`" (D:85) | `Sources/SpikeApp/BackgroundAX.swift:146-158` | **Confirmed** |
| 45 | "This is a write with the usual approvals. Approval text discloses a possible focus click and whether Return was requested. It omits the input." (D:89) | Helper tools skip Deck's approvals for API agents (AT:225-232 sets `trusted_computer` for any computer turn; AT:914-915 makes it `Need::Free`). Codex (`crates/apex-adapters/src/codex_server.rs:1132-1135`) and Muse (`crates/apex-adapters/src/muse_server.rs:460`) auto-approve too. The only card a person sees is the app card (Srv:738), which mentions neither a focus click nor Return. Grep of `crates` and `src` for "focus click", "focus_click" and "Return was requested" finds nothing. | **Contradicted** |
| 46 | "Send one nonempty line up to 512 UTF-16 units. Longer input is refused before focus or selection changes." (D:91) | `ApexDriver(args)` validates first (Srv:622; length and line refusals at `ApexDriver.swift`, from grep), before `elementRef` and any focus work (Srv:623-648). | **Confirmed** |
| 47 | "Password fields never take it, a control that won't accept a value is refused with `attribute_not_settable` (...) and the reply says whether the field reads the value back." (D:105); "Password fields never take it." (Srv:809) | AX:484-485, AX:496, AX:501-504 | **Confirmed** |
| 48 | "naming an app asks for the grant exactly as `request_app` does, and a minimized window or missing Screen Recording returns the reading with a `screenshot_unavailable` note" (D:105, Srv:799) | Srv:545-562 calls `requestApp`. Srv:605-619 returns the reading plus the note. | **Confirmed** |
| 49 | "Let supported agents use Mac apps. Full-access agents skip app prompts. Other agents ask before each app." (S:277) | Same as #7: Full turns already running when Skip was chosen still ask (TR:63). | **Conditional** |
| 50 | "Each app needs your permission before an agent can read or control it." (S:278) | Shown while Skip is off. A personal assistant with Full trust still skips the card (TR:61-62, TR:125-131). | **Conditional**: except personal assistants with Full trust |
| 51 | "using your mouse or keyboard interrupts its next action." (S:401) | Input interrupts the action that is running, not the next one. It only counts if it reaches the target app (L:112-127, L:151-161, L:185). Input between actions does not stop the next action (see #31). | **Contradicted** |
| 52 | "This is Deck's own background browser, not your Chrome or Brave. It has no window, so bots use it without your pointer, keyboard or focus." (Srv:338) | This is host browser code, which I did not open. | **Unverified** |
| 53 | "Allow Once ends with this bot's turn. Allow for This Work Thread covers every supported bot in this thread until you press Stop or access is revoked." (Srv:338) | Same grant store as #1, #2 and #5 (Srv:337-341, TR:113-145). | **Confirmed** |
| 54 | "Other threads still ask and can't reach this thread's tabs. Take over keeps every bot out of that tab until you hand it back." (Srv:338) | The "still ask" part holds (TR:142). Tab isolation and Take over are host browser code, which I did not open. Test: from thread B, `browser_use_tab` on thread A's tab. | **Unverified** |
| 55 | "Allow Once ends with this bot's turn. Allow for This Work Thread lets every supported bot in this thread use this app, with no more prompts, until you press Stop or access is revoked. Other threads still ask." (Srv:738) | TR:113-145. Grants are keyed by thread (TR:117, TR:142). | **Confirmed** |
| 56 | "Only if a bot asks for foreground does this app come to the front and use your real pointer and keyboard; touching them then stops the action." (Srv:738) | Actions match this (In:157-162). Launching a stopped app can bring it to the front without any foreground request (Srv:747-777). | **Conditional** |
| 57 | "macOS keeps password fields from typed input." (Srv:738); "macOS blocks typing into password fields." (Srv:810) | The helper does not refuse `type_text` into a numbered password field (see #15). Background keys go through SkyLight to the process (In:544-547). Whether Secure Event Input stops that path is not settled by reading. Test: a fixture `NSSecureTextField`, background `type_text` with its element number, and a check of what the fixture's delegate received. | **Unverified** |
| 58 | "A bot wants to read and control" / "read" + app name (`Sources/SpikeApp/AppGrantPrompt.swift:15`) | `control` comes from `canControl` (Srv:365-367, TR:100-104). | **Confirmed** |
| 59 | "List running native apps an agent can use, plus ..." (Srv:791) | Srv:525-531 | **Confirmed** |
| 60 | "Pass foreground: true on an action only if an app ignores background input; that brings it forward and uses the real pointer." (Srv:792); "Runs in the background by default; foreground: true brings the app forward and uses the real pointer and keyboard" (Srv:803-805, Srv:810-812) | Srv:510-514, In:157-162, In:222-227 | **Confirmed** |
| 61 | "Fast and bounded; large windows end with truncated." (Srv:798) | A 1.5 s budget plus node, element and byte limits (AX:386-399, AX:455-468). | **Confirmed** |
| 62 | "Background only. May click the verified field once to focus it." (Srv:806) | Mode is forced to background (In:431). The click happens only for Electron after verification (In:456-485). | **Confirmed** |
| 63 | "No tabs, newlines or password fields." (Srv:806) | Line rule from the `ApexDriver.swift` grep. Role must be a live `AXTextField` (`ApexDriver.swift:142-148`). | **Confirmed** |
| 64 | "With element, clicks that read_screen element first. A newline presses Return." (Srv:810) | Srv:703-711, In:555-561. A tab also presses Tab, which the description does not mention. | **Confirmed** |
## Conditional Full-access guards

Every place where helper behaviour changes with Full access:

1. **The helper's own prompts can be clicked.** `Server.input` passes `isFullAccess` into `Input` (Srv:45). In foreground mode, `guardSelfApproval` returns at once for Full (In:190), so a click, drag or scroll may land on the helper's own windows, including the approval card. In background mode, Full may target the helper's own process (In:214).
2. **The helper itself becomes a valid target.** `list_apps` and `request_app` pass `full` into `Policy.target` (Srv:521, Srv:527, Srv:533, Srv:556, Srv:730). For Full, the helper's three bundle IDs stop being refused (Core:84-86).
3. **The approval card is skipped.** `authorizeApp` skips consent when `assistantFullAccess || promptFree` (TR:125-131). Both need `access == "full"` (TR:62, TR:64). That grant is kept for the turn only and never becomes a thread grant (TR:128-131).
4. **Full and prompt-free are different things.** `isFullAccess` is just `access == "full"` (TR:160-165). Items 1 and 2 therefore also apply to a Full agent when App permissions is **Ask for each app**.
5. **Away mode** holds the Mac awake only while a prompt-free Full turn is live (TR:166-170, main:45, AM:67).
6. **Not wired:** `TurnRegistry.isPromptFree` (TR:152-158, comment "Prompt-free turns may send foreground shortcuts") and `Policy.needsForeground` (Core:107-108) have no production caller. No Full-only shortcut behaviour exists.
7. **Not Full-specific, but it matters here.** The adapter sets `trusted_computer` for any turn with a computer session (AT:225-232). It then frees every helper tool call from Deck's approval (AT:914-915), before the Plan refusal (AT:918). Ask- and Edit-access agents are therefore asked once per app by the helper, and never per action.
8. **`authority.rs` `Need::Never`** covers only `Trust::Device` (paired remote) connections. The desktop and LAN token phones keep full access (`crates/apex-daemon/src/authority.rs:4-6`, `:11-18`). For UCU, a paired device may read status, switch UCU on or off, and switch App permissions (`:157`). It may not run setup or change cursor settings (`:159`). It has no effect on agents or on helper actions.
9. **Format-only checks.** The calls at AX:439, `BackgroundAX.swift:150`, TR:149 and TR:313 pass `fullAccess: true`, but only to check the bundle ID's format. They are not a Full branch.

**What product wording tells the person:** S:296 says Full agents act without asking. D:83 says "below Full access an agent cannot click the helper's own permission prompts", which implies Full can. No person-facing text says that a Full agent can target the helper app itself. None says that Ask-access agents are not asked per action once an app is granted.

## Grant scope today

- **Allow Once:** the grant is stored on the turn (TR:116). It ends when the turn ends (TR:112), when the same agent's next turn replaces it (TR:68-70), or when `stopAll` runs (TR:182-191). One turn is one agent's reply.
- **Allow for This Work Thread:** also stored per thread, under the daemon's `grantScope` (TR:117-118). It is saved only if the turn's scope still matches the thread's scope. It covers every agent's later turns in that thread with the same scope (TR:141-144). A read-only grant never covers a controlling turn (TR:142-143). Full and prompt-free turns never create one (TR:127-131).
- **How a thread grant ends:**
  - The scope changes whenever the host revokes that thread or everything (CH:271-283): Stop (`host.rs:2856`, which bumps the whole thread even when one participant is stopped), access change, Ask for each app, or UCU off.
  - The helper's `stopAll` deletes all thread grants (TR:184) on Mac lock, session resign, sleep (main:39-43, main:71), helper quit (main:80) or away-mode takeover (TR:174-177).
  - Helper restart clears them, because they are memory only.
- **What Stop revokes:** the stopped agent's active turn (CH:285-288). Its socket closes (CH:117-124), so the helper ends the turn and its once grants (Srv:145, TR:112). Every thread grant in that thread is voided for every agent (CH:278-279). Other agents' turns that are already running keep their own once grants until they end.
- **Prompt timeout:** a card that gets no answer within 120 s refuses with `app_grant_deadline` (Srv:370-374). Closing the card counts as Deny (`AppGrantPrompt.swift:52`).

## Unsupported modes (what the helper refuses)

| Case | Refusal code | Where |
|---|---|---|
| Background action on a minimized window or hidden app | `background_needs_visible_window` | In:152, In:160 |
| SkyLight functions not loaded | `background_input_unavailable` | In:151, In:159 |
| macOS refuses background key-window routing | `background_focus_failed` | In:153, In:165-167 |
| `enter_text` without the keyboard authentication facility (no foreground path exists) | `background_keyboard_auth_unavailable` | In:431-432 |
| Writing into a password field | `protected_field` (`set_value`), `field_not_safe_or_changed` (`enter_text`) | AX:484-485, `ApexDriver.swift:142-148` |
| Quit, Shift-Cmd-Q, Control-Cmd-Q, Cmd-Alt-Escape | `shortcut_blocked` | Core:110-116, AC:52 |
| Key name not in the table (for example Option, Fn, F13 and above, media keys) | `unsupported_key` | Core:90-106, AC:51 |
| Screenshot on macOS below 14.2 | `screenshot_requires_macOS_14_2` (`get_app_state` returns it as `screenshot_unavailable`) | Srv:586, Srv:605-606 |
| Screenshot of a minimized window or hidden app | `minimized_or_hidden_window` | `Screenshot.swift:103-104` |
| Window not in the on-screen capture list | `window_identity_unavailable` | `Screenshot.swift:108-117` |
| Accessibility off | `accessibility_not_trusted` | AX:437 |
| Input Monitoring off or event tap down (every tool, reads included) | `human_event_tap_unavailable` | L:184, Srv:517 |
| Mac locked or session not on console | `session_locked_or_unavailable` | TR:57, TR:85, Srv:28-33 |
| Read-only turn tries to act or launch | `observation_only_access`, `read_access_cannot_launch_app` | Srv:381-383, Srv:746 |
| Helper's own bundle below Full | `protected_or_unavailable_app` | Srv:730, Core:84-86 |
| Two running copies of the app | `target_ambiguous`, `target_not_running_or_ambiguous` | Srv:744, AX:415-416 |
| Non-ASCII bundle ID | `app_id_not_plain_ascii` | Srv:729 |
| Another agent holds the action lease | `action_owner_busy` | `ActionLease.swift:14` |
| Action slot still busy after 8 s | `action_busy` | Srv:288 |
| Launch takes over 5 s | `launch_deadline` | Srv:755-758 |
| Person denies, or the card times out | `app_grant_denied`, `app_grant_deadline` | TR:134, Srv:373 |
| Person input reaches the target during an action | `human_input_during_action` | L:185 |
| Window moved or closed since the reading | `window_moved_or_closed` | AX:537 |
| Named window gone or belongs to another app | `window_not_found` | `BackgroundAX.swift:158` |
| Native-only tool while Deck's browser is the target | `browser_target` | Srv:565-566 |
| `reveal` in a native app | `reveal_is_for_deck_browser` | Srv:721 |
| `set_value` text with control characters, or over 64 KiB | `text_rejected` | Srv:657, Core:168-170 |
| New turn after an unconfirmed away-mode takeover | `takeover_lock_unconfirmed` | TR:66 |

## The exact testable promise (baseline ApexDriver must not weaken)

1. Without a granted app in the current turn or thread, `read_screen` and `get_screenshot` refuse, and the reply carries no screen content.
2. Allow Once never survives the agent's turn. A new turn from the same agent must be asked again (unless it is prompt-free).
3. Allow for This Work Thread is reused by any agent in that thread until Stop, an access change, Ask for each app, UCU off, Mac lock or sleep, helper quit or helper restart. After any of these, the next turn is asked again.
4. A read-only thread grant never lets a controlling turn act.
5. A `"read"` turn gets `observation_only_access` for every action and `read_access_cannot_launch_app` for a stopped app.
6. The app card is skipped only for a Full turn registered while Skip is saved, or for a personal assistant with Full trust. Ask- and Edit-access turns always see it.
7. An app whose signature, path or running code changed after the grant is refused with `app_identity_changed` or `running_app_identity_changed` on the next call.
8. Without `foreground: true`, no action moves the real pointer or posts HID events. A minimized or hidden target is refused with `background_needs_visible_window`. Missing SkyLight is refused with `background_input_unavailable`.
9. If a background action leaves the target in front and the person did not touch it, the person's previous front app is put back, and the reply says so.
10. Any Cmd plus Q, and Cmd-Alt-Escape, are refused with `shortcut_blocked` for every agent and in both modes.
11. `set_value` and `enter_text` never write into a secure or password role.
12. `enter_text` with more than 512 UTF-16 units, or with a tab or newline, is refused before focus or selection changes.
13. Person input that reaches the target during an action stops it with `human_input_during_action`. Without a healthy event tap, every call is refused.
14. Only one controlling agent holds the action lease at a time. A second controlling agent gets `action_owner_busy`. A call that finds the slot busy waits up to 8 s before `action_busy`.
15. Stop, Ask for each app and UCU off each close the turn's helper connection, and any running action then fails its next check.
16. Below Full access, a foreground point on a helper window is refused with `point_on_computer_use_prompt`, and the helper's own bundle is refused as a target.
17. With away mode on and a prompt-free Full turn live: after the shield delay (default 300 s) a shield covers every screen. Any hardware input then ends every turn and locks the Mac. No turn registers until the lock is confirmed or the owner authenticates.
18. On macOS below 14.2, `get_screenshot` refuses with `screenshot_requires_macOS_14_2`, and `get_app_state` still returns the reading.

## Wording worth fixing (suggestions only; no product text was changed)

1. D:25, "can send Cmd and Control shortcuts: the helper brings the app to the front first."
   Suggest: "Every agent that can control an app may send Cmd and Control shortcuts. They go to the app in the background, and many apps ignore them there. Pass `foreground: true` to bring the app forward first. Quit (Cmd-Q and variants) and Force Quit stay blocked for everyone."
2. D:31 and S:296, "protected apps (System Settings, Keychain, Passwords, sign-in and security windows)".
   Suggest: "No app is blocked by name. Any app you grant (and, for a Full-access agent with prompts skipped, any app at all) can be read and controlled. Password fields refuse written text, and macOS guards its own secure dialogs."
3. D:73, "System permission/security applications, password fields and the controller's own surfaces are protected."
   Suggest: "Password fields refuse written text. Below Full access, agents can't target or click the Unified Computer Use helper itself."
4. D:71, "If the screen changes or you use the keyboard or mouse, the bot must observe again."
   Suggest: "Using the keyboard or mouse in the app stops the action that is running. Other actions keep using the agent's last reading until it reads again. Only `enter_text` insists on a fresh reading."
5. S:401, "using your mouse or keyboard interrupts its next action."
   Suggest: "Using your mouse or keyboard in the app it is working in stops its current action."
6. D:89, "This is a write with the usual approvals. Approval text discloses a possible focus click and whether Return was requested."
   Suggest: "It needs the app grant, like any other action. Deck shows no separate approval for it."
7. D:33, "waits up to eight seconds instead of failing with `action_busy`".
   Suggest: "waits up to eight seconds for the action in progress. While another agent is controlling the desktop, it is refused with `action_owner_busy`."
8. D:83, Srv:738 and Srv:792, "your pointer, keyboard and front app stay yours."
   Suggest adding: "Starting an app that isn't running can bring it to the front; the reply says so."
9. Srv:738 and Srv:810, "macOS keeps password fields from typed input" / "macOS blocks typing into password fields."
   Suggest, until a test settles it (#57): "Never type into a password field. `set_value` and `enter_text` refuse them."
10. D:27 and S:288, "Agents ... always ask".
    Suggest adding: "Once an app is granted, agents act in it without asking again for each click or keystroke, whatever their access level."
11. D:14 and Srv:738, the end conditions of a thread grant.
    Suggest adding: "Locking or sleeping the Mac, or quitting the helper, also clears it."
12. Srv:810, the `type_text` description.
    Suggest adding: "A tab presses Tab."
