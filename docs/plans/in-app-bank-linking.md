# In-app bank linking (Finance follow-up to #178)

**What the user should see:** tapping "Link a bank" opens the bank sign-in
inside Apex (a sheet on the iPhone, an Apex window on the Mac). When sign-in
finishes, the sheet or window closes by itself and Finance shows the new bank.
No jump out to Safari.

## Today

- iPhone: `financeLinkBegin(false)` → daemon mints a Hosted Link token →
  `window.open(hosted_link_url)` jumps to Safari. The user comes back by hand;
  `visibilitychange` then polls `financeLinkComplete(token)`.
- Mac Settings: `financeLinkBegin(true)` → daemon serves a one-shot loopback
  page and runs `open` → default browser.
- Phone "Open sign-in on <Mac>": same loopback flow. **Unchanged by this plan.**

## Change

### 1. Daemon (`crates/apex-host/src/finance.rs`, command admission in Host)

- `finance_link_begin` gains an optional `inAppReturn: bool` (default false).
- When true, the Hosted Link request adds
  `hosted_link.completion_redirect_uri = "apexdeck-bank://link-complete"`.
  The URI is a **fixed constant in the daemon**, never client-supplied (no
  open redirect). `is_mobile_app` stays false (see Limits).
- Old clients never send the flag, so their Safari flow cannot land on an
  unknown scheme.
- Nothing else changes: completion still goes through the existing
  `financeLinkComplete(token)` → `/link/token/get` → exchange path, keys stay
  on the Mac, minted-token checks unchanged.

### 2. iPhone: small native plugin `BankSignInPlugin.swift`

- Same pattern as `CallScreenPlugin` / `SpeechPlugin` (registered in the
  bridge view controller). No new npm package.
- `open({ url })`: accepts only `https://` URLs whose host is `plaid.com` or
  `*.plaid.com` (mirrors `valid_hosted_link_url`). Starts an
  `ASWebAuthenticationSession` with `callbackURLScheme: "apexdeck-bank"` and
  `prefersEphemeralWebBrowserSession = true` (no bank cookies kept; also
  skips the "wants to sign in" system prompt).
- Resolves `{ outcome: "completed" | "cancelled" }`. Never returns the
  callback URL's query to JS (nothing needed from it).
- `PhoneFinance.tsx`: if the plugin exists, call `financeLinkBegin(false,
  {inAppReturn: true})`, open the sheet, and on either outcome run the existing
  `checkPendingHostedLink`. If the plugin is missing (older TestFlight build,
  Safari web client), keep today's `window.open` path unchanged.

### 3. Mac: an Apex bank sign-in window (`desktop/bankSignIn.mjs`)

- New IPC `finance:openBankSignIn(url)` from the renderer; main validates the
  same Plaid host rule and opens one `BrowserWindow` (only one at a time;
  a second call focuses it).
- Window hardening: in-memory partition (`bank-signin-<random>`, nothing
  persisted), `sandbox`, `contextIsolation`, no preload, no node, permission
  requests denied, downloads cancelled.
- Navigation: https only. A navigation or redirect to
  `apexdeck-bank://link-complete` is cancelled, the window closes and the IPC
  resolves `completed`. User closing the window resolves `cancelled`.
- OAuth banks that use a popup: `setWindowOpenHandler` allows https popups as
  child windows in the **same** partition and hardening; they close with the
  parent. Everything else denied.
- `SettingsPage.tsx` "Link bank" button: `financeLinkBegin(false,
  {inAppReturn: true})` → `openBankSignIn(hostedLinkUrl)` → on result call
  `financeLinkComplete(token)` and refresh. If no Hosted Link URL comes back,
  fall back to today's loopback browser flow.
- `embedSecurity.mjs` stays untouched (this window never embeds Deck UI).

## Tests

- Rust: Hosted Link body includes `completion_redirect_uri` only when
  `inAppReturn` is true; constant is not overridable.
- Node: `bankSignIn.mjs` URL rule (plaid https ok; http, other hosts,
  `javascript:` refused) and the completion-scheme interception, with a stub
  `BrowserWindow`.
- Phone test: plugin present → plugin called and completion polled; plugin
  absent → `window.open` path still used.
- Live: Mac dev build links a bank in the Apex window; iPhone Dev build
  (new TestFlight/Dev install) links in the sheet. Uses a real Trial slot each,
  so the user picks the bank.

## Limits (stated, not built)

- **App-to-app OAuth (e.g. Chase opening the Chase app)** needs
  `is_mobile_app: true` plus a Universal Link `redirect_uri` registered in each
  user's Plaid dashboard and an apple-app-site-association file on a domain we
  own. Out of scope; browser-based OAuth (Capital One) works inside the sheet.
- The phone's "Open sign-in on <Mac>" still uses the Mac's default browser.

## Files

`finance.rs`, the Host command admission for `finance_link_begin`,
`src/backend.ts`, `src/commandBackend.ts`, `src/phone/PhoneFinance.tsx`,
`src/SettingsPage.tsx`, `desktop/bankSignIn.mjs` (new), `desktop/main.mjs`,
`desktop/preload.cjs`, `iphone/App/App/BankSignInPlugin.swift` (new) + Xcode
project entry, tests.

## Pre-code check (2026-12-07)

Live `/link/token/create` on the production (Trial) environment with
`hosted_link.completion_redirect_uri = "apexdeck-bank://link-complete"` succeeded
both with `is_mobile_app` omitted and with `is_mobile_app: false`: a link token and a
`hosted_link_url` came back, no `INVALID_FIELD`. Minting a token uses no Trial slot.
Negron's tweaks from the plan review are to be built in as listed in the thread.
