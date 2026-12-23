# ApexDriver Live Preview

Choose **Voice → Live screen + mic · Gemini** and open ApexDriver. Select a tested planner and enable model decisions before starting. Every session requires a new consent, including with a Full Access agent. The session lasts up to ten minutes. Wait for **Screen and mic live** before speaking. If macOS requires a restart after granting permissions, end the session and reopen ApexDriver.

## What leaves the Mac

This mode uses the Gemini API separately from the selected action planner. It needs a configured Gemini API credential and can incur usage charges. It requires macOS 14.2 or later, Screen Recording, microphone access and on-device Speech Recognition. The app uses a single-use token minted by the Host. No automatic reconnect or provider fallback.

ScreenCaptureKit captures eligible windows on the main display at up to five frames per second. Every second the newest changed picture is sent as JPEG, at most 1280 pixels wide. Static scenes do not trigger repeated uploads. New eligible windows can join during the session. Only regular app windows are included, with known password managers, authorization surfaces and ApexDriver excluded. This is a window filter. It cannot redact sensitive content inside an allowed app. Use a clean desktop.

The same WebSocket continuously carries 16 kHz mono microphone audio, including background sound. There is no system-audio loopback. The observer may end the session with stop_driver. Its screen text, transcripts and other replies cannot authorize actions. The selected planner still receives its own observations, including images when qualified, and decides the actions.

## Interruptions

Local voice detection signals the Host before waiting for recognition or a cloud response. Host closes the helper fence and retires old work. The latest on-device speech final steers a new decision from a fresh observation. If onset is stuck behind another command, a 250 ms watchdog requests Stop directly from the helper. This timeout is a fallback, not a measured end-to-end latency. A completed mouse-down or keystroke cannot be recalled.

Live uses speech for corrections. Stop, mute, pause, input takeover, a provider veto or loss of the media route ends this session. Start a new session to continue. Use a non-Live voice setting for keyboard entry.

## Installed acceptance still required

1. Verify the signed helper source stamp and the running app set. Use only disposable windows with no personal data. Start supervised with Autopilot off.
2. Ask for a selection. While the planner is thinking, change the requested item by voice. Check that only the new item receives a cue and a click after approval. Repeat during approval and during movement. Record the time from speech onset to fence closure and the actual pointer events.
3. Change the scene while the planner is busy, then between hover and button-down. Reject stale targets. Record any earlier effects separately and never replay uncertain delivery.
4. Exercise spoken Stop, the Stop button, human takeover, permission revocation and network loss. Confirm both media streams end and no new presses follow Stop. Verify actual provider receipt with synthetic content before scoring any live results.

The Skydive browser probe measured a 431 ms median to click over 11 trials and no further clicks during the visual STOP interval. Those observations give no speech interruption latency or internal frame rate. Run the same fixture and record each result separately.
