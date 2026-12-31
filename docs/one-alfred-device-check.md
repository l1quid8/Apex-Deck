# One Alfred device check

## What works in this change

On a computer, open Settings → Machines → Phones → Pair a phone. Scan the invitation with Deck on a phone. Both screens show the Apex Deck computer, Alfred on the phone and the six digits from the existing pairing protocol. Compare both screens before pressing Approve. If the numbers differ, press Deny. The approval screen still warns about a previously removed device.

Ordinary pairing keeps its existing access rules. It cannot create a One Alfred membership. No chat, memory, work, credentials or notifications move in this change.

## Existing computers

The separate number match for devices paired before the update is under test. Its React views and the protected journal transitions are available to tests. There is no production broker operation, remote command or settings switch to activate sharing yet.

1. The installed service starts one attempt per protected scope. Both clients independently check the pinned identities, list revision and list digest. A saved host, transport key, QR label, operating system hint or SSH connection alone cannot supply these pins.
2. Each side commits to its own random value before learning the other value. The number covers the same attempt, both devices, protected service, Alfred, home, link identity and device list. The phone shows three choices. It must retain the same choices through a redraw.
3. Choosing the matching number produces a phone selection. A wrong answer, **None of these**, **Later** or cancellation ends that check. Only a verified selection can prepare **Was that you?** on the computer. That question names the phone and explains that approval shares chat and permits work on this computer.
4. The service checks both signed decisions against the pending attempt and local clock. The attempt expires after ten minutes. A signed match alone cannot open a session.
5. For this initial implementation a current list requires the main phone and every other computer with removal rights to confirm the exact list and original issue time. A sleeping computer can delay renewal. The deadline stays 24 hours from issuance even when a message is delayed or relayed. Any list or identity change invalidates this evidence.
6. Local Off invalidates a match without a network connection. Persist before acknowledging. Display removal as pending until the main phone confirms that exact removal. An older device list cannot re-enable it. Rejoining requires a newer list and a fresh agreement.

## What must precede activation

- Obtain installed service and native phone identities independently of the screen presenting a number. Wire the native signing paths to the exact displayed action. Authenticate a server separately. An unsigned renderer, a developer preview and an old phone grant must never become a signer.
- Replicate signed membership changes, acknowledgments and removals. Test a sleeping computer, missing main phone, changed installation key, conflicting lists and clock errors. Preserve valid agreements for unaffected members across verified list updates.
- Close unauthorized live sessions and subscriptions before the first copy. Cover reads, search, streaming, files, terminals, agents and notifications. Clear cached shared data and queued work locally when leaving.
- Keep a single chat owner. Finish or fence in-flight replies before transferring the final revision. Preserve attempted deliveries. After a lost completion receipt, keep the source paused even on local Off until ownership is reconciled.
- Exercise cancellation before arrival, restart recovery and unknown job outcomes on disposable hosts. Verify the full join, removal and offline paths on actual phones, desktops and a server before enabling the shared experience.

## Local checks

Run `cargo test --locked -p apex-provenance --lib alfred_membership` for the protected transitions. Run `node --experimental-strip-types --test tests/alfred-device-match.test.mjs tests/pair-sheet-component.test.mjs tests/phone-pairing-sheet.test.mjs` for the matching controls and existing pairing sheets. Both groups use disposable state.
