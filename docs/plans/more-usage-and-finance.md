# More tab: Usage & Finance (Plaid Trial, BYOK)

Goal: add **Usage** and **Finance** tiles and screens to the phone **More** tab (matching the v4 mock-up at `https://macbook-pro.tail47d5c7.ts.net/more-tab-tiles/v4/`), backed by host-scoped plan/balance queries and an isolated Plaid Trial BYOK `finance` subsystem in `apex-host`.

Builder: Cabron (`@cabron`). Plan reviewer: Negron (`@negron`).

## What the user sees when it works

Opening **More** shows **Usage** and **Finance** alongside today's five tiles (no noisy amber dot on either): **Usage** lists live provider plan meters, prepaid API balances, and inline per-provider reset redemption across paired machines without needing an open thread, while **Finance** lets Wiseup2Riseup save Plaid Trial keys into Keychain, link banks, view balances/categories/purchases masked as `••••` by default with a visible last-synced timestamp, opt in per card or purchase to prefill an agent question, and guard unlinking behind the 1-of-10 Trial slot warning.

## Scope

In:
- **More grid (`src/phone/PhoneMore.tsx`)**: add `"usage"` (amber tone, `attention: false`) and `"finance"` (mint tone, `attention: false`), bringing the grid to 7 tiles (Worktrees and Browser deferred per user choice).
- **Host-scoped Usage (`crates/apex-host/src/usage.rs`, `src/phone/PhoneUsage.tsx`)**:
  - Today `RoomRefreshPlans`, `RoomPlanReset`, and `RoomBotBalance` all require an open `room` ID, and raw `ApiBalance` is `Need::Never` for paired devices.
  - Add host-scoped commands so paired phones can load plan windows, reset credits, and saved-agent API balances directly from More, and redeem a provider reset inline (broadcasting updated `RoomEvent::plan` to any open rooms on that host).
- **Finance subsystem (`crates/apex-host/src/finance.rs`, `src/phone/PhoneFinance.tsx`)**:
  - Own module, state, event reduction, and atomic `0600` persistence (`<data_dir>/finance.json`).
  - BYOK Plaid credentials (`PLAID_CLIENT_ID`, `PLAID_SECRET`) and per-item access tokens (`PLAID_ITEM_TOKEN_<id>`) stored exclusively via `apex_adapters::keys` (macOS login Keychain; `0600` `api-keys.json` on headless Linux). **Never** persisted in `finance.json` or serialized in snapshots/events.
  - Incremental `/transactions/sync` cursor loop (`added` / `modified` / `removed`) + manual sync with `lastSyncedAt` timestamp; zero background live-balance polling timers.
  - Privacy & guardrails: neutral tile subtitle (`"Set up Plaid keys"`, `"No banks linked"`, `"2 cards linked"` / `"N accounts linked"`), amounts hidden (`••••`) until the header eye toggle is tapped, Unlink isolated in a **Connection** section behind an explicit 1-of-10 Trial slot burn confirmation, and zero background agent tools/connectors (agent sharing only prefills the chat composer with a single card/purchase summary when tapped by the user).
  - Compact BYOK key setup/status available both inside Phone **Finance** and Desktop **Settings** (`src/SettingsPage.tsx`).

Out (later): Worktrees phone tile, Browser/Previews tile, automatic background webhook listener, or an unattended agent finance tool.

---

## 1. Host Usage module — `crates/apex-host/src/usage.rs`

New module wired into `Host`:
- `UsageSnapshot` response (`camelCase`):
  - `providers`: one entry per active `(AgentTool, Option<model>)` discovered from `chat_saved_profiles()` + detected coding agents on the host, containing `provider`, `label`, `model`, `sharedBy: Vec<String>` (display names of saved profiles sharing that provider/model), `windows: Vec<PlanWindow>`, and `credits: Option<ResetCredits>` via `apex_adapters::plan_usage`.
  - `apiAccounts`: deduplicated `(base_url, api_key_env)` accounts from saved `OpenAiCompatible` profiles (excluding local Ollama and gateway-managed bots), returning `label`, `sharedBy: Vec<String>`, and `balanceUsd: Option<f64>` via `apex_adapters::api_balance`. Never accepts arbitrary client URLs.
- `usage_plan_reset(&self, tool: AgentTool, credit: Option<String>, key: Option<String>)`:
  - Calls `apex_adapters::use_plan_reset(tool, credit.as_deref(), key.as_deref(), &context)`.
  - Broadcasts `RoomEvent::plan(&plan)` to every currently open room on `Host` (matching `room_plan_reset`) and returns `{ outcome, plan }`.

---

## 2. Host Finance subsystem — `crates/apex-host/src/finance.rs`

Per `AGENTS.md` (*"Give each new host subsystem its own module and state. Keep command admission and subsystem wiring in Host. Put event reduction and persistence alongside the subsystem that owns them."*):

- **Secrets (`apex_adapters::keys`)**:
  - `PLAID_CLIENT_ID` and `PLAID_SECRET` (Production/Trial endpoint `https://production.plaid.com`).
  - `PLAID_ITEM_TOKEN_<hex_sha256_prefix_of_item_id>` per linked institution (`access_token`).
- **Durable non-secret state (`<data_dir>/finance.json`, atomic `0600` write)**:
  - `FinanceState { lifetime_slots_used: u32, items: Vec<FinanceItem>, accounts: Vec<FinanceAccount>, transactions: Vec<FinanceTransaction> }`
  - `FinanceItem { item_id, institution_id, institution_name, cursor: Option<String>, linked_at: i64, last_synced_at: Option<i64>, error: Option<String> }`
  - `FinanceAccount { account_id, item_id, institution_name, name, official_name, mask, kind, subtype, current_balance: Option<f64>, available_balance: Option<f64>, limit: Option<f64>, currency: String }`
  - `FinanceTransaction { transaction_id, item_id, account_id, name, merchant_name: Option<String>, amount: f64, currency: String, date: String, pending: bool, category: String }` (capped to latest 250 non-removed transactions, sorted newest first).
- **Operations**:
  1. `finance_status` / `finance_snapshot`: returns key status (`configured`, `client_id_hint` last 4 chars), `lifetime_slots_used`, `items`, `accounts`, `transactions`, and computed category spending totals for recent non-credit/positive-spend transactions.
  2. `finance_keys_save { client_id, secret }`: validates format (hex IDs), tests against `https://production.plaid.com/institutions/get` (`count: 1, country_codes: ["US"]`); if rejected, probes `sandbox.plaid.com` purely to detect a pasted Sandbox secret and return a clear error without saving. On success, saves both to `apex_adapters::keys` and emits `HostEvent::FinanceChanged {}`.
  3. `finance_keys_remove {}`: removes `PLAID_CLIENT_ID` and `PLAID_SECRET` (only permitted once linked items are unlinked, or warns user to unlink items first so orphan Trial tokens aren't stranded on Plaid).
  4. **Plaid Link across iPhone Capacitor, Tailscale web, and Mac Electron** (avoiding `desktop/embedSecurity.mjs` iframe/popup weakening):
     - `finance_link_begin { host_browser: bool }`: calls `/link/token/create` (`products: ["transactions"]`, `country_codes: ["US"]`, attempting `hosted_link: {}` first and falling back cleanly to standard Link token if Trial rejects `hosted_link`).
     - Three clean completion paths supported by the same token exchange helper (`/item/public_token/exchange` -> store `PLAID_ITEM_TOKEN_*` in Keychain -> initial `/accounts/get` + non-fatal `/transactions/sync` so `PRODUCT_NOT_READY` still persists the item, accounts, and `item.error` without stranding the Trial slot -> increment `lifetime_slots_used` once per `item_id` -> emit `HostEvent::FinanceChanged {}`):
       - If `hosted_link_url` is returned: phone/desktop opens `hosted_link_url` in system Safari/browser (`target="_blank" rel="noopener"`) AND renders an explicit tap-to-open `<a href>` Safari fallback in the pending card if WKWebView blocks async `window.open`; `finance_link_complete { link_token }` resolves `/link/token/get` (`item_add_results`) for host-minted tokens only.
       - On phone web / Capacitor (`phone.html` adds `https://cdn.plaid.com` to `frame-src` only; inline script is lazy-loaded only on demand): in-page `Plaid.create({ token })` calls `finance_link_exchange { public_token, institution_id, institution_name }`.
       - If `host_browser: true` ("Open bank sign-in on Mac"): spins up a 1-shot loopback `http://127.0.0.1:<ephemeral>/<32-byte-nonce>` page on the Mac (same pattern as `google:signIn` in `desktop/main.mjs`, keeping `desktop/embedSecurity.mjs` strict and untouched; stays alive on non-error cancel so the Retry button works and shuts down on error exit, exchange completion, 5-minute timeout, or next `link_begin`), completes OAuth & exchanges directly in `finance.rs`, and emits `HostEvent::FinanceChanged {}` so the paired phone clears its baseline-tracked waiting banner only when a new bank arrives.
  5. `finance_sync { item_id: Option<String> }`: refreshes `/accounts/get` + drains `/transactions/sync` (`count: 500`, `has_more`) from stored `cursor` for one or all linked items (never `/accounts/balance/get`), commits `cursor` strictly when `has_more == false` (preserving `initial_cursor` on `MAX_SYNC_PAGES` overflow and restarting on `TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION`), updates `last_synced_at`, persists `finance.json`, emits `HostEvent::FinanceChanged {}`.
  6. `finance_item_unlink { item_id }`: calls Plaid `/item/remove`, deletes `PLAID_ITEM_TOKEN_*` from Keychain, removes that item and its accounts/transactions from `finance.json` (`lifetime_slots_used` stays monotonic), emits `HostEvent::FinanceChanged {}`.

---

## 3. Commands, authority, and protocol schema

- `crates/apex-host/src/command.rs`: add `UsageSnapshot`, `UsagePlanReset`, `FinanceSnapshot`, `FinanceKeysSave`, `FinanceKeysRemove`, `FinanceLinkBegin`, `FinanceLinkExchange`, `FinanceLinkComplete`, `FinanceSync`, `FinanceItemUnlink` (`Policy::OPEN`).
- `crates/apex-host/src/events.rs`: add `HostEvent::FinanceChanged {}` (`"finance-changed"`).
- `crates/apex-daemon/src/authority.rs`:
  - Classify all new commands (`Need::Paired`, `AccessEffect::None`), except `finance_link_begin { host_browser: true }` which opens a browser on the paired Mac (safe for `Need::Paired` or scoped cleanly; note in authority table test).
  - Classify `HostEvent::FinanceChanged {}` as `Need::Paired`.
  - Add `"usage_v1"` and `"finance_v1"` to `CAPABILITIES` in `crates/apex-daemon/src/protocol.rs` and regenerate `src/generated/protocol.ts` via `scripts/gen-protocol-types.mjs`.
- Plumbing in `src/types.ts`, `src/backend.ts`, `src/commandBackend.ts`, `src/hostBackends.ts`.

---

## 4. Phone & Desktop UI

- **`src/phone/PhoneMore.tsx`**:
  - Extend `MoreItem` with `"usage" | "finance"`.
  - **Finance tile**: neutral summary (`"2 cards linked"` when all accounts are credit cards, `"N accounts linked"` for mixed accounts, `"No banks linked"` when configured with 0 items, `"Set up Plaid keys"` when unconfigured), mint tone, `CreditCard` icon, `attention: false`.
  - **Usage tile**: lowest remaining plan window summary (e.g. `"Claude has 8% left"`) or `"Plan limits and resets"`, amber tone, `Clock` icon, `attention: false` (never triggers tab/tile amber dot).
- **`src/phone/PhoneResets.tsx` & `src/phone/PhoneUsage.tsx`**:
  - Add optional `embedded?: boolean` and `title?: string` props to `PhoneResets` so it renders inside each provider card (`"Claude resets"`, `"Codex resets"`) while preserving standalone behavior in `BotSheet`.
  - `PhoneUsage` renders `< ‹ More | Usage | ⚙ >` header, iterates online paired hosts supporting `usage_v1`, shows provider meter cards + attached `PhoneResets` + API prepaid balance cards, with pull/tap refresh and offline notice.
- **`src/phone/PhoneFinance.tsx` & `src/SettingsPage.tsx`**:
  - Matches v4 mock-up: `< ‹ More | Finance | 👁 | ⚙ >` header; eye button toggles `showBalances` (defaults to `false` -> `••••` everywhere, persisting across detail sheets within the visit, resetting to hidden when leaving Finance).
  - Empty states: BYOK Plaid key form (Client ID + Production/Trial Secret with Paste helper + validation errors) -> Link bank button (in-app Plaid Link / Hosted Link + "Open sign-in on Mac" fallback).
  - Connected view: `"Last synced …"` + `↻ Sync` button, Accounts list, Spending by category, Recent purchases (newest first), and separate **Connection** section containing `"Unlink <Institution>…"` behind an alert dialog explaining that disconnecting permanently burns 1 of the 10 Plaid Trial slots (`X of 10 Trial slots used`).
  - Card & purchase action sheets: `"Ask an agent about this card"` / `"Ask an agent about this purchase"` switches to a thread/Alfred composer with a single plain-text summary prefilled in the draft box (never auto-sent).
  - Desktop `SettingsPage.tsx`: compact **Finance (Plaid Trial)** section under Models/Keys using `financeSnapshot` / `financeKeysSave` / `financeKeysRemove`.

---

## 5. Verification

1. **Rust unit tests**:
   - `crates/apex-host/src/finance.rs`: Keychain/file secret isolation (`finance.json` never contains `client_id`, `secret`, or `access_token`; `0600` permissions), `/transactions/sync` incremental reduction (`added`, `modified`, `removed`, cursor advance), monotonic `lifetime_slots_used` across unlink, Sandbox-secret detection against mock Plaid HTTP server.
   - `crates/apex-host/src/usage.rs`: groups shared profiles per provider/model and reads saved API balances without exposing keys.
   - `crates/apex-daemon/src/authority.rs` & `apex-host-production-check`: authority matrix tests pass.
2. **Frontend & protocol checks**:
   - Regenerate `src/generated/protocol.ts`, run `npx tsc --noEmit`, `npm test`, and new component/unit tests `tests/phone-usage.test.mjs` and `tests/phone-finance.test.mjs` (default `••••` masking, eye toggle persistence across sheets, Trial slot unlink confirmation, attached per-provider resets, no amber dot on Usage/Finance tiles).
