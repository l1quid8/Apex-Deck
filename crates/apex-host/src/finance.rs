//! Finance subsystem: Bring-Your-Own-Key (BYOK) Plaid Trial integration.
//!
//! Architectural & security invariants:
//! - Own module, state, event reduction, and atomic `0600` persistence (`finance.json`).
//! - Plaid credentials (`PLAID_CLIENT_ID`, `PLAID_SECRET`) and per-institution access
//!   tokens (`PLAID_ITEM_TOKEN_<sha256_prefix>`) live exclusively in `apex_adapters::keys`
//!   (macOS login Keychain; `0600` `api-keys.json` on headless Linux). They are NEVER
//!   written to `finance.json`, logs, or event payloads.
//! - All `apex_adapters::keys::*` calls run inside `tokio::task::spawn_blocking` so
//!   Keychain prompts or IPC never stall Tokio async workers.
//! - Uses incremental `/transactions/sync` + `/accounts/get` only (never `/accounts/balance/get`
//!   and no periodic balance/transaction polling timers). When a Hosted Link session is in flight,
//!   a bounded watcher polls `/link/token/get` until the bank finishes linking or the window ends so
//!   OAuth redirects (such as Chase on iPhone) cannot strand a Plaid Trial slot.
//! - `HostEvent::FinanceChanged {}` is payload-free so financial amounts and merchants
//!   never enter daemon broadcast replay buffers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use apex_adapters::keys::KeyState;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

mod net_worth;
use net_worth::{net_worth_history, record_net_worth};

use crate::events::HostEvent;
use crate::Host;

const PLAID_PROD_URL: &str = "https://production.plaid.com";
const PLAID_SANDBOX_URL: &str = "https://sandbox.plaid.com";

const KEY_CLIENT_ID: &str = "PLAID_CLIENT_ID";
const KEY_SECRET: &str = "PLAID_SECRET";

const FINANCE_FILE: &str = "finance.json";
/// About two years of history for a typical household; keeps the phone payload well under its frame limit.
const MAX_TRANSACTIONS: usize = 3000;
const MAX_SYNC_PAGES: usize = 50;
const MAX_MUTATION_RETRIES: usize = 3;
const LINK_TOKEN_TTL_MS: i64 = 6 * 60 * 60 * 1000;
const COMPLETED_LINK_TOKEN_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_PENDING_LINK_TOKENS: usize = 10;
const LOOPBACK_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);
pub const PLAID_TRIAL_SLOT_LIMIT: u32 = 10;

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinanceKeySource {
    Saved,
    Environment,
    Missing,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinanceItem {
    pub item_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub institution_id: Option<String>,
    pub institution_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    pub linked_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinanceAccount {
    pub account_id: String,
    pub item_id: String,
    pub institution_name: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub official_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<String>,
    /// Plaid `type`, e.g. `"credit"`, `"depository"`, `"investment"`, `"loan"`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_balance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_balance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    pub currency: String,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinanceTransaction {
    pub transaction_id: String,
    pub item_id: String,
    pub account_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merchant_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_url: Option<String>,
    /// Plaid convention: positive = outflow / purchase; negative = inflow / credit / payment.
    pub amount: f64,
    pub currency: String,
    /// ISO date `YYYY-MM-DD`.
    pub date: String,
    pub pending: bool,
    pub category: String,
    /// A card payment the bank later returned, or the return itself. Worked
    /// out when the snapshot is built; never stored.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reversed: bool,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinanceCategorySpend {
    pub category: String,
    pub amount: f64,
    pub count: u32,
}

/// Spending for one calendar month (`YYYY-MM`), newest month first in the snapshot.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinanceMonthSpend {
    pub month: String,
    pub total: f64,
    pub categories: Vec<FinanceCategorySpend>,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinanceNetWorthDay {
    pub date: String,
    pub net_worth: f64,
    /// False when recorded from a successful balance sync that day.
    pub estimated: bool,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinanceSnapshot {
    pub configured: bool,
    pub key_source: FinanceKeySource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id_hint: Option<String>,
    pub lifetime_slots_used: u32,
    pub trial_slot_limit: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<i64>,
    pub items: Vec<FinanceItem>,
    pub accounts: Vec<FinanceAccount>,
    pub transactions: Vec<FinanceTransaction>,
    pub categories: Vec<FinanceCategorySpend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend_from_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend_to_date: Option<String>,
    #[serde(default)]
    pub months: Vec<FinanceMonthSpend>,
    #[serde(default)]
    /// Daily portfolio totals, oldest first. Estimates fill gaps between observed balances.
    pub net_worth_history: Vec<FinanceNetWorthDay>,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinanceLinkSession {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosted_link_url: Option<String>,
    pub host_browser_opened: bool,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinanceLinkCompleteReply {
    pub completed: bool,
    pub snapshot: FinanceSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PendingLinkToken {
    link_token: String,
    created_at: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    exchanged_public_token_hashes: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LinkWatchSchedule {
    pub fast_interval: Duration,
    pub fast_window: Duration,
    pub medium_interval: Duration,
    pub medium_window: Duration,
    pub slow_interval: Duration,
    pub max_watch: Duration,
}

impl Default for LinkWatchSchedule {
    fn default() -> Self {
        Self {
            fast_interval: Duration::from_secs(4),
            fast_window: Duration::from_secs(3 * 60),
            medium_interval: Duration::from_secs(15),
            medium_window: Duration::from_secs(10 * 60),
            slow_interval: Duration::from_secs(60),
            max_watch: Duration::from_secs(15 * 60),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FinanceState {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    lifetime_slots_used: u32,
    #[serde(default)]
    counted_item_hashes: Vec<String>,
    #[serde(default)]
    merchant_logos_synced: HashSet<String>,
    #[serde(default)]
    institution_logos_synced: HashSet<String>,
    #[serde(default)]
    net_worth_days: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending_link_tokens: Vec<PendingLinkToken>,
    #[serde(default)]
    items: Vec<FinanceItem>,
    #[serde(default)]
    accounts: Vec<FinanceAccount>,
    #[serde(default)]
    transactions: Vec<FinanceTransaction>,
}

fn default_version() -> u32 {
    1
}

pub struct Finance {
    data_dir: PathBuf,
    prod_url: String,
    sandbox_url: String,
    open_system_browser: bool,
    link_watch_schedule: Option<LinkWatchSchedule>,
    client: reqwest::Client,
    state: Mutex<FinanceState>,
    file_write: Mutex<()>,
    sync_gate: tokio::sync::Mutex<()>,
    link_complete_gate: tokio::sync::Mutex<()>,
    completed_link_tokens: Mutex<HashMap<String, Instant>>,
    link_watcher_running: AtomicBool,
    link_watcher_wake: tokio::sync::Notify,
    loopback_cancel: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    #[cfg(test)]
    last_loopback_url: Mutex<Option<String>>,
}

struct LinkExchangeError {
    permanent_token_error: bool,
    message: String,
}

enum LinkTokenCheck {
    Pending,
    AlreadyCompleted,
    Completed {
        snapshot: FinanceSnapshot,
        item_ids: Vec<String>,
    },
}

#[derive(Debug, Clone)]
struct PlaidError {
    status: u16,
    error_code: Option<String>,
    error_type: Option<String>,
    error_message: String,
}

impl PlaidError {
    fn is_item_gone(&self) -> bool {
        matches!(
            self.error_code.as_deref(),
            Some("ITEM_NOT_FOUND" | "INVALID_ACCESS_TOKEN")
        )
    }

    fn is_sync_mutation(&self) -> bool {
        self.error_code.as_deref() == Some("TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION")
    }

    fn is_link_token_gone(&self) -> bool {
        matches!(
            self.error_code.as_deref(),
            Some("INVALID_LINK_TOKEN" | "EXPIRED")
        )
    }

    fn is_public_token_gone(&self) -> bool {
        matches!(
            self.error_code.as_deref(),
            Some("INVALID_PUBLIC_TOKEN" | "PUBLIC_TOKEN_EXPIRED")
        )
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn item_token_key(item_id: &str) -> String {
    let hex = sha256_hex(item_id);
    format!("PLAID_ITEM_TOKEN_{}", &hex[..32])
}

fn random_hex_32() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Could not generate a secure nonce for Plaid sign-in.".to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn valid_plaid_credential(value: &str) -> bool {
    let len = value.len();
    (8..=96).contains(&len)
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn client_id_hint_for(client_id: &str) -> String {
    let tail: String = client_id
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("••••{tail}")
}

/// Format Plaid's `personal_finance_category.primary` (`"FOOD_AND_DRINK"` -> `"Food and drink"`).
pub(crate) fn format_plaid_category(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Other".to_string();
    }
    let lowered = trimmed.replace('_', " ").to_lowercase();
    let mut chars = lowered.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => "Other".to_string(),
    }
}

fn extract_category(tx: &Value) -> String {
    if let Some(primary) = tx["personal_finance_category"]["primary"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        return format_plaid_category(primary);
    }
    if let Some(legacy) = tx["category"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return legacy.trim().to_string();
    }
    "Other".to_string()
}

fn parse_account(raw: &Value, item_id: &str, institution_name: &str) -> Option<FinanceAccount> {
    let account_id = raw["account_id"].as_str()?.trim();
    if account_id.is_empty() {
        return None;
    }
    let name = raw["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Account")
        .trim()
        .to_string();
    let official_name = raw["official_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mask = raw["mask"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let kind = raw["type"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("other")
        .to_string();
    let subtype = raw["subtype"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let balances = &raw["balances"];
    let current_balance = balances["current"].as_f64().filter(|n| n.is_finite());
    let available_balance = balances["available"].as_f64().filter(|n| n.is_finite());
    let limit = balances["limit"].as_f64().filter(|n| n.is_finite());
    let currency = balances["iso_currency_code"]
        .as_str()
        .or_else(|| balances["unofficial_currency_code"].as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("USD")
        .to_string();

    Some(FinanceAccount {
        account_id: account_id.to_string(),
        item_id: item_id.to_string(),
        institution_name: institution_name.to_string(),
        name,
        official_name,
        mask,
        kind,
        subtype,
        current_balance,
        available_balance,
        limit,
        currency,
    })
}

// Keep merchant artwork on Plaid's image service and bound the phone snapshot size.
fn merchant_logo_url(value: &Value) -> Option<String> {
    let raw = value.as_str()?.trim();
    if raw.len() > 512 {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some("plaid-merchant-logos.plaid.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= 512)
        .then(|| url.to_string())
}

/// Cap stored bank logos to 64 KiB base64 (~48 KiB PNG) so snapshots stay compact.
const MAX_INSTITUTION_LOGO_B64_LEN: usize = 65_536;
const MAX_INSTITUTION_LOGO_BYTES: usize = 49_152;
/// PNG 8-byte signature followed by the mandatory 13-byte IHDR chunk header.
const PNG_IHDR_PREFIX: &[u8; 16] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
/// Minimum byte length of PNG signature (8) + complete IHDR chunk (4 len + 4 type + 13 data + 4 CRC).
const MIN_PNG_BYTES: usize = 33;

/// Validate Plaid's base64-encoded institution PNG logo and return a canonical `data:` URL.
fn institution_logo_data_url(value: &Value) -> Option<String> {
    use base64::Engine as _;

    let raw = value.as_str()?;
    if raw.is_empty() || raw.len() > MAX_INSTITUTION_LOGO_B64_LEN * 2 {
        return None;
    }
    let cleaned: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if cleaned.is_empty() || cleaned.len() > MAX_INSTITUTION_LOGO_B64_LEN {
        return None;
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .ok()?;
    if decoded.len() < MIN_PNG_BYTES
        || decoded.len() > MAX_INSTITUTION_LOGO_BYTES
        || !decoded.starts_with(PNG_IHDR_PREFIX)
    {
        return None;
    }
    let canonical = base64::engine::general_purpose::STANDARD.encode(&decoded);
    if canonical.len() > MAX_INSTITUTION_LOGO_B64_LEN {
        return None;
    }
    Some(format!("data:image/png;base64,{canonical}"))
}

fn parse_transaction(raw: &Value, item_id: &str) -> Option<FinanceTransaction> {
    let transaction_id = raw["transaction_id"].as_str()?.trim();
    let account_id = raw["account_id"].as_str()?.trim();
    if transaction_id.is_empty() || account_id.is_empty() {
        return None;
    }
    let amount = raw["amount"].as_f64().filter(|n| n.is_finite())?;
    let merchant_name = raw["merchant_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let name = raw["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(merchant_name.as_deref())
        .unwrap_or("Transaction")
        .to_string();
    let currency = raw["iso_currency_code"]
        .as_str()
        .or_else(|| raw["unofficial_currency_code"].as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("USD")
        .to_string();
    let date = raw["date"]
        .as_str()
        .or_else(|| raw["authorized_date"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("1970-01-01")
        .to_string();
    let pending = raw["pending"].as_bool().unwrap_or(false);
    let category = extract_category(raw);

    Some(FinanceTransaction {
        transaction_id: transaction_id.to_string(),
        item_id: item_id.to_string(),
        account_id: account_id.to_string(),
        name,
        merchant_name,
        logo_url: merchant_logo_url(&raw["logo_url"]),
        amount,
        currency,
        date,
        pending,
        category,
        reversed: false,
    })
}

fn is_money_movement_category(category: &str) -> bool {
    [
        format_plaid_category("LOAN_PAYMENTS"),
        format_plaid_category("TRANSFER_IN"),
        format_plaid_category("TRANSFER_OUT"),
    ]
    .iter()
    .any(|c| c == category)
}

fn compute_category_spending(
    transactions: &[FinanceTransaction],
) -> (Vec<FinanceCategorySpend>, Option<String>, Option<String>) {
    let mut totals: BTreeMap<String, (f64, u32)> = BTreeMap::new();
    let mut min_date: Option<&str> = None;
    let mut max_date: Option<&str> = None;

    for tx in transactions {
        // Plaid positive amounts are purchases/outflows; negative amounts are payments/refunds.
        if !(tx.amount > 0.0) || !tx.amount.is_finite() {
            continue;
        }
        // Card payments, returned payments and transfers move money between
        // accounts; they are not spending. A returned card payment posts as a
        // positive LOAN_PAYMENTS charge and would otherwise top the chart.
        if tx.reversed || is_money_movement_category(&tx.category) {
            continue;
        }
        let entry = totals.entry(tx.category.clone()).or_insert((0.0, 0));
        entry.0 += tx.amount;
        entry.1 += 1;
        if min_date.is_none_or(|d| tx.date.as_str() < d) {
            min_date = Some(tx.date.as_str());
        }
        if max_date.is_none_or(|d| tx.date.as_str() > d) {
            max_date = Some(tx.date.as_str());
        }
    }

    let mut categories: Vec<FinanceCategorySpend> = totals
        .into_iter()
        .map(|(category, (amount, count))| FinanceCategorySpend {
            category,
            amount: (amount * 100.0).round() / 100.0,
            count,
        })
        .collect();
    categories.sort_by(|a, b| {
        b.amount
            .partial_cmp(&a.amount)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.category.cmp(&b.category))
    });

    (
        categories,
        min_date.map(str::to_string),
        max_date.map(str::to_string),
    )
}

/// Plaid's maximum. Only applies to banks linked after this change; an
/// existing link keeps the history window it was created with.
const TRANSACTIONS_DAYS_REQUESTED: u32 = 730;

const RETURNED_PAYMENT_WINDOW_DAYS: i64 = 30;

/// Days since 1970-01-01 for an ISO `YYYY-MM-DD` date (Howard Hinnant's civil-days formula).
fn iso_day_number(date: &str) -> Option<i64> {
    let mut parts = date.get(..10)?.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

fn cents(amount: f64) -> i64 {
    (amount * 100.0).round() as i64
}

/// Pairs each returned card payment with the payment it undid, and marks both.
///
/// A bank that bounces an autopay posts the same amount back as a positive
/// "Loan payments" charge on the same card a few days later. Neither row is a
/// payment that happened, so both are flagged. Each payment pairs at most once,
/// with the latest matching payment on or before the return, within 30 days.
///
/// Only credit accounts are paired: on a checking account Plaid's signs are
/// flipped (a payment out is positive), so the same rule would pair a refund
/// with a successful retry.
fn mark_returned_payments(transactions: &mut [FinanceTransaction], accounts: &[FinanceAccount]) {
    let loan = format_plaid_category("LOAN_PAYMENTS");
    let credit: HashSet<&str> = accounts
        .iter()
        .filter(|a| a.kind.eq_ignore_ascii_case("credit"))
        .map(|a| a.account_id.as_str())
        .collect();
    let mut returns: Vec<usize> = (0..transactions.len())
        .filter(|&i| {
            let tx = &transactions[i];
            tx.category == loan
                && credit.contains(tx.account_id.as_str())
                && tx.amount > 0.0
                && tx.amount.is_finite()
                && !tx.pending
        })
        .collect();
    returns.sort_by(|&a, &b| transactions[a].date.cmp(&transactions[b].date));
    for r in returns {
        let (ret_account, ret_cents, ret_date) = {
            let tx = &transactions[r];
            (tx.account_id.clone(), cents(tx.amount), tx.date.clone())
        };
        let Some(ret_day) = iso_day_number(&ret_date) else { continue };
        let best = (0..transactions.len())
            .filter(|&i| {
                let tx = &transactions[i];
                !tx.reversed
                    && !tx.pending
                    && tx.amount.is_finite()
                    && tx.category == loan
                    && tx.account_id == ret_account
                    && tx.amount < 0.0
                    && cents(-tx.amount) == ret_cents
                    && iso_day_number(&tx.date)
                        .is_some_and(|d| d <= ret_day && ret_day - d <= RETURNED_PAYMENT_WINDOW_DAYS)
            })
            .max_by(|&a, &b| transactions[a].date.cmp(&transactions[b].date));
        if let Some(p) = best {
            transactions[p].reversed = true;
            transactions[r].reversed = true;
        }
    }
}

/// Spending per calendar month, newest first, using the same rules as the
/// all-time category list.
fn compute_monthly_spending(transactions: &[FinanceTransaction]) -> Vec<FinanceMonthSpend> {
    let mut by_month: BTreeMap<String, Vec<FinanceTransaction>> = BTreeMap::new();
    for tx in transactions {
        if iso_day_number(&tx.date).is_some() {
            if let Some(month) = tx.date.get(..7) {
                by_month.entry(month.to_string()).or_default().push(tx.clone());
            }
        }
    }
    by_month
        .into_iter()
        .rev()
        .filter_map(|(month, txs)| {
            let (categories, _, _) = compute_category_spending(&txs);
            if categories.is_empty() {
                return None;
            }
            let total = categories.iter().map(|c| c.amount).sum::<f64>();
            Some(FinanceMonthSpend {
                month,
                total: (total * 100.0).round() / 100.0,
                categories,
            })
        })
        .collect()
}

const KEYCHAIN_TIMEOUT: Duration = Duration::from_secs(10);
const KEYCHAIN_TIMEOUT_MSG: &str =
    "macOS Keychain on this Mac did not respond (it may be locked or waiting for a Keychain prompt on your Mac screen). Check your Mac to unlock or allow Keychain access, then try again.";

async fn blocking_keys_with_timeout<T: Send + 'static>(
    timeout: Duration,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    match tokio::time::timeout(timeout, tokio::task::spawn_blocking(work)).await {
        Ok(joined) => joined.map_err(|_| "The key store stopped answering.".to_string())?,
        Err(_) => Err(KEYCHAIN_TIMEOUT_MSG.to_string()),
    }
}

async fn blocking_keys<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    blocking_keys_with_timeout(KEYCHAIN_TIMEOUT, work).await
}

async fn read_key_status_and_creds() -> Result<(FinanceKeySource, Option<(String, String)>), String> {
    blocking_keys(|| {
        let names = vec![KEY_CLIENT_ID.to_string(), KEY_SECRET.to_string()];
        let states = apex_adapters::keys::status(&names);
        let id_state = states.first().copied().unwrap_or(KeyState::Missing);
        let secret_state = states.get(1).copied().unwrap_or(KeyState::Missing);
        let source = match (id_state, secret_state) {
            (KeyState::Saved, KeyState::Saved) => FinanceKeySource::Saved,
            (KeyState::Missing, _) | (_, KeyState::Missing) => FinanceKeySource::Missing,
            _ => FinanceKeySource::Environment,
        };
        if source == FinanceKeySource::Missing {
            return Ok((FinanceKeySource::Missing, None));
        }
        let client_id = apex_adapters::keys::lookup(KEY_CLIENT_ID);
        let secret = apex_adapters::keys::lookup(KEY_SECRET);
        match (client_id, secret) {
            (Some(cid), Some(sec)) => Ok((source, Some((cid, sec)))),
            _ => Ok((FinanceKeySource::Missing, None)),
        }
    })
    .await
}

fn load_state_file(path: &Path) -> FinanceState {
    let Ok(text) = std::fs::read_to_string(path) else {
        return FinanceState {
            version: 1,
            ..Default::default()
        };
    };
    serde_json::from_str(&text).unwrap_or_else(|err| {
        eprintln!("[apex-deck] could not parse finance.json ({err}); starting with empty cache");
        FinanceState {
            version: 1,
            ..Default::default()
        }
    })
}

fn write_state_file_atomic(path: &Path, state: &FinanceState) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("Could not save Finance data: {e}");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(fail)?;
    }
    let temp = path.with_extension("json.tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temp).map_err(fail)?;
    #[cfg(unix)]
    std::fs::set_permissions(&temp, std::os::unix::fs::PermissionsExt::from_mode(0o600)).map_err(fail)?;
    let encoded = serde_json::to_vec_pretty(state).map_err(|e| format!("Could not serialize Finance data: {e}"))?;
    file.write_all(&encoded).map_err(fail)?;
    file.sync_all().map_err(fail)?;
    std::fs::rename(&temp, path).map_err(fail)
}

/// Where Plaid's Hosted Link sends the browser when sign-in ends (finished or
/// exited). Fixed here and never taken from a client, so it can't become an
/// open redirect. The iPhone sheet and the Mac sign-in window both watch for it.
pub const IN_APP_COMPLETION_REDIRECT: &str = "apexdeck-bank://link-complete";

/// The `hosted_link` object for `/link/token/create`. `in_app_return` asks
/// Plaid to finish on [`IN_APP_COMPLETION_REDIRECT`] so the in-app sheet or
/// window can close itself. `is_mobile_app` stays unset (browser OAuth only).
fn hosted_link_options(in_app_return: bool) -> Value {
    if in_app_return {
        json!({ "completion_redirect_uri": IN_APP_COMPLETION_REDIRECT })
    } else {
        json!({})
    }
}

fn valid_hosted_link_url(url: &str, allow_loopback: bool) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    match parsed.scheme() {
        "https" => parsed.host_str().is_some_and(|host| {
            let h = host.to_ascii_lowercase();
            h == "plaid.com" || h.ends_with(".plaid.com")
        }),
        "http" if allow_loopback => matches!(parsed.host_str(), Some("127.0.0.1" | "localhost")),
        _ => false,
    }
}

fn launch_local_loopback_browser(url: &str) -> Result<(), String> {
    if !url.starts_with("http://127.0.0.1:") {
        return Err("Refusing to launch non-loopback browser address.".into());
    }
    let mut command = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open the default browser on this machine: {e}"))
}

fn loopback_link_html(link_token: &str, nonce: &str) -> String {
    let token_json = serde_json::to_string(link_token).unwrap_or_else(|_| "\"\"".into());
    let exchange_path = format!("/{nonce}/exchange");
    let exit_path = format!("/{nonce}/exit");
    let exchange_json = serde_json::to_string(&exchange_path).unwrap_or_else(|_| "\"\"".into());
    let exit_json = serde_json::to_string(&exit_path).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline' https://cdn.plaid.com; frame-src https://cdn.plaid.com https://*.plaid.com; connect-src 'self' https://*.plaid.com; style-src 'unsafe-inline'; img-src data: https://*.plaid.com">
<title>Apex Deck · Link Bank</title>
<style>
  body {{ margin: 0; min-height: 100vh; display: grid; place-items: center; background: #090d12; color: #e8eef6; font: 15px/1.5 -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; }}
  main {{ max-width: 420px; padding: 28px; border: 1px solid #1e293b; border-radius: 20px; background: #10161f; text-align: center; }}
  h1 {{ font-size: 18px; margin: 0 0 8px; }}
  p {{ color: #94a3b8; margin: 0 0 16px; }}
  button {{ min-height: 42px; padding: 0 18px; border-radius: 999px; border: 0; background: #34d399; color: #052e16; font: 600 14px inherit; cursor: pointer; }}
  button[hidden] {{ display: none; }}
</style>
</head>
<body>
<main>
  <h1 id="title">Opening Plaid Link…</h1>
  <p id="status">Finish signing in to your bank here. Apex Deck updates automatically once complete.</p>
  <button id="retry" type="button" hidden>Open Plaid Link</button>
</main>
<script src="https://cdn.plaid.com/link/v2/stable/link-initialize.js"></script>
<script>
(() => {{
  const token = {token_json};
  const exchangeUrl = {exchange_json};
  const exitUrl = {exit_json};
  const titleEl = document.getElementById('title');
  const statusEl = document.getElementById('status');
  const retryBtn = document.getElementById('retry');
  if (!window.Plaid) {{
    titleEl.textContent = 'Could not load Plaid Link';
    statusEl.textContent = 'Check your network connection and start again from Apex Deck.';
    return;
  }}
  const handler = window.Plaid.create({{
    token,
    onSuccess: async (public_token, metadata) => {{
      titleEl.textContent = 'Saving connection to Keychain…';
      statusEl.textContent = 'Syncing accounts and recent purchases…';
      retryBtn.hidden = true;
      try {{
        const inst = (metadata && metadata.institution) || {{}};
        const res = await fetch(exchangeUrl, {{
          method: 'POST',
          headers: {{ 'Content-Type': 'application/json' }},
          body: JSON.stringify({{
            publicToken: public_token,
            institutionId: inst.institution_id || null,
            institutionName: inst.name || null
          }})
        }});
        const body = await res.json().catch(() => ({{}}));
        if (!res.ok) throw new Error(body.error || ('HTTP ' + res.status));
        titleEl.textContent = 'Bank linked';
        statusEl.textContent = body.warning
          ? (body.warning + ' You can close this tab and return to Apex Deck.')
          : 'You can close this tab and return to Apex Deck.';
      }} catch (err) {{
        titleEl.textContent = 'Could not finish linking';
        statusEl.textContent = String(err && err.message ? err.message : err);
      }}
    }},
    onExit: (err) => {{
      if (err) {{
        titleEl.textContent = 'Sign-in stopped';
        statusEl.textContent = (err.display_message || err.error_message || 'Plaid Link closed with an error.') + ' Start again from Apex Deck.';
        retryBtn.hidden = true;
        fetch(exitUrl, {{ method: 'POST' }}).catch(() => {{}});
      }} else {{
        titleEl.textContent = 'Sign-in cancelled';
        statusEl.textContent = 'You can close this tab or tap below to reopen.';
        retryBtn.hidden = false;
      }}
    }}
  }});
  retryBtn.addEventListener('click', () => {{
    titleEl.textContent = 'Opening Plaid Link…';
    statusEl.textContent = 'Finish signing in to your bank here. Apex Deck updates automatically once complete.';
    retryBtn.hidden = true;
    handler.open();
  }});
  handler.open();
}})();
</script>
</body>
</html>"#
    )
}

impl Finance {
    pub fn new(data_dir: PathBuf) -> Arc<Self> {
        Self::with_options(
            data_dir,
            PLAID_PROD_URL.to_string(),
            PLAID_SANDBOX_URL.to_string(),
            true,
            Some(LinkWatchSchedule::default()),
        )
    }

    #[cfg(test)]
    pub(crate) fn with_endpoints(
        data_dir: PathBuf,
        prod_url: String,
        sandbox_url: String,
        open_system_browser: bool,
    ) -> Arc<Self> {
        Self::with_options(data_dir, prod_url, sandbox_url, open_system_browser, None)
    }

    pub(crate) fn with_options(
        data_dir: PathBuf,
        prod_url: String,
        sandbox_url: String,
        open_system_browser: bool,
        link_watch_schedule: Option<LinkWatchSchedule>,
    ) -> Arc<Self> {
        let state = load_state_file(&data_dir.join(FINANCE_FILE));
        let client = reqwest::Client::builder()
            .timeout(HTTP_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Arc::new(Self {
            data_dir,
            prod_url: prod_url.trim_end_matches('/').to_string(),
            sandbox_url: sandbox_url.trim_end_matches('/').to_string(),
            open_system_browser,
            link_watch_schedule,
            client,
            state: Mutex::new(state),
            file_write: Mutex::new(()),
            sync_gate: tokio::sync::Mutex::new(()),
            link_complete_gate: tokio::sync::Mutex::new(()),
            completed_link_tokens: Mutex::new(HashMap::new()),
            link_watcher_running: AtomicBool::new(false),
            link_watcher_wake: tokio::sync::Notify::new(),
            loopback_cancel: Mutex::new(None),
            #[cfg(test)]
            last_loopback_url: Mutex::new(None),
        })
    }

    fn state_path(&self) -> PathBuf {
        self.data_dir.join(FINANCE_FILE)
    }

    fn persist_current(&self) -> Result<(), String> {
        let _guard = self.file_write.lock().unwrap();
        let snapshot = self.state.lock().unwrap().clone();
        write_state_file_atomic(&self.state_path(), &snapshot)
    }

    fn prune_pending_link_tokens(state: &mut FinanceState, now: i64) -> bool {
        let before = state.pending_link_tokens.len();
        state
            .pending_link_tokens
            .retain(|entry| now.saturating_sub(entry.created_at) < LINK_TOKEN_TTL_MS);
        state.pending_link_tokens.len() != before
    }

    fn remember_link_token(&self, token: &str) -> Result<(), String> {
        let now = now_ms();
        self.completed_link_tokens.lock().unwrap().remove(token);
        {
            let mut state = self.state.lock().unwrap();
            Self::prune_pending_link_tokens(&mut state, now);
            state
                .pending_link_tokens
                .retain(|entry| entry.link_token != token);
            state.pending_link_tokens.push(PendingLinkToken {
                link_token: token.to_string(),
                created_at: now,
                exchanged_public_token_hashes: Vec::new(),
            });
            if state.pending_link_tokens.len() > MAX_PENDING_LINK_TOKENS {
                let excess = state.pending_link_tokens.len() - MAX_PENDING_LINK_TOKENS;
                state.pending_link_tokens.drain(..excess);
            }
        }
        self.persist_current()
    }

    fn has_pending_link_token(&self, token: &str) -> bool {
        let now = now_ms();
        let (found, pruned) = {
            let mut state = self.state.lock().unwrap();
            let pruned = Self::prune_pending_link_tokens(&mut state, now);
            let found = state
                .pending_link_tokens
                .iter()
                .any(|entry| entry.link_token == token);
            (found, pruned)
        };
        if pruned {
            let _ = self.persist_current();
        }
        found
    }

    fn pending_link_tokens_snapshot(&self) -> Vec<PendingLinkToken> {
        let now = now_ms();
        let (tokens, pruned) = {
            let mut state = self.state.lock().unwrap();
            let pruned = Self::prune_pending_link_tokens(&mut state, now);
            (state.pending_link_tokens.clone(), pruned)
        };
        if pruned {
            let _ = self.persist_current();
        }
        tokens
    }

    fn exchanged_public_token_hashes(&self, token: &str) -> HashSet<String> {
        let state = self.state.lock().unwrap();
        state
            .pending_link_tokens
            .iter()
            .find(|entry| entry.link_token == token)
            .map(|entry| entry.exchanged_public_token_hashes.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn record_exchanged_public_token(&self, token: &str, public_token_hash: String) {
        let changed = {
            let mut state = self.state.lock().unwrap();
            if let Some(entry) = state
                .pending_link_tokens
                .iter_mut()
                .find(|entry| entry.link_token == token)
            {
                if !entry.exchanged_public_token_hashes.contains(&public_token_hash) {
                    entry.exchanged_public_token_hashes.push(public_token_hash);
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if changed {
            let _ = self.persist_current();
        }
    }

    fn remove_pending_link_token(&self, token: &str) {
        let now = now_ms();
        let changed = {
            let mut state = self.state.lock().unwrap();
            let pruned = Self::prune_pending_link_tokens(&mut state, now);
            let before = state.pending_link_tokens.len();
            state
                .pending_link_tokens
                .retain(|entry| entry.link_token != token);
            pruned || state.pending_link_tokens.len() != before
        };
        if changed {
            let _ = self.persist_current();
        }
    }

    fn mark_link_token_completed(&self, token: &str) {
        {
            let mut completed = self.completed_link_tokens.lock().unwrap();
            completed.retain(|_, done_at| done_at.elapsed() < COMPLETED_LINK_TOKEN_TTL);
            completed.insert(token.to_string(), Instant::now());
        }
        self.remove_pending_link_token(token);
    }

    fn is_link_token_completed(&self, token: &str) -> bool {
        let mut completed = self.completed_link_tokens.lock().unwrap();
        completed.retain(|_, done_at| done_at.elapsed() < COMPLETED_LINK_TOKEN_TTL);
        completed.contains_key(token)
    }

    pub fn start_pending_link_recovery(
        self: &Arc<Self>,
        runtime: tokio::runtime::Handle,
        on_changed: Arc<dyn Fn() + Send + Sync>,
    ) {
        if !self.pending_link_tokens_snapshot().is_empty() {
            self.ensure_pending_link_watcher(runtime, on_changed);
        }
    }

    fn ensure_pending_link_watcher(
        self: &Arc<Self>,
        runtime: tokio::runtime::Handle,
        on_changed: Arc<dyn Fn() + Send + Sync>,
    ) {
        let Some(schedule) = self.link_watch_schedule else {
            return;
        };
        if self.link_watcher_running.swap(true, Ordering::AcqRel) {
            self.link_watcher_wake.notify_one();
            return;
        }
        let weak = Arc::downgrade(self);
        runtime.spawn(async move {
            struct ClearRunning(std::sync::Weak<Finance>);
            impl Drop for ClearRunning {
                fn drop(&mut self) {
                    if let Some(finance) = self.0.upgrade() {
                        finance.link_watcher_running.store(false, Ordering::Release);
                    }
                }
            }
            let _guard = ClearRunning(weak.clone());
            let max_watch_ms = schedule.max_watch.as_millis().min(i64::MAX as u128) as i64;
            let fast_window_ms = schedule.fast_window.as_millis().min(i64::MAX as u128) as i64;
            let medium_window_ms = schedule.medium_window.as_millis().min(i64::MAX as u128) as i64;

            loop {
                let Some(finance) = weak.upgrade() else { break };
                let pending = finance.pending_link_tokens_snapshot();
                let next_wait = pending
                    .iter()
                    .map(|entry| entry.created_at)
                    .max()
                    .and_then(|newest_created| {
                        let age_ms = now_ms().saturating_sub(newest_created);
                        if age_ms >= max_watch_ms {
                            None
                        } else if age_ms < fast_window_ms {
                            Some(schedule.fast_interval)
                        } else if age_ms < medium_window_ms {
                            Some(schedule.medium_interval)
                        } else {
                            Some(schedule.slow_interval)
                        }
                    });
                let Some(interval) = next_wait else {
                    // Release the running flag and double-check so a token minted right as
                    // we decide to exit cannot be stranded without an active watcher.
                    finance.link_watcher_running.store(false, Ordering::Release);
                    let recheck = finance.pending_link_tokens_snapshot();
                    let still_active = recheck
                        .iter()
                        .map(|entry| entry.created_at)
                        .max()
                        .is_some_and(|newest| now_ms().saturating_sub(newest) < max_watch_ms);
                    if still_active && !finance.link_watcher_running.swap(true, Ordering::AcqRel) {
                        continue;
                    }
                    break;
                };
                let woke = tokio::select! {
                    _ = tokio::time::sleep(interval) => false,
                    _ = finance.link_watcher_wake.notified() => true,
                };
                if woke {
                    // Re-evaluate interval immediately for a newly minted link token.
                    continue;
                }
                let pending = finance.pending_link_tokens_snapshot();
                if pending.is_empty() {
                    continue;
                }
                let Ok((_, Some(_))) = read_key_status_and_creds().await else {
                    break;
                };
                for entry in pending {
                    let _gate = finance.link_complete_gate.lock().await;
                    match finance.complete_link_token_locked(&entry.link_token).await {
                        Ok(LinkTokenCheck::Completed { .. }) => {
                            eprintln!("[apex-deck] recovered completed Plaid Hosted Link session");
                            on_changed();
                        }
                        Ok(LinkTokenCheck::Pending | LinkTokenCheck::AlreadyCompleted) => {}
                        Err(err) => {
                            eprintln!("[apex-deck] pending Plaid Hosted Link check deferred: {err}");
                        }
                    }
                }
            }
        });
    }

    async fn plaid_post_to(&self, base_url: &str, path: &str, body: &Value) -> Result<Value, PlaidError> {
        let url = format!("{}/{}", base_url.trim_end_matches('/'), path.trim_start_matches('/'));
        let response = self
            .client
            .post(&url)
            .json(body)
            .send()
            .await
            .map_err(|e| PlaidError {
                status: 0,
                error_code: None,
                error_type: None,
                error_message: format!("Could not reach Plaid: {}", sanitize_transport_error(&e)),
            })?;
        let status = response.status().as_u16();
        let parsed: Value = response.json().await.unwrap_or(Value::Null);
        if (200..300).contains(&status) {
            return Ok(parsed);
        }
        let error_code = parsed["error_code"].as_str().map(str::to_string);
        let error_type = parsed["error_type"].as_str().map(str::to_string);
        let error_message = parsed["display_message"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| parsed["error_message"].as_str().filter(|s| !s.trim().is_empty()))
            .map(str::to_string)
            .unwrap_or_else(|| format!("Plaid returned HTTP {status}."));
        Err(PlaidError {
            status,
            error_code,
            error_type,
            error_message,
        })
    }

    async fn plaid_post(&self, path: &str, body: &Value) -> Result<Value, PlaidError> {
        self.plaid_post_to(&self.prod_url, path, body).await
    }

    pub async fn snapshot(&self) -> Result<FinanceSnapshot, String> {
        let (key_source, creds) = read_key_status_and_creds().await?;
        let configured = creds.is_some();
        let client_id_hint = creds.as_ref().map(|(cid, _)| client_id_hint_for(cid));

        let mut state = self.state.lock().unwrap().clone();
        mark_returned_payments(&mut state.transactions, &state.accounts);
        let last_synced_at = state
            .items
            .iter()
            .filter_map(|item| item.last_synced_at)
            .max();
        let (categories, spend_from_date, spend_to_date) =
            compute_category_spending(&state.transactions);
        let months = compute_monthly_spending(&state.transactions);

        let net_worth_history = net_worth_history(&state, jiff::Zoned::now().date());

        Ok(FinanceSnapshot {
            net_worth_history,
            configured,
            key_source,
            client_id_hint,
            lifetime_slots_used: state.lifetime_slots_used,
            trial_slot_limit: PLAID_TRIAL_SLOT_LIMIT,
            last_synced_at,
            items: state.items,
            accounts: state.accounts,
            transactions: state.transactions,
            categories,
            spend_from_date,
            spend_to_date,
            months,
        })
    }

    pub async fn save_keys(&self, client_id: String, secret: String) -> Result<FinanceSnapshot, String> {
        let client_id = client_id.trim().to_string();
        let secret = secret.trim().to_string();
        if client_id.is_empty() || secret.is_empty() {
            return Err("Paste both your Plaid Client ID and Production / Trial secret.".into());
        }
        if !valid_plaid_credential(&client_id) || !valid_plaid_credential(&secret) {
            return Err("Plaid keys contain only letters, digits, hyphens and underscores.".into());
        }

        // Prevent orphaning linked Trial items under a different Plaid Client ID.
        let has_linked_items = !self.state.lock().unwrap().items.is_empty();
        if has_linked_items {
            let existing_id = blocking_keys(|| Ok(apex_adapters::keys::lookup(KEY_CLIENT_ID))).await?;
            if let Some(existing) = existing_id.filter(|existing| existing != &client_id) {
                let _ = existing;
                return Err(
                    "Unlink your connected banks before switching to a different Plaid Client ID, so Trial connections aren't orphaned."
                        .into(),
                );
            }
        }

        let probe = json!({
            "client_id": client_id,
            "secret": secret,
            "count": 1,
            "offset": 0,
            "country_codes": ["US"],
        });

        if let Err(prod_err) = self.plaid_post_to(&self.prod_url, "/institutions/get", &probe).await {
            // Check whether the user accidentally pasted their Sandbox secret instead of Production/Trial.
            let is_key_rejection = matches!(
                prod_err.error_code.as_deref(),
                Some("INVALID_API_KEYS" | "INVALID_FIELD" | "UNAUTHORIZED")
            ) || prod_err.error_type.as_deref() == Some("INVALID_INPUT")
                || prod_err.status == 400
                || prod_err.status == 401;
            if is_key_rejection && self.plaid_post_to(&self.sandbox_url, "/institutions/get", &probe).await.is_ok() {
                return Err(
                    "That secret is your Plaid Sandbox secret. Copy the Production (or Trial) secret from dashboard.plaid.com → Developers → Keys."
                        .into(),
                );
            }
            return Err(format!("Plaid rejected those keys: {}", prod_err.error_message));
        }

        let (cid, sec) = (client_id, secret);
        blocking_keys(move || {
            apex_adapters::keys::save(KEY_CLIENT_ID, &cid)?;
            if let Err(err) = apex_adapters::keys::save(KEY_SECRET, &sec) {
                let _ = apex_adapters::keys::remove(KEY_CLIENT_ID);
                return Err(err);
            }
            Ok(())
        })
        .await?;

        self.snapshot().await
    }

    pub async fn remove_keys(&self) -> Result<FinanceSnapshot, String> {
        if !self.state.lock().unwrap().items.is_empty() {
            return Err(
                "Unlink all connected banks before removing your Plaid keys, so Trial connections aren't stranded on Plaid."
                    .into(),
            );
        }

        let env_remains = blocking_keys(|| {
            let names = vec![KEY_CLIENT_ID.to_string(), KEY_SECRET.to_string()];
            let before = apex_adapters::keys::status(&names);
            let had_saved = before.contains(&KeyState::Saved);
            let had_env = before.contains(&KeyState::Environment);
            if !had_saved && had_env {
                return Err(
                    "Plaid keys come from this machine's environment variables (PLAID_CLIENT_ID / PLAID_SECRET) and cannot be removed from Keychain."
                        .into(),
                );
            }
            apex_adapters::keys::remove(KEY_CLIENT_ID)?;
            apex_adapters::keys::remove(KEY_SECRET)?;
            let after = apex_adapters::keys::status(&names);
            Ok(after.contains(&KeyState::Environment))
        })
        .await?;

        if env_remains {
            return Err(
                "Removed saved Plaid keys from Keychain, but PLAID_CLIENT_ID or PLAID_SECRET is still set in this machine's environment."
                    .into(),
            );
        }

        self.snapshot().await
    }

    async fn require_credentials(&self) -> Result<(String, String), String> {
        let (_, creds) = read_key_status_and_creds().await?;
        creds.ok_or_else(|| "Save your Plaid Trial keys first.".to_string())
    }

    async fn create_link_token(
        &self,
        client_id: &str,
        secret: &str,
        try_hosted_link: bool,
        in_app_return: bool,
    ) -> Result<(String, Option<String>), String> {
        let user_id = sha256_hex(&self.data_dir.to_string_lossy())[..24].to_string();
        // In-app return first; if Plaid ever refuses the completion address,
        // keep Hosted Link (plain `{}`) rather than dropping to inline Link.
        let hosted_attempts: &[bool] = match (try_hosted_link, in_app_return) {
            (false, _) => &[],
            (true, true) => &[true, false],
            (true, false) => &[false],
        };
        for &with_return in hosted_attempts {
            let hosted_body = json!({
                "client_id": client_id,
                "secret": secret,
                "client_name": "Apex Deck",
                "language": "en",
                "country_codes": ["US"],
                "user": { "client_user_id": user_id },
                "products": ["transactions"],
                "transactions": { "days_requested": TRANSACTIONS_DAYS_REQUESTED },
                "hosted_link": hosted_link_options(with_return)
            });
            match self.plaid_post("/link/token/create", &hosted_body).await {
                Ok(res) => {
                    if let Some(token) = res["link_token"].as_str().filter(|s| !s.is_empty()) {
                        let allow_loopback = !self.prod_url.starts_with("https://");
                        let hosted_url = res["hosted_link_url"]
                            .as_str()
                            .filter(|u| valid_hosted_link_url(u, allow_loopback))
                            .map(str::to_string);
                        return Ok((token.to_string(), hosted_url));
                    }
                }
                Err(err) => eprintln!(
                    "[apex-deck] Plaid Hosted Link token failed (in-app return: {with_return}): {} {}",
                    err.error_code.as_deref().unwrap_or("-"),
                    err.error_message
                ),
            }
        }

        let standard_body = json!({
            "client_id": client_id,
            "secret": secret,
            "client_name": "Apex Deck",
            "language": "en",
            "country_codes": ["US"],
            "user": { "client_user_id": user_id },
            "products": ["transactions"],
            "transactions": { "days_requested": TRANSACTIONS_DAYS_REQUESTED }
        });
        let res = self
            .plaid_post("/link/token/create", &standard_body)
            .await
            .map_err(|e| format!("Could not start Plaid Link: {}", e.error_message))?;
        let token = res["link_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Plaid did not return a link_token.".to_string())?;
        Ok((token.to_string(), None))
    }

    pub async fn link_begin(
        self: &Arc<Self>,
        host_browser: bool,
        in_app_return: bool,
        on_changed: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<FinanceLinkSession, String> {
        let (client_id, secret) = self.require_credentials().await?;

        if !host_browser {
            let (link_token, hosted_link_url) =
                self.create_link_token(&client_id, &secret, true, in_app_return).await?;
            self.remember_link_token(&link_token)?;
            if hosted_link_url.is_some() {
                self.ensure_pending_link_watcher(tokio::runtime::Handle::current(), on_changed);
            }
            return Ok(FinanceLinkSession {
                link_token: Some(link_token),
                hosted_link_url,
                host_browser_opened: false,
            });
        }

        // Host browser 1-shot loopback flow on `127.0.0.1:0/<32-byte-nonce>`:
        // cancel any prior pending flow first.
        if let Some(prev) = self.loopback_cancel.lock().unwrap().take() {
            let _ = prev.send(());
        }

        let (link_token, _) = self.create_link_token(&client_id, &secret, false, false).await?;
        let nonce = random_hex_32()?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("Could not start local Plaid handoff listener: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("Could not read local Plaid handoff port: {e}"))?
            .port();
        let url = format!("http://127.0.0.1:{port}/{nonce}");
        #[cfg(test)]
        {
            *self.last_loopback_url.lock().unwrap() = Some(url.clone());
        }
        if self.open_system_browser {
            launch_local_loopback_browser(&url)?;
        }

        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        *self.loopback_cancel.lock().unwrap() = Some(cancel_tx);

        let finance = Arc::clone(self);
        tokio::spawn(async move {
            run_loopback_handoff(listener, port, nonce, link_token, finance, on_changed, cancel_rx).await;
        });

        Ok(FinanceLinkSession {
            link_token: None,
            hosted_link_url: None,
            host_browser_opened: true,
        })
    }

    pub async fn link_complete(&self, link_token: String) -> Result<FinanceLinkCompleteReply, String> {
        let link_token = link_token.trim().to_string();
        if link_token.is_empty() {
            return Err(
                "This bank sign-in session expired or wasn't started on this machine. Tap Link to start a new one."
                    .into(),
            );
        }
        let _gate = self.link_complete_gate.lock().await;
        match self.complete_link_token_locked(&link_token).await? {
            LinkTokenCheck::Completed { snapshot, .. } => Ok(FinanceLinkCompleteReply {
                completed: true,
                snapshot,
            }),
            LinkTokenCheck::AlreadyCompleted => Ok(FinanceLinkCompleteReply {
                completed: true,
                snapshot: self.snapshot().await?,
            }),
            LinkTokenCheck::Pending => Ok(FinanceLinkCompleteReply {
                completed: false,
                snapshot: self.snapshot().await?,
            }),
        }
    }

    async fn complete_link_token_locked(&self, link_token: &str) -> Result<LinkTokenCheck, String> {
        if self.is_link_token_completed(link_token) {
            return Ok(LinkTokenCheck::AlreadyCompleted);
        }
        if !self.has_pending_link_token(link_token) {
            return Err(
                "This bank sign-in session expired or wasn't started on this machine. Tap Link to start a new one."
                    .into(),
            );
        }
        let (client_id, secret) = self.require_credentials().await?;
        let res = match self
            .plaid_post(
                "/link/token/get",
                &json!({
                    "client_id": client_id,
                    "secret": secret,
                    "link_token": link_token,
                }),
            )
            .await
        {
            Ok(body) => body,
            Err(err) => {
                if err.is_link_token_gone() {
                    self.remove_pending_link_token(link_token);
                }
                return Err(format!("Could not check bank sign-in status: {}", err.error_message));
            }
        };

        let results = extract_hosted_public_tokens(&res);
        if results.is_empty() {
            // Plaid returns empty link_sessions until the user finishes signing in / OAuth;
            // keep the token pending so the watcher or later link_complete can recover it.
            return Ok(LinkTokenCheck::Pending);
        }

        let already_exchanged = self.exchanged_public_token_hashes(link_token);
        let remaining: Vec<(String, String, Option<String>, Option<String>)> = results
            .into_iter()
            .filter_map(|(public_token, inst_id, inst_name)| {
                let pt_hash = sha256_hex(public_token.trim());
                if already_exchanged.contains(&pt_hash) {
                    None
                } else {
                    Some((public_token, pt_hash, inst_id, inst_name))
                }
            })
            .collect();

        if remaining.is_empty() {
            self.mark_link_token_completed(link_token);
            return Ok(LinkTokenCheck::AlreadyCompleted);
        }

        let mut last_snapshot: Option<FinanceSnapshot> = None;
        let mut item_ids: Vec<String> = Vec::new();
        let mut first_err: Option<LinkExchangeError> = None;
        let mut any_transient_err = false;
        let mut all_permanent_token_err = true;

        for (public_token, pt_hash, inst_id, inst_name) in remaining {
            match self
                .link_exchange_checked(public_token, inst_id, inst_name)
                .await
            {
                Ok((item_id, snapshot)) => {
                    // Record immediately so retries for another bank in the same Hosted Link
                    // session never re-exchange this single-use public_token.
                    self.record_exchanged_public_token(link_token, pt_hash);
                    item_ids.push(item_id);
                    last_snapshot = Some(snapshot);
                    all_permanent_token_err = false;
                }
                Err(err) => {
                    if !err.permanent_token_error {
                        any_transient_err = true;
                        all_permanent_token_err = false;
                    }
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }
        }

        if let Some(snapshot) = last_snapshot {
            if !any_transient_err {
                self.mark_link_token_completed(link_token);
            }
            return Ok(LinkTokenCheck::Completed { snapshot, item_ids });
        }

        if all_permanent_token_err {
            if !already_exchanged.is_empty() {
                self.mark_link_token_completed(link_token);
            } else {
                self.remove_pending_link_token(link_token);
            }
        }
        Err(first_err
            .map(|e| e.message)
            .unwrap_or_else(|| "Could not finish linking bank.".into()))
    }

    async fn reconcile_pending_links(&self) -> HashSet<String> {
        let mut recovered = HashSet::new();
        let pending = self.pending_link_tokens_snapshot();
        if pending.is_empty() {
            return recovered;
        }
        let Ok((_, Some(_))) = read_key_status_and_creds().await else {
            return recovered;
        };
        for entry in pending {
            let _gate = self.link_complete_gate.lock().await;
            if let Ok(LinkTokenCheck::Completed { item_ids, .. }) =
                self.complete_link_token_locked(&entry.link_token).await
            {
                eprintln!("[apex-deck] recovered completed Plaid Hosted Link session during sync");
                recovered.extend(item_ids);
            }
        }
        recovered
    }

    pub async fn link_exchange(
        &self,
        public_token: String,
        institution_id: Option<String>,
        institution_name: Option<String>,
    ) -> Result<FinanceSnapshot, String> {
        self.link_exchange_checked(public_token, institution_id, institution_name)
            .await
            .map(|(_, snapshot)| snapshot)
            .map_err(|err| err.message)
    }

    async fn link_exchange_checked(
        &self,
        public_token: String,
        institution_id: Option<String>,
        institution_name: Option<String>,
    ) -> Result<(String, FinanceSnapshot), LinkExchangeError> {
        let public_token = public_token.trim().to_string();
        if public_token.is_empty() {
            return Err(LinkExchangeError {
                permanent_token_error: true,
                message: "Missing Plaid public_token.".into(),
            });
        }
        let (client_id, secret) = self
            .require_credentials()
            .await
            .map_err(|message| LinkExchangeError {
                permanent_token_error: false,
                message,
            })?;

        let exchange = self
            .plaid_post(
                "/item/public_token/exchange",
                &json!({
                    "client_id": client_id,
                    "secret": secret,
                    "public_token": public_token,
                }),
            )
            .await
            .map_err(|e| LinkExchangeError {
                permanent_token_error: e.is_public_token_gone(),
                message: format!("Could not finish linking bank: {}", e.error_message),
            })?;

        let access_token = exchange["access_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| LinkExchangeError {
                permanent_token_error: false,
                message: "Plaid did not return an access_token.".to_string(),
            })?
            .to_string();
        let item_id = exchange["item_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| LinkExchangeError {
                permanent_token_error: false,
                message: "Plaid did not return an item_id.".to_string(),
            })?
            .to_string();

        let token_key = item_token_key(&item_id);
        let token_for_save = access_token.clone();
        blocking_keys(move || apex_adapters::keys::save(&token_key, &token_for_save))
            .await
            .map_err(|message| LinkExchangeError {
                permanent_token_error: false,
                message,
            })?;

        let (resolved_inst_id, resolved_inst_name, resolved_logo, logo_synced) = self
            .resolve_institution_metadata(&client_id, &secret, &access_token, institution_id, institution_name)
            .await;

        let item_hash = sha256_hex(&item_id);
        {
            let mut state = self.state.lock().unwrap();
            if !state.counted_item_hashes.contains(&item_hash) {
                state.counted_item_hashes.push(item_hash);
                state.lifetime_slots_used = state.lifetime_slots_used.saturating_add(1);
            }
            if let Some(existing) = state.items.iter_mut().find(|i| i.item_id == item_id) {
                if resolved_inst_id.is_some() {
                    existing.institution_id = resolved_inst_id;
                }
                existing.institution_name = resolved_inst_name;
                if logo_synced {
                    existing.logo = resolved_logo;
                }
                existing.error = None;
            } else {
                state.items.push(FinanceItem {
                    item_id: item_id.clone(),
                    institution_id: resolved_inst_id,
                    institution_name: resolved_inst_name,
                    logo: resolved_logo,
                    cursor: None,
                    linked_at: now_ms(),
                    last_synced_at: None,
                    error: None,
                });
            }
            if logo_synced {
                state.institution_logos_synced.insert(item_id.clone());
            }
        }
        self.persist_current().map_err(|message| LinkExchangeError {
            permanent_token_error: false,
            message,
        })?;

        // Run initial account + incremental transaction sync immediately.
        // Once Keychain and finance.json have persisted the linked item, initial sync errors
        // (such as Plaid PRODUCT_NOT_READY while preparing initial transactions) are non-fatal:
        // `self.sync` already persists `item.error` on `finance.json`, so we return the updated
        // snapshot and emit `HostEvent::FinanceChanged` instead of stranding the Trial slot.
        let _ = self.sync_items(Some(item_id.clone()), HashSet::new()).await;
        let snapshot = self.snapshot().await.map_err(|message| LinkExchangeError {
            permanent_token_error: false,
            message,
        })?;
        Ok((item_id, snapshot))
    }

    async fn resolve_institution_metadata(
        &self,
        client_id: &str,
        secret: &str,
        access_token: &str,
        institution_id: Option<String>,
        institution_name: Option<String>,
    ) -> (Option<String>, String, Option<String>, bool) {
        let clean_id = institution_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(name) = institution_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            return (clean_id, name, None, false);
        }

        // Fall back to `/accounts/get` `item.institution_id` -> `/institutions/get_by_id`.
        let mut inst_id = clean_id;
        if inst_id.is_none() {
            if let Ok(acc) = self
                .plaid_post(
                    "/accounts/get",
                    &json!({
                        "client_id": client_id,
                        "secret": secret,
                        "access_token": access_token,
                    }),
                )
                .await
            {
                inst_id = acc["item"]["institution_id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
        }

        if let Some(ref id) = inst_id {
            if let Ok(inst) = self
                .plaid_post(
                    "/institutions/get_by_id",
                    &json!({
                        "client_id": client_id,
                        "secret": secret,
                        "institution_id": id,
                        "country_codes": ["US"],
                        "options": { "include_optional_metadata": true },
                    }),
                )
                .await
            {
                let logo = institution_logo_data_url(&inst["institution"]["logo"]);
                let name = inst["institution"]["name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Linked bank")
                    .to_string();
                return (inst_id, name, logo, true);
            }
        }

        (inst_id, "Linked bank".to_string(), None, false)
    }

    /// Incrementally sync one linked item (or all linked items when `None`) via
    /// `/accounts/get` and `/transactions/sync`. Never calls `/accounts/balance/get`.
    pub async fn sync(&self, target_item_id: Option<String>) -> Result<FinanceSnapshot, String> {
        // Recover any finished Hosted Link sessions before acquiring `sync_gate`
        // (lock order is always `link_complete_gate` -> `sync_gate`).
        let recovered_items = if target_item_id.is_none() {
            self.reconcile_pending_links().await
        } else {
            HashSet::new()
        };
        self.sync_items(target_item_id, recovered_items).await
    }

    async fn sync_items(
        &self,
        target_item_id: Option<String>,
        skip_items: HashSet<String>,
    ) -> Result<FinanceSnapshot, String> {
        let _gate = self.sync_gate.lock().await;
        let (client_id, secret) = self.require_credentials().await?;

        let items_to_sync: Vec<FinanceItem> = {
            let state = self.state.lock().unwrap();
            match target_item_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(wanted) => {
                    let found = state
                        .items
                        .iter()
                        .find(|i| i.item_id == wanted)
                        .cloned()
                        .ok_or_else(|| "That bank connection was not found.".to_string())?;
                    vec![found]
                }
                None => state
                    .items
                    .iter()
                    .filter(|i| !skip_items.contains(&i.item_id))
                    .cloned()
                    .collect(),
            }
        };

        let mut first_error: Option<String> = None;

        for item in items_to_sync {
            if let Err(err) = self.sync_one_item(&client_id, &secret, &item).await {
                {
                    let mut state = self.state.lock().unwrap();
                    if let Some(stored) = state.items.iter_mut().find(|i| i.item_id == item.item_id) {
                        stored.error = Some(err.clone());
                    }
                }
                let _ = self.persist_current();
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
        }

        if let Some(err) = first_error {
            if target_item_id.is_some() {
                return Err(err);
            }
        } else {
            let now = jiff::Zoned::now();
            let observed = record_net_worth(&mut self.state.lock().unwrap(), now.date(), now.time_zone().clone());
            if observed {
                self.persist_current()?;
            }
        }

        self.snapshot().await
    }

    async fn sync_one_item(
        &self,
        client_id: &str,
        secret: &str,
        item: &FinanceItem,
    ) -> Result<(), String> {
        let token_key = item_token_key(&item.item_id);
        let access_token = blocking_keys(move || Ok(apex_adapters::keys::lookup(&token_key)))
            .await?
            .ok_or_else(|| {
                format!(
                    "Missing Keychain access token for {}. Unlink and relink if needed.",
                    item.institution_name
                )
            })?;

        // 1. Read cached balances & account metadata from `/accounts/get` (never `/accounts/balance/get`).
        let accounts_res = self
            .plaid_post(
                "/accounts/get",
                &json!({
                    "client_id": client_id,
                    "secret": secret,
                    "access_token": access_token,
                }),
            )
            .await
            .map_err(|e| format!("{} sync failed: {}", item.institution_name, e.error_message))?;

        let accounts_inst_id = accounts_res["item"]["institution_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let effective_inst_id = item
            .institution_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| accounts_inst_id.clone());

        let mut latest_accounts: Vec<FinanceAccount> = accounts_res["accounts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|raw| parse_account(raw, &item.item_id, &item.institution_name))
            .collect();

        if !latest_accounts.is_empty() || accounts_inst_id.is_some() {
            let mut state = self.state.lock().unwrap();
            if let Some(ref inst_id) = accounts_inst_id {
                if let Some(stored) = state.items.iter_mut().find(|i| i.item_id == item.item_id) {
                    if stored.institution_id.is_none() {
                        stored.institution_id = Some(inst_id.clone());
                    }
                }
            }
            if !latest_accounts.is_empty() {
                state.accounts.retain(|a| a.item_id != item.item_id);
                state.accounts.extend(latest_accounts.clone());
            }
        }

        // Snapshot pre-sync cursor and pre-sync transactions for this item so we only commit
        // once `has_more == false` and can cleanly restart on `TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION`.
        let (initial_cursor, base_item_txs): (Option<String>, BTreeMap<String, FinanceTransaction>) = {
            let state = self.state.lock().unwrap();
            let current_cursor = state
                .items
                .iter()
                .find(|i| i.item_id == item.item_id)
                .and_then(|i| i.cursor.clone());
            let txs = state
                .transactions
                .iter()
                .filter(|tx| tx.item_id == item.item_id)
                .map(|tx| (tx.transaction_id.clone(), tx.clone()))
                .collect();
            (current_cursor, txs)
        };

        let sync_request = json!({
            "client_id": client_id,
            "secret": secret,
            "access_token": access_token,
            "count": 500,
        });
        let (final_cursor, staged_txs) = match self
            .transaction_pages(&sync_request, item, initial_cursor.as_deref(), &base_item_txs, &mut latest_accounts)
            .await
        {
            Ok(ok) => ok,
            Err(err) => {
                // Run after `/transactions/sync` returns so even `PRODUCT_NOT_READY` links get bank logos
                // without delaying balances/transactions or masking the sync result.
                self.sync_institution_logo_if_needed(client_id, secret, &item.item_id, effective_inst_id.as_deref())
                    .await;
                return Err(err);
            }
        };
        let needs_backfill;
        // Commit cursor, accounts, and deduplicated capped transactions atomically.
        let synced_at = now_ms();
        {
            let mut state = self.state.lock().unwrap();
            if let Some(stored) = state.items.iter_mut().find(|i| i.item_id == item.item_id) {
                stored.cursor = final_cursor;
                stored.last_synced_at = Some(synced_at);
                stored.error = None;
            }
            state.accounts.retain(|a| a.item_id != item.item_id);
            state.accounts.extend(latest_accounts);

            let mut merged_by_id: BTreeMap<String, FinanceTransaction> = state
                .transactions
                .drain(..)
                .filter(|tx| tx.item_id != item.item_id)
                .map(|tx| (tx.transaction_id.clone(), tx))
                .collect();
            for (tx_id, tx) in staged_txs {
                merged_by_id.insert(tx_id, tx);
            }

            let mut all_txs: Vec<FinanceTransaction> = merged_by_id.into_values().collect();
            all_txs.sort_by(|a, b| {
                b.date
                    .cmp(&a.date)
                    .then_with(|| a.pending.cmp(&b.pending).reverse())
                    .then_with(|| a.transaction_id.cmp(&b.transaction_id))
            });
            all_txs.truncate(MAX_TRANSACTIONS);
            state.transactions = all_txs;
            if initial_cursor.is_none() {
                // New links already fetched the full history with logo support.
                state.merchant_logos_synced.insert(item.item_id.clone());
            }
            needs_backfill = !state.merchant_logos_synced.contains(&item.item_id);
        }
        self.persist_current()?;

        if needs_backfill {
            // Keep the live cursor and ledger authoritative. Replay only to decorate rows
            // that survived the incremental sync, even if Plaid's history window changed.
            if let Ok((_, historical)) = self
                .transaction_pages(&sync_request, item, None, &BTreeMap::new(), &mut Vec::new())
                .await
            {
                {
                    let mut state = self.state.lock().unwrap();
                    for tx in state.transactions.iter_mut().filter(|tx| tx.item_id == item.item_id && tx.logo_url.is_none()) {
                        if let Some(previous) = historical.get(&tx.transaction_id) {
                            tx.logo_url.clone_from(&previous.logo_url);
                        }
                    }
                    state.merchant_logos_synced.insert(item.item_id.clone());
                }
                self.persist_current()?;
            }
        }

        // Best-effort once-per-item bank logo fetch after balances & transactions finish.
        self.sync_institution_logo_if_needed(client_id, secret, &item.item_id, effective_inst_id.as_deref())
            .await;
        Ok(())
    }

    async fn sync_institution_logo_if_needed(
        &self,
        client_id: &str,
        secret: &str,
        item_id: &str,
        institution_id: Option<&str>,
    ) {
        let Some(inst_id) = institution_id.map(str::trim).filter(|s| !s.is_empty()) else {
            return;
        };
        if self.state.lock().unwrap().institution_logos_synced.contains(item_id) {
            return;
        }
        match self
            .plaid_post(
                "/institutions/get_by_id",
                &json!({
                    "client_id": client_id,
                    "secret": secret,
                    "institution_id": inst_id,
                    "country_codes": ["US"],
                    "options": { "include_optional_metadata": true },
                }),
            )
            .await
        {
            Ok(inst) => {
                let logo = institution_logo_data_url(&inst["institution"]["logo"]);
                {
                    let mut state = self.state.lock().unwrap();
                    if let Some(stored) = state.items.iter_mut().find(|i| i.item_id == item_id) {
                        stored.logo = logo;
                        state.institution_logos_synced.insert(item_id.to_string());
                    }
                }
                if let Err(err) = self.persist_current() {
                    eprintln!("[apex-deck] could not save bank logo for {item_id}: {err}");
                }
            }
            Err(err) => {
                eprintln!(
                    "[apex-deck] Plaid institution logo fetch failed for {inst_id}: {} {}",
                    err.error_code.as_deref().unwrap_or("-"),
                    err.error_message
                );
            }
        }
    }

    async fn transaction_pages(
        &self,
        sync_request: &Value,
        item: &FinanceItem,
        initial_cursor: Option<&str>,
        base_item_txs: &BTreeMap<String, FinanceTransaction>,
        latest_accounts: &mut Vec<FinanceAccount>,
    ) -> Result<(Option<String>, BTreeMap<String, FinanceTransaction>), String> {
        let mut mutation_attempt = 0usize;
        'retry: loop {
            let mut cursor = initial_cursor.map(str::to_owned);
            let mut staged = base_item_txs.clone();
            let mut page_count = 0usize;

            loop {
                page_count += 1;
                if page_count > MAX_SYNC_PAGES {
                    return Err(format!(
                        "{} transaction sync exceeded {} pages without finishing; kept previous sync cursor intact.",
                        item.institution_name, MAX_SYNC_PAGES
                    ));
                }

                let mut req = sync_request.clone();
                if let Some(ref c) = cursor.as_ref().filter(|s| !s.is_empty()) {
                    req["cursor"] = json!(c);
                }

                let page = match self.plaid_post("/transactions/sync", &req).await {
                    Ok(body) => body,
                    Err(err) if err.is_sync_mutation() && mutation_attempt < MAX_MUTATION_RETRIES => {
                        mutation_attempt += 1;
                        continue 'retry;
                    }
                    Err(err) if err.error_code.as_deref() == Some("PRODUCT_NOT_READY") => {
                        return Err(format!(
                            "{} connected — Plaid is still preparing initial purchases ({}). Tap Sync in a minute.",
                            item.institution_name, err.error_message
                        ));
                    }
                    Err(err) => {
                        return Err(format!(
                            "{} transaction sync failed: {}",
                            item.institution_name, err.error_message
                        ));
                    }
                };

                // If `/accounts/get` returned empty but `/transactions/sync` includes accounts, capture them.
                if latest_accounts.is_empty() {
                    if let Some(sync_accounts) = page["accounts"].as_array() {
                        *latest_accounts = sync_accounts
                            .iter()
                            .filter_map(|raw| parse_account(raw, &item.item_id, &item.institution_name))
                            .collect();
                    }
                }

                for added in page["added"].as_array().into_iter().flatten() {
                    if let Some(tx) = parse_transaction(added, &item.item_id) {
                        staged.insert(tx.transaction_id.clone(), tx);
                    }
                }
                for modified in page["modified"].as_array().into_iter().flatten() {
                    if let Some(tx) = parse_transaction(modified, &item.item_id) {
                        staged.insert(tx.transaction_id.clone(), tx);
                    }
                }
                for removed in page["removed"].as_array().into_iter().flatten() {
                    if let Some(tx_id) = removed["transaction_id"].as_str() {
                        staged.remove(tx_id);
                    }
                }

                if let Some(next_cursor) = page["next_cursor"].as_str().filter(|s| !s.is_empty()) {
                    cursor = Some(next_cursor.to_string());
                }

                let has_more = page["has_more"].as_bool().unwrap_or(false);
                if !has_more {
                    return Ok((cursor, staged));
                }
            }
        }
    }

    pub async fn unlink_item(&self, item_id: String) -> Result<FinanceSnapshot, String> {
        let _gate = self.sync_gate.lock().await;
        let item_id = item_id.trim().to_string();
        let item = self
            .state
            .lock()
            .unwrap()
            .items
            .iter()
            .find(|i| i.item_id == item_id)
            .cloned()
            .ok_or_else(|| "That bank connection was not found.".to_string())?;

        let token_key = item_token_key(&item_id);
        let lookup_key = token_key.clone();
        let saved_token = blocking_keys(move || Ok(apex_adapters::keys::lookup(&lookup_key))).await?;

        if let Some(access_token) = saved_token {
            let (client_id, secret) = self.require_credentials().await?;
            match self
                .plaid_post(
                    "/item/remove",
                    &json!({
                        "client_id": client_id,
                        "secret": secret,
                        "access_token": access_token,
                    }),
                )
                .await
            {
                Ok(_) => {}
                Err(err) if err.is_item_gone() => {}
                Err(err) => {
                    // Keep Keychain token and local item intact on transient errors so the user
                    // never orphans an active connection on Plaid.
                    return Err(format!(
                        "Could not unlink {} on Plaid ({}). Kept local connection intact so your Trial slot isn't stranded; try again when online.",
                        item.institution_name, err.error_message
                    ));
                }
            }
        }

        blocking_keys(move || apex_adapters::keys::remove(&token_key)).await?;

        {
            let mut state = self.state.lock().unwrap();
            state.items.retain(|i| i.item_id != item_id);
            state.merchant_logos_synced.remove(&item_id);
            state.institution_logos_synced.remove(&item_id);
            state.net_worth_days.clear();
            state.accounts.retain(|a| a.item_id != item_id);
            state.transactions.retain(|t| t.item_id != item_id);
            // `lifetime_slots_used` and `counted_item_hashes` stay monotonic: Plaid Trial
            // does not refund disconnected slots.
        }
        self.persist_current()?;

        self.snapshot().await
    }
}

fn sanitize_transport_error(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        "request timed out".to_string()
    } else if err.is_connect() {
        "connection failed".to_string()
    } else {
        "network error".to_string()
    }
}

fn extract_hosted_public_tokens(body: &Value) -> Vec<(String, Option<String>, Option<String>)> {
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    let mut push_items = |items: &[Value]| {
        for item in items {
            if let Some(pt) = item["public_token"].as_str().filter(|s| !s.is_empty()) {
                if seen.insert(pt.to_string()) {
                    let inst_id = item["institution"]["institution_id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let inst_name = item["institution"]["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    results.push((pt.to_string(), inst_id, inst_name));
                }
            }
        }
    };

    if let Some(sessions) = body["link_sessions"].as_array() {
        for session in sessions {
            if let Some(items) = session["results"]["item_add_results"].as_array() {
                push_items(items);
            }
        }
    }
    if let Some(items) = body["metadata"]["item_add_results"]
        .as_array()
        .or_else(|| body["item_add_results"].as_array())
    {
        push_items(items);
    }
    results
}

async fn run_loopback_handoff(
    listener: tokio::net::TcpListener,
    port: u16,
    nonce: String,
    link_token: String,
    finance: Arc<Finance>,
    on_changed: Arc<dyn Fn() + Send + Sync>,
    mut cancel_rx: tokio::sync::oneshot::Receiver<()>,
) {
    let deadline = tokio::time::Instant::now() + LOOPBACK_TIMEOUT;
    let expected_origin = format!("http://127.0.0.1:{port}");
    let get_path = format!("/{nonce}");
    let exchange_path = format!("/{nonce}/exchange");
    let exit_path = format!("/{nonce}/exit");

    loop {
        tokio::select! {
            _ = &mut cancel_rx => break,
            _ = tokio::time::sleep_until(deadline) => break,
            accepted = listener.accept() => {
                let Ok((mut stream, _)) = accepted else { break; };
                let Some(req) = read_simple_http_request(&mut stream).await else { continue; };

                if req.method == "GET" && req.path == get_path {
                    let html = loopback_link_html(&link_token, &nonce);
                    let _ = write_http_response(&mut stream, "200 OK", "text/html; charset=utf-8", html.as_bytes()).await;
                    continue;
                }

                if req.method == "POST" && req.path == exchange_path {
                    if req.origin.as_deref() != Some(expected_origin.as_str()) {
                        let body = br#"{"error":"Forbidden origin"}"#;
                        let _ = write_http_response(&mut stream, "403 Forbidden", "application/json", body).await;
                        continue;
                    }
                    let parsed: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                    let public_token = parsed["publicToken"].as_str().unwrap_or_default().to_string();
                    let inst_id = parsed["institutionId"].as_str().map(str::to_string);
                    let inst_name = parsed["institutionName"].as_str().map(str::to_string);
                    match finance.link_exchange(public_token, inst_id, inst_name).await {
                        Ok(snap) => {
                            on_changed();
                            let warning = snap.items.last().and_then(|item| item.error.clone());
                            let body = serde_json::to_vec(&json!({ "ok": true, "warning": warning })).unwrap_or_default();
                            let _ = write_http_response(&mut stream, "200 OK", "application/json", &body).await;
                            break;
                        }
                        Err(err) => {
                            let body = serde_json::to_vec(&json!({ "error": err })).unwrap_or_default();
                            let _ = write_http_response(&mut stream, "400 Bad Request", "application/json", &body).await;
                            continue;
                        }
                    }
                }

                if req.method == "POST" && req.path == exit_path {
                    if req.origin.as_deref() == Some(expected_origin.as_str()) {
                        let _ = write_http_response(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#).await;
                        break;
                    }
                }

                let _ = write_http_response(&mut stream, "404 Not Found", "text/plain; charset=utf-8", b"Not found").await;
            }
        }
    }
}

struct SimpleHttpRequest {
    method: String,
    path: String,
    origin: Option<String>,
    body: Vec<u8>,
}

async fn read_simple_http_request(stream: &mut tokio::net::TcpStream) -> Option<SimpleHttpRequest> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        if buf.len() > 32 * 1024 {
            return None;
        }
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
    };

    let header_text = std::str::from_utf8(&buf[..header_end]).ok()?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_uppercase();
    let raw_path = parts.next()?;
    let path = raw_path.split('?').next().unwrap_or(raw_path).to_string();

    let mut content_length = 0usize;
    let mut origin = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            } else if key == "origin" {
                origin = Some(val.to_string());
            }
        }
    }
    if content_length > 32 * 1024 {
        return None;
    }
    let body_start = header_end + 4;
    while buf.len() < body_start + content_length {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let end = (body_start + content_length).min(buf.len());
    Some(SimpleHttpRequest {
        method,
        path,
        origin,
        body: buf[body_start..end].to_vec(),
    })
}

async fn write_http_response(
    stream: &mut tokio::net::TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await
}

// ---------------------------------------------------------------- Host wiring

impl Host {
    pub(crate) fn start_finance_pending_link_recovery(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let on_changed = Arc::new(move || {
            if let Some(host) = weak.upgrade() {
                host.emit(HostEvent::FinanceChanged {});
            }
        });
        self.finance
            .start_pending_link_recovery(self.runtime.clone(), on_changed);
    }

    pub async fn finance_snapshot(&self) -> Result<FinanceSnapshot, String> {
        self.finance.snapshot().await
    }

    pub async fn finance_keys_save(&self, client_id: String, secret: String) -> Result<FinanceSnapshot, String> {
        let snapshot = self.finance.save_keys(client_id, secret).await?;
        self.emit(HostEvent::FinanceChanged {});
        Ok(snapshot)
    }

    pub async fn finance_keys_remove(&self) -> Result<FinanceSnapshot, String> {
        let snapshot = self.finance.remove_keys().await?;
        self.emit(HostEvent::FinanceChanged {});
        Ok(snapshot)
    }

    pub async fn finance_link_begin(
        self: &Arc<Self>,
        host_browser: bool,
        in_app_return: bool,
    ) -> Result<FinanceLinkSession, String> {
        let weak = Arc::downgrade(self);
        let on_changed = Arc::new(move || {
            if let Some(host) = weak.upgrade() {
                host.emit(HostEvent::FinanceChanged {});
            }
        });
        self.finance.link_begin(host_browser, in_app_return, on_changed).await
    }

    pub async fn finance_link_complete(&self, link_token: String) -> Result<FinanceLinkCompleteReply, String> {
        let reply = self.finance.link_complete(link_token).await?;
        if reply.completed {
            self.emit(HostEvent::FinanceChanged {});
        }
        Ok(reply)
    }

    pub async fn finance_link_exchange(
        &self,
        public_token: String,
        institution_id: Option<String>,
        institution_name: Option<String>,
    ) -> Result<FinanceSnapshot, String> {
        let snapshot = self
            .finance
            .link_exchange(public_token, institution_id, institution_name)
            .await?;
        self.emit(HostEvent::FinanceChanged {});
        Ok(snapshot)
    }

    pub async fn finance_sync(&self, item_id: Option<String>) -> Result<FinanceSnapshot, String> {
        let snapshot = self.finance.sync(item_id).await?;
        self.emit(HostEvent::FinanceChanged {});
        Ok(snapshot)
    }

    pub async fn finance_item_unlink(&self, item_id: String) -> Result<FinanceSnapshot, String> {
        let snapshot = self.finance.unlink_item(item_id).await?;
        self.emit(HostEvent::FinanceChanged {});
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn spending_skips_payments_and_transfers() {
        let tx = |amount: f64, category: &str| FinanceTransaction {
            transaction_id: format!("{category}-{amount}"),
            item_id: "item".into(),
            account_id: "acc".into(),
            name: "x".into(),
            merchant_name: None,
            logo_url: None,
            amount,
            currency: "USD".into(),
            date: "2026-11-10".into(),
            pending: false,
            category: category.into(),
            reversed: false,
        };
        let (cats, _, _) = super::compute_category_spending(&[
            tx(1250.00, "Loan payments"),
            tx(50.0, "Transfer out"),
            tx(29.0, "Bank fees"),
            tx(12.5, "Food and drink"),
        ]);
        let names: Vec<&str> = cats.iter().map(|c| c.category.as_str()).collect();
        assert_eq!(names, vec!["Bank fees", "Food and drink"]);
    }
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    fn ledger_account(id: &str, kind: &str) -> FinanceAccount {
        FinanceAccount {
            account_id: id.into(),
            item_id: "item".into(),
            institution_name: "Test Bank".into(),
            name: id.into(),
            official_name: None,
            mask: None,
            kind: kind.into(),
            subtype: None,
            current_balance: None,
            available_balance: None,
            limit: None,
            currency: "USD".into(),
        }
    }

    fn credit_cards() -> Vec<FinanceAccount> {
        vec![ledger_account("card-a", "credit"), ledger_account("card-b", "credit")]
    }

    fn ledger_tx(id: &str, account: &str, date: &str, amount: f64, category: &str) -> FinanceTransaction {
        FinanceTransaction {
            transaction_id: id.into(),
            item_id: "item".into(),
            account_id: account.into(),
            name: id.into(),
            merchant_name: None,
            logo_url: None,
            amount,
            currency: "USD".into(),
            date: date.into(),
            pending: false,
            category: category.into(),
            reversed: false,
        }
    }

    #[test]
    fn day_numbers_match_the_calendar() {
        assert_eq!(iso_day_number("1970-01-01"), Some(0));
        assert_eq!(iso_day_number("2026-03-01").unwrap() - iso_day_number("2026-02-28").unwrap(), 1);
        assert_eq!(iso_day_number("2024-03-01").unwrap() - iso_day_number("2024-02-28").unwrap(), 2);
        assert_eq!(iso_day_number("nope"), None);
    }

    fn account_with_balance(id: &str, kind: &str, balance: f64) -> FinanceAccount {
        FinanceAccount {
            current_balance: Some(balance),
            ..ledger_account(id, kind)
        }
    }

    fn linked_item() -> FinanceItem {
        FinanceItem {
            item_id: "item".into(),
            institution_name: "Test Bank".into(),
            institution_id: None,
            logo: None,
            linked_at: 0,
            cursor: None,
            last_synced_at: None,
            error: None,
        }
    }

    #[test]
    fn net_worth_history_reconstructs_end_of_day_from_posted_cash_and_card_activity() {
        let mut pending = ledger_tx("pending", "checking", "2026-11-18", 900.0, "Food and drink");
        pending.pending = true;
        let state = FinanceState {
            items: vec![linked_item()],
            accounts: vec![
                account_with_balance("checking", "depository", 900.0),
                account_with_balance("card", "credit", 200.0),
                account_with_balance("brokerage", "investment", 500.0),
                account_with_balance("loan", "loan", 450.0),
            ],
            transactions: vec![
                ledger_tx("deposit", "checking", "2026-11-14", -100.0, "Income"),
                ledger_tx("groceries", "checking", "2026-11-15", 10.50, "Food and drink"),
                ledger_tx("purchase", "card", "2026-11-16", 25.0, "General merchandise"),
                ledger_tx("payment", "checking", "2026-11-17", 50.0, "Transfer out"),
                ledger_tx("payment-received", "card", "2026-11-17", -50.0, "Loan payments"),
                ledger_tx("refund", "card", "2026-11-18", -8.25, "General merchandise"),
                ledger_tx("trade", "brokerage", "2026-11-18", 95.0, "Transfer out"),
                ledger_tx("principal", "loan", "2026-11-18", -42.0, "Loan payments"),
                pending,
            ],
            ..Default::default()
        };
        let history = net_worth_history(&state, "2026-11-18".parse().unwrap());
        let days: Vec<_> = history.iter().map(|p| (p.date.as_str(), p.net_worth)).collect();
        assert_eq!(days, [
            ("2026-11-14", 777.25),
            ("2026-11-15", 766.75),
            ("2026-11-16", 741.75),
            ("2026-11-17", 741.75),
            ("2026-11-18", 750.0),
        ]);
        assert!(history.iter().all(|day| day.estimated));
    }

    #[test]
    fn net_worth_history_anchors_estimates_to_the_next_recorded_balance() {
        let state = FinanceState {
            items: vec![linked_item()],
            accounts: vec![account_with_balance("checking", "depository", 500.0)],
            transactions: vec![
                ledger_tx("early", "checking", "2026-11-14", 7.0, "Food and drink"),
                ledger_tx("on-anchor", "checking", "2026-11-15", 30.0, "Food and drink"),
                ledger_tx("latest", "checking", "2026-11-18", 20.0, "Food and drink"),
            ],
            net_worth_days: BTreeMap::from([("2026-11-15".into(), 420.0)]),
            ..Default::default()
        };
        let history = net_worth_history(&state, "2026-11-18".parse().unwrap());
        let days: Vec<_> = history.iter().map(|p| (p.date.as_str(), p.net_worth, p.estimated)).collect();
        assert_eq!(days, [
            ("2026-11-14", 450.0, true),
            ("2026-11-15", 420.0, false),
            ("2026-11-16", 520.0, true),
            ("2026-11-17", 520.0, true),
            ("2026-11-18", 500.0, true),
        ]);
    }

    #[test]
    fn net_worth_history_includes_exactly_the_most_recent_730_calendar_days() {
        let state = FinanceState {
            items: vec![linked_item()],
            accounts: vec![account_with_balance("checking", "depository", 123.0)],
            transactions: vec![ledger_tx("old", "checking", "2020-01-01", 1.0, "Bank fees")],
            ..Default::default()
        };
        let history = net_worth_history(&state, "2024-03-02".parse().unwrap());
        assert_eq!(history.len(), 730);
        assert_eq!(history.last().unwrap().date, "2024-03-02");
        let mut expected: jiff::civil::Date = history[0].date.parse().unwrap();
        for point in history {
            assert_eq!(point.date, expected.to_string());
            assert_eq!(point.net_worth, 123.0);
            expected = expected.tomorrow().unwrap();
        }
    }

    #[test]
    fn net_worth_observations_use_the_syncs_local_date_and_replace_that_days_total() {
        let zone = jiff::tz::offset(-8).to_time_zone();
        let today = "2026-11-17".parse().unwrap();
        let sync_time: jiff::Timestamp = "2026-11-18T03:00:00Z".parse().unwrap();
        let mut state = FinanceState {
            items: vec![FinanceItem {
                last_synced_at: Some(sync_time.as_millisecond()),
                ..linked_item()
            }],
            accounts: vec![account_with_balance("checking", "depository", 900.0)],
            net_worth_days: BTreeMap::from([
                ("2020-01-01".into(), 200.0),
                ("2026-11-16".into(), 400.0),
            ]),
            ..Default::default()
        };
        assert!(record_net_worth(&mut state, today, zone.clone()));
        state.accounts[0].current_balance = Some(950.25);
        assert!(record_net_worth(&mut state, today, zone.clone()));
        assert_eq!(state.net_worth_days, BTreeMap::from([
            ("2026-11-16".into(), 400.0),
            ("2026-11-17".into(), 950.25),
        ]));
        state.items[0].error = Some("Sync interrupted".into());
        state.accounts[0].current_balance = Some(800.0);
        assert!(!record_net_worth(&mut state, today, zone));
        assert_eq!(state.net_worth_days["2026-11-17"], 950.25);
    }

    #[test]
    fn a_returned_payment_marks_itself_and_the_payment_it_undid() {
        let mut txs = vec![
            ledger_tx("pay-early", "card-a", "2026-10-24", -100.00, "Loan payments"),
            ledger_tx("pay-bounced", "card-a", "2026-11-05", -1234.56, "Loan payments"),
            ledger_tx("returned", "card-a", "2026-11-10", 1234.56, "Loan payments"),
            ledger_tx("pay-other-card", "card-b", "2026-11-06", -1234.56, "Loan payments"),
            ledger_tx("pay-later", "card-a", "2026-11-24", -50.00, "Loan payments"),
            ledger_tx("coffee", "card-a", "2026-11-07", 4.50, "Food and drink"),
        ];
        mark_returned_payments(&mut txs, &credit_cards());
        let reversed: Vec<&str> = txs.iter().filter(|t| t.reversed).map(|t| t.transaction_id.as_str()).collect();
        assert_eq!(reversed, vec!["pay-bounced", "returned"]);
    }

    #[test]
    fn a_return_with_no_matching_payment_in_window_stays_unmarked() {
        let mut txs = vec![
            ledger_tx("old-pay", "card-a", "2026-09-01", -80.00, "Loan payments"),
            ledger_tx("returned", "card-a", "2026-11-10", 80.00, "Loan payments"),
        ];
        mark_returned_payments(&mut txs, &credit_cards());
        assert!(txs.iter().all(|t| !t.reversed));
    }

    #[test]
    fn checking_accounts_are_never_paired() {
        // On checking, Plaid's signs flip: payment out +X, bounce credit -X, retry +X.
        let mut txs = vec![
            ledger_tx("pay-bounced", "checking", "2026-11-05", 500.00, "Loan payments"),
            ledger_tx("bounce-credit", "checking", "2026-11-08", -500.00, "Loan payments"),
            ledger_tx("retry", "checking", "2026-11-12", 500.00, "Loan payments"),
        ];
        mark_returned_payments(&mut txs, &[ledger_account("checking", "depository")]);
        assert!(txs.iter().all(|t| !t.reversed));
    }

    #[test]
    fn a_pending_retry_does_not_take_the_posted_payments_place() {
        let mut retry = ledger_tx("retry-pending", "card-a", "2026-11-10", -250.00, "Loan payments");
        retry.pending = true;
        let mut txs = vec![
            ledger_tx("pay-bounced", "card-a", "2026-11-05", -250.00, "Loan payments"),
            ledger_tx("returned", "card-a", "2026-11-10", 250.00, "Loan payments"),
            retry,
        ];
        mark_returned_payments(&mut txs, &credit_cards());
        let reversed: Vec<&str> = txs.iter().filter(|t| t.reversed).map(|t| t.transaction_id.as_str()).collect();
        assert_eq!(reversed, vec!["pay-bounced", "returned"]);
    }

    #[test]
    fn monthly_spending_is_split_by_calendar_month_newest_first() {
        let txs = vec![
            ledger_tx("a", "card-a", "2026-10-03", 20.00, "Food and drink"),
            ledger_tx("b", "card-a", "2026-11-03", 5.25, "Food and drink"),
            ledger_tx("c", "card-a", "2026-11-20", 10.00, "Entertainment"),
            ledger_tx("pay", "card-a", "2026-11-21", -300.00, "Loan payments"),
            ledger_tx("refund-only", "card-a", "2026-12-01", -9.00, "General merchandise"),
        ];
        let months = compute_monthly_spending(&txs);
        let summary: Vec<(&str, f64)> = months.iter().map(|m| (m.month.as_str(), m.total)).collect();
        assert_eq!(summary, vec![("2026-11", 15.25), ("2026-10", 20.00)]);
        assert_eq!(months[0].categories[0].category, "Entertainment");
    }


    #[test]
    fn merchant_logo_accepts_only_bounded_plaid_https_urls() {
        let logo = "https://plaid-merchant-logos.plaid.com/shop.png";
        assert_eq!(merchant_logo_url(&json!(logo)).as_deref(), Some(logo));
        for value in [
            Value::Null, json!(""), json!("http://plaid-merchant-logos.plaid.com/shop.png"),
            json!("https://plaid-merchant-logos.plaid.com.example/shop.png"),
            json!("https://user@plaid-merchant-logos.plaid.com/shop.png"),
            json!(format!("{logo}{}", "x".repeat(512))),
        ] {
            assert!(merchant_logo_url(&value).is_none());
        }
    }

    /// Valid 1×1 transparent PNG (67 bytes).
    const TINY_PNG_B64: &str =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

    #[test]
    fn institution_logo_validates_png_bounds_and_canonicalizes_base64() {
        use base64::Engine as _;

        let expected = format!("data:image/png;base64,{TINY_PNG_B64}");
        assert_eq!(institution_logo_data_url(&json!(TINY_PNG_B64)).as_deref(), Some(expected.as_str()));

        let wrapped = format!("  {}\n{}\r\n ", &TINY_PNG_B64[..24], &TINY_PNG_B64[24..]);
        assert_eq!(institution_logo_data_url(&json!(wrapped)).as_deref(), Some(expected.as_str()));

        // Exact boundary: 49,152 raw bytes -> 65,536 canonical base64 chars is accepted; +1 byte rejected.
        let mut at_limit = vec![0u8; MAX_INSTITUTION_LOGO_BYTES];
        at_limit[..PNG_IHDR_PREFIX.len()].copy_from_slice(PNG_IHDR_PREFIX);
        let at_limit_b64 = base64::engine::general_purpose::STANDARD.encode(&at_limit);
        assert_eq!(at_limit_b64.len(), MAX_INSTITUTION_LOGO_B64_LEN);
        assert!(institution_logo_data_url(&json!(at_limit_b64)).is_some());

        let mut over_limit = at_limit;
        over_limit.push(0);
        let over_limit_b64 = base64::engine::general_purpose::STANDARD.encode(&over_limit);
        assert!(institution_logo_data_url(&json!(over_limit_b64)).is_none());

        let svg_b64 = base64::engine::general_purpose::STANDARD
            .encode(b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>");
        let magic_only_b64 = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\n");
        let short_ihdr_b64 = base64::engine::general_purpose::STANDARD.encode(PNG_IHDR_PREFIX);
        let jpeg_b64 = base64::engine::general_purpose::STANDARD.encode([0xffu8; 64]);

        for bad in [
            Value::Null,
            json!(""),
            json!("not valid base64!!!"),
            json!(format!("data:image/png;base64,{TINY_PNG_B64}")),
            json!(svg_b64),
            json!(magic_only_b64),
            json!(short_ihdr_b64),
            json!(jpeg_b64),
        ] {
            assert!(institution_logo_data_url(&bad).is_none(), "expected rejection for {bad}");
        }
    }

    struct MockPlaidState {
        prod_client_id: String,
        prod_secret: String,
        sandbox_secret: String,
        mutation_once: AtomicBool,
        sync_calls: AtomicUsize,
        fail_unlink: AtomicBool,
        balance_get_called: AtomicBool,
        hosted_ready: AtomicBool,
        product_not_ready_once: AtomicBool,
        fail_replay_once: AtomicBool,
        endless_pagination: AtomicBool,
        hosted_link_requests: std::sync::Mutex<Vec<Value>>,
        reject_completion_redirect: AtomicBool,
        institution_logo: std::sync::Mutex<Option<String>>,
        institution_get_by_id_calls: AtomicUsize,
        fail_institution_logo_once: AtomicBool,
        institution_logo_options: std::sync::Mutex<Vec<Value>>,
        exchange_calls: AtomicUsize,
        fail_exchange_once: AtomicBool,
        invalid_link_token: AtomicBool,
        link_token_get_calls: AtomicUsize,
        hosted_second_bank: AtomicBool,
        enforce_single_use_public_tokens: AtomicBool,
        spent_public_tokens: std::sync::Mutex<HashSet<String>>,
        fail_exchange_for_token_once: std::sync::Mutex<Option<String>>,
    }

    async fn spawn_mock_plaid(mock: Arc<MockPlaidState>) -> (String, String, tokio::task::JoinHandle<()>) {
        let prod_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let prod_port = prod_listener.local_addr().unwrap().port();
        let sandbox_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sandbox_port = sandbox_listener.local_addr().unwrap().port();

        let prod_mock = Arc::clone(&mock);
        let prod_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = prod_listener.accept().await else { break };
                let mock = Arc::clone(&prod_mock);
                tokio::spawn(async move {
                    let Some(req) = read_simple_http_request(&mut stream).await else { return };
                    let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                    if req.path == "/accounts/balance/get" {
                        mock.balance_get_called.store(true, Ordering::SeqCst);
                    }
                    let authed = body["client_id"].as_str() == Some(mock.prod_client_id.as_str())
                        && body["secret"].as_str() == Some(mock.prod_secret.as_str());
                    if !authed {
                        let err = json!({
                            "error_type": "INVALID_INPUT",
                            "error_code": "INVALID_API_KEYS",
                            "error_message": "invalid client_id or secret provided"
                        });
                        let _ = write_http_response(&mut stream, "400 Bad Request", "application/json", err.to_string().as_bytes()).await;
                        return;
                    }

                    let (status, resp) = match req.path.as_str() {
                        "/institutions/get" => ("200 OK", json!({ "institutions": [{ "institution_id": "ins_1", "name": "Example Bank" }], "total": 1 })),
                        "/institutions/get_by_id" => {
                            mock.institution_get_by_id_calls.fetch_add(1, Ordering::SeqCst);
                            mock.institution_logo_options.lock().unwrap().push(body["options"].clone());
                            if mock.fail_institution_logo_once.swap(false, Ordering::SeqCst) {
                                ("500 Internal Server Error", json!({
                                    "error_type": "API_ERROR",
                                    "error_code": "INTERNAL_SERVER_ERROR",
                                    "error_message": "institution lookup unavailable"
                                }))
                            } else {
                                let logo = mock.institution_logo.lock().unwrap().clone();
                                ("200 OK", json!({
                                    "institution": {
                                        "institution_id": body["institution_id"].as_str().unwrap_or("ins_example1"),
                                        "name": "Example Bank",
                                        "logo": logo,
                                    }
                                }))
                            }
                        }
                        "/link/token/create" => {
                            if let Some(hosted) = body.get("hosted_link") {
                                mock.hosted_link_requests.lock().unwrap().push(hosted.clone());
                            }
                            if body["hosted_link"].get("completion_redirect_uri").is_some()
                                && mock.reject_completion_redirect.load(Ordering::SeqCst)
                            {
                                ("400 Bad Request", json!({
                                    "error_type": "INVALID_REQUEST",
                                    "error_code": "INVALID_FIELD",
                                    "error_message": "completion_redirect_uri is invalid"
                                }))
                            } else if body.get("hosted_link").is_some() {
                                ("200 OK", json!({
                                    "link_token": "link-production-token-123",
                                    "hosted_link_url": format!("http://127.0.0.1:{prod_port}/hosted")
                                }))
                            } else {
                                ("200 OK", json!({ "link_token": "link-production-loopback-456" }))
                            }
                        }
                        "/link/token/get" => {
                            mock.link_token_get_calls.fetch_add(1, Ordering::SeqCst);
                            if mock.invalid_link_token.load(Ordering::SeqCst) {
                                ("400 Bad Request", json!({
                                    "error_type": "INVALID_INPUT",
                                    "error_code": "INVALID_LINK_TOKEN",
                                    "error_message": "link_token has expired"
                                }))
                            } else if mock.hosted_ready.load(Ordering::SeqCst) {
                                let mut item_add_results = vec![json!({
                                    "public_token": "public-production-abc",
                                    "institution": { "institution_id": "ins_example1", "name": "Example Bank" }
                                })];
                                if mock.hosted_second_bank.load(Ordering::SeqCst) {
                                    item_add_results.push(json!({
                                        "public_token": "public-production-second",
                                        "institution": { "institution_id": "ins_example2", "name": "Second Bank" }
                                    }));
                                }
                                ("200 OK", json!({
                                    "link_sessions": [{
                                        "results": {
                                            "item_add_results": item_add_results
                                        }
                                    }]
                                }))
                            } else {
                                ("200 OK", json!({ "link_sessions": [] }))
                            }
                        }
                        "/item/public_token/exchange" => {
                            mock.exchange_calls.fetch_add(1, Ordering::SeqCst);
                            let pt = body["public_token"].as_str().unwrap_or("");
                            let fail_specific = {
                                let mut guard = mock.fail_exchange_for_token_once.lock().unwrap();
                                if guard.as_deref() == Some(pt) {
                                    *guard = None;
                                    true
                                } else {
                                    false
                                }
                            };
                            if mock.fail_exchange_once.swap(false, Ordering::SeqCst) || fail_specific {
                                ("500 Internal Server Error", json!({
                                    "error_type": "API_ERROR",
                                    "error_code": "INTERNAL_SERVER_ERROR",
                                    "error_message": "transient exchange failure"
                                }))
                            } else if mock.enforce_single_use_public_tokens.load(Ordering::SeqCst)
                                && !mock.spent_public_tokens.lock().unwrap().insert(pt.to_string())
                            {
                                ("400 Bad Request", json!({
                                    "error_type": "INVALID_INPUT",
                                    "error_code": "INVALID_PUBLIC_TOKEN",
                                    "error_message": "provided public token has already been exchanged"
                                }))
                            } else if pt == "public-production-second" {
                                ("200 OK", json!({
                                    "access_token": "access-production-second-token",
                                    "item_id": "item-example-2"
                                }))
                            } else {
                                ("200 OK", json!({
                                    "access_token": "access-production-super-secret-token",
                                    "item_id": "item-example-1"
                                }))
                            }
                        }
                        "/accounts/get" => {
                            let is_second = body["access_token"].as_str() == Some("access-production-second-token");
                            if is_second {
                                ("200 OK", json!({
                                    "item": { "item_id": "item-example-2", "institution_id": "ins_example2" },
                                    "accounts": [
                                        {
                                            "account_id": "acc_second_checking",
                                            "name": "Second Checking",
                                            "mask": "1111",
                                            "type": "depository",
                                            "subtype": "checking",
                                            "balances": { "current": 800.0, "available": 800.0, "iso_currency_code": "USD" }
                                        }
                                    ]
                                }))
                            } else {
                                ("200 OK", json!({
                                    "item": { "item_id": "item-example-1", "institution_id": "ins_example1" },
                                    "accounts": [
                                        {
                                            "account_id": "acc_card_a",
                                            "name": "Travel Card",
                                            "official_name": "Travel Rewards Card",
                                            "mask": "4242",
                                            "type": "credit",
                                            "subtype": "credit card",
                                            "balances": { "current": 410.25, "available": 4589.75, "limit": 5000.0, "iso_currency_code": "USD" }
                                        },
                                        {
                                            "account_id": "acc_card_b",
                                            "name": "Dining Card",
                                            "mask": "8899",
                                            "type": "credit",
                                            "subtype": "credit card",
                                            "balances": { "current": 125.50, "available": 2874.50, "limit": 3000.0, "iso_currency_code": "USD" }
                                        }
                                    ]
                                }))
                            }
                        }
                        "/transactions/sync" => {
                            let call_num = mock.sync_calls.fetch_add(1, Ordering::SeqCst);
                            let cursor = body["cursor"].as_str().unwrap_or("");
                            if mock.product_not_ready_once.swap(false, Ordering::SeqCst)
                                || (cursor == "cursor_page_1" && mock.fail_replay_once.swap(false, Ordering::SeqCst))
                            {
                                ("400 Bad Request", json!({
                                    "error_type": "ITEM_ERROR",
                                    "error_code": "PRODUCT_NOT_READY",
                                    "error_message": "the requested product is not yet ready"
                                }))
                            } else if mock.endless_pagination.load(Ordering::SeqCst) {
                                ("200 OK", json!({
                                    "added": [],
                                    "modified": [],
                                    "removed": [],
                                    "next_cursor": format!("cursor_endless_{call_num}"),
                                    "has_more": true
                                }))
                            } else if cursor.is_empty() {
                                ("200 OK", json!({
                                    "added": [
                                        {
                                            "transaction_id": "tx_1",
                                            "account_id": "acc_card_a",
                                            "name": "Coffee Roasters",
                                            "merchant_name": "Coffee Roasters",
                                            "logo_url": "https://plaid-merchant-logos.plaid.com/old.png",
                                            "amount": 14.50,
                                            "iso_currency_code": "USD",
                                            "date": "2026-12-01",
                                            "pending": true,
                                            "personal_finance_category": { "primary": "FOOD_AND_DRINK" }
                                        },
                                        {
                                            "transaction_id": "tx_dup",
                                            "account_id": "acc_card_b",
                                            "name": "Bookshop",
                                            "amount": 22.00,
                                            "iso_currency_code": "USD",
                                            "date": "2026-12-02",
                                            "pending": false,
                                            "personal_finance_category": { "primary": "GENERAL_MERCHANDISE" }
                                        }
                                    ],
                                    "modified": [],
                                    "removed": [],
                                    "next_cursor": "cursor_page_1",
                                    "has_more": true
                                }))
                            } else if cursor == "cursor_page_1" {
                                if mock.mutation_once.swap(false, Ordering::SeqCst) {
                                    ("400 Bad Request", json!({
                                        "error_type": "TRANSACTIONS_ERROR",
                                        "error_code": "TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION",
                                        "error_message": "Underlying transaction data changed during pagination"
                                    }))
                                } else {
                                    ("200 OK", json!({
                                        "added": [
                                            {
                                                "transaction_id": "tx_dup",
                                                "account_id": "acc_card_b",
                                                "name": "Bookshop",
                                                "logo_url": "https://plaid-merchant-logos.plaid.com/books.png",
                                                "amount": 22.00,
                                                "iso_currency_code": "USD",
                                                "date": "2026-12-02",
                                                "pending": false,
                                                "personal_finance_category": { "primary": "GENERAL_MERCHANDISE" }
                                            },
                                            {
                                                "transaction_id": "tx_payment",
                                                "account_id": "acc_card_a",
                                                "name": "Online Payment",
                                                "amount": -100.00,
                                                "iso_currency_code": "USD",
                                                "date": "2026-12-03",
                                                "pending": false,
                                                "personal_finance_category": { "primary": "LOAN_PAYMENTS" }
                                            }
                                        ],
                                        "modified": [
                                            {
                                                "transaction_id": "tx_1",
                                                "account_id": "acc_card_a",
                                                "name": "Coffee Roasters",
                                                "merchant_name": "Coffee Roasters",
                                                "logo_url": "https://plaid-merchant-logos.plaid.com/coffee.png",
                                                "amount": 16.50,
                                                "iso_currency_code": "USD",
                                                "date": "2026-12-02",
                                                "pending": false,
                                                "personal_finance_category": { "primary": "FOOD_AND_DRINK" }
                                            }
                                        ],
                                        "removed": [],
                                        "next_cursor": "cursor_final_v1",
                                        "has_more": false
                                    }))
                                }
                            } else {
                                let _ = call_num;
                                ("200 OK", json!({
                                    "added": [],
                                    "modified": [],
                                    "removed": [{ "transaction_id": "tx_dup" }],
                                    "next_cursor": "cursor_final_v2",
                                    "has_more": false
                                }))
                            }
                        }
                        "/item/remove" => {
                            if mock.fail_unlink.load(Ordering::SeqCst) {
                                ("500 Internal Server Error", json!({
                                    "error_type": "API_ERROR",
                                    "error_code": "INTERNAL_SERVER_ERROR",
                                    "error_message": "temporary upstream failure"
                                }))
                            } else {
                                ("200 OK", json!({ "request_id": "req_rm" }))
                            }
                        }
                        _ => ("404 Not Found", json!({ "error_message": "not found" })),
                    };
                    let _ = write_http_response(&mut stream, status, "application/json", resp.to_string().as_bytes()).await;
                });
            }
        });

        let sb_mock = Arc::clone(&mock);
        let sb_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = sandbox_listener.accept().await else { break };
                let mock = Arc::clone(&sb_mock);
                tokio::spawn(async move {
                    let Some(req) = read_simple_http_request(&mut stream).await else { return };
                    let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                    let ok = body["client_id"].as_str() == Some(mock.prod_client_id.as_str())
                        && body["secret"].as_str() == Some(mock.sandbox_secret.as_str());
                    if ok {
                        let _ = write_http_response(&mut stream, "200 OK", "application/json", br#"{"institutions":[]}"#).await;
                    } else {
                        let _ = write_http_response(&mut stream, "400 Bad Request", "application/json", br#"{"error_code":"INVALID_API_KEYS"}"#).await;
                    }
                });
            }
        });

        let abort_both = tokio::spawn(async move {
            let _ = tokio::join!(prod_task, sb_task);
        });
        (
            format!("http://127.0.0.1:{prod_port}"),
            format!("http://127.0.0.1:{sandbox_port}"),
            abort_both,
        )
    }

    #[test]
    fn finance_full_lifecycle_keychain_isolation_sync_pagination_and_unlink_guards() {
        let _guard = crate::KEYS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let dir = tempfile::tempdir().unwrap();
        apex_adapters::keys::use_file(dir.path());
        std::env::remove_var(KEY_CLIENT_ID);
        std::env::remove_var(KEY_SECRET);

        rt.block_on(async {
            let mock = Arc::new(MockPlaidState {
                prod_client_id: "65f0c112233445566778899a".into(),
                prod_secret: "prod_trial_secret_998877665544".into(),
                sandbox_secret: "sandbox_secret_112233445566".into(),
                mutation_once: AtomicBool::new(true),
                sync_calls: AtomicUsize::new(0),
                fail_unlink: AtomicBool::new(true),
                balance_get_called: AtomicBool::new(false),
                hosted_ready: AtomicBool::new(false),
                product_not_ready_once: AtomicBool::new(false),
                fail_replay_once: AtomicBool::new(false),
                endless_pagination: AtomicBool::new(false),
                hosted_link_requests: std::sync::Mutex::new(Vec::new()),
                reject_completion_redirect: AtomicBool::new(false),
                institution_logo: std::sync::Mutex::new(Some(TINY_PNG_B64.into())),
                institution_get_by_id_calls: AtomicUsize::new(0),
                fail_institution_logo_once: AtomicBool::new(false),
                institution_logo_options: std::sync::Mutex::new(Vec::new()),
                exchange_calls: AtomicUsize::new(0),
                fail_exchange_once: AtomicBool::new(false),
                invalid_link_token: AtomicBool::new(false),
                link_token_get_calls: AtomicUsize::new(0),
                hosted_second_bank: AtomicBool::new(false),
                enforce_single_use_public_tokens: AtomicBool::new(false),
                spent_public_tokens: std::sync::Mutex::new(HashSet::new()),
                fail_exchange_for_token_once: std::sync::Mutex::new(None),
            });
            let (prod_url, sb_url, server_handle) = spawn_mock_plaid(Arc::clone(&mock)).await;
            let finance = Finance::with_endpoints(dir.path().to_path_buf(), prod_url, sb_url, false);

            // 1. Pasting Sandbox secret is detected and rejected without saving.
            let sb_err = finance
                .save_keys(mock.prod_client_id.clone(), mock.sandbox_secret.clone())
                .await
                .unwrap_err();
            assert!(sb_err.contains("Sandbox secret"), "got: {sb_err}");
            assert!(!finance.snapshot().await.unwrap().configured);

            // 2. Saving valid Production/Trial keys succeeds and masks Client ID.
            let snap = finance
                .save_keys(mock.prod_client_id.clone(), mock.prod_secret.clone())
                .await
                .unwrap();
            assert!(snap.configured);
            assert_eq!(snap.key_source, FinanceKeySource::Saved);
            assert_eq!(snap.client_id_hint.as_deref(), Some("••••899a"));

            // 3. Hosted Link session + strict minted token verification + retry on incomplete session.
            assert!(finance.link_complete("unminted-link-token".into()).await.is_err());
            let session = finance.link_begin(false, false, Arc::new(|| {})).await.unwrap();
            let link_token = session.link_token.unwrap();
            assert!(session.hosted_link_url.is_some());
            assert_eq!(mock.hosted_link_requests.lock().unwrap().pop(), Some(json!({})));

            // 3a. In-app return adds Deck's fixed completion address, nothing else.
            let in_app = finance.link_begin(false, true, Arc::new(|| {})).await.unwrap();
            assert!(in_app.hosted_link_url.is_some());
            assert_eq!(
                mock.hosted_link_requests.lock().unwrap().pop(),
                Some(json!({ "completion_redirect_uri": IN_APP_COMPLETION_REDIRECT }))
            );

            // 3b. If Plaid refuses the completion address, Hosted Link is kept.
            mock.reject_completion_redirect.store(true, Ordering::SeqCst);
            let fallback = finance.link_begin(false, true, Arc::new(|| {})).await.unwrap();
            assert!(fallback.hosted_link_url.is_some(), "fell back to inline Link");
            let tried = std::mem::take(&mut *mock.hosted_link_requests.lock().unwrap());
            assert_eq!(tried, vec![json!({ "completion_redirect_uri": IN_APP_COMPLETION_REDIRECT }), json!({})]);
            mock.reject_completion_redirect.store(false, Ordering::SeqCst);

            let pending = finance.link_complete(link_token.clone()).await.unwrap();
            assert!(!pending.completed);

            // Now Hosted Link finishes; mutation_once triggers pagination restart, deduplicates tx_dup,
            // modifies tx_1 from 14.50 -> 16.50, and commits cursor_final_v1 only after has_more == false.
            mock.hosted_ready.store(true, Ordering::SeqCst);
            let done = finance.link_complete(link_token).await.unwrap();
            assert!(done.completed);
            let snap = done.snapshot;
            assert_eq!(snap.lifetime_slots_used, 1);
            assert_eq!(snap.items.len(), 1);
            assert_eq!(snap.items[0].cursor.as_deref(), Some("cursor_final_v1"));
            assert_eq!(snap.accounts.len(), 2);
            assert_eq!(snap.transactions.len(), 3); // tx_1, tx_dup (deduped!), tx_payment
            assert!(!mock.balance_get_called.load(Ordering::SeqCst), "must never call /accounts/balance/get");
            let observed = snap.net_worth_history.iter().find(|day| !day.estimated).unwrap();
            assert_eq!(observed.net_worth, -535.75);
            let recorded_day = observed.date.clone();

            assert_eq!(snap.transactions.iter().find(|tx| tx.transaction_id == "tx_1").unwrap().logo_url.as_deref(),
                Some("https://plaid-merchant-logos.plaid.com/coffee.png"));
            assert_eq!(snap.transactions.iter().find(|tx| tx.transaction_id == "tx_dup").unwrap().logo_url.as_deref(),
                Some("https://plaid-merchant-logos.plaid.com/books.png"));

            // Positive spend categories exclude the -$100 payment.
            assert_eq!(snap.categories.len(), 2);
            assert_eq!(snap.categories[0].category, "General merchandise");
            assert_eq!(snap.categories[0].amount, 22.0);
            assert_eq!(snap.categories[1].category, "Food and drink");
            assert_eq!(snap.categories[1].amount, 16.5);

            // Re-exchanging the same item_id must NOT double-increment lifetime_slots_used!
            let snap = finance
                .link_exchange("public-production-abc".into(), Some("ins_example1".into()), Some("Example Bank".into()))
                .await
                .unwrap();
            assert_eq!(snap.lifetime_slots_used, 1);
            // The second sync applied removed=[tx_dup] and advanced cursor to cursor_final_v2.
            assert_eq!(snap.items[0].cursor.as_deref(), Some("cursor_final_v2"));
            assert_eq!(snap.transactions.len(), 2);

            // 4. Secret isolation & 0600 permissions check on finance.json.
            let finance_path = dir.path().join(FINANCE_FILE);
            let raw_disk = std::fs::read_to_string(&finance_path).unwrap();
            let persisted: FinanceState = serde_json::from_str(&raw_disk).unwrap();
            assert_eq!(persisted.net_worth_days.get(&recorded_day), Some(&-535.75));
            assert!(!raw_disk.contains(&mock.prod_client_id));
            assert!(!raw_disk.contains(&mock.prod_secret));
            assert!(!raw_disk.contains("access-production-super-secret-token"));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&finance_path).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
            }

            // Refreshing one bank cannot produce a household observation while a second bank is stale.
            let reload = || Finance::with_endpoints(dir.path().to_path_buf(), finance.prod_url.clone(), finance.sandbox_url.clone(), false);
            let partial = reload();
            {
                let mut state = partial.state.lock().unwrap();
                state.net_worth_days.clear();
                let mut stale = linked_item();
                stale.last_synced_at = Some(1_000);
                state.items.push(stale);
                state.accounts.push(account_with_balance("stale-cash", "depository", 900.0));
            }
            let partial_snap = partial.sync(Some("item-example-1".into())).await.unwrap();
            assert!(partial_snap.net_worth_history.iter().all(|point| point.estimated));
            assert!(load_state_file(&finance_path).net_worth_days.is_empty());

            // Load a cache from before daily observations and merchant logos existed.
            let mut legacy: Value = serde_json::from_str(&raw_disk).unwrap();
            legacy.as_object_mut().unwrap().remove("netWorthDays");
            legacy.as_object_mut().unwrap().remove("merchantLogosSynced");
            for row in legacy["transactions"].as_array_mut().unwrap() {
                row.as_object_mut().unwrap().remove("logoUrl");
                if row["transactionId"] == "tx_1" {
                    row["amount"] = json!(18.75);
                }
            }
            std::fs::write(&finance_path, serde_json::to_vec(&legacy).unwrap()).unwrap();
            let upgraded = reload();
            let old_disk = upgraded.snapshot().await.unwrap();
            assert_eq!(old_disk.accounts.len(), 2);
            assert_eq!(old_disk.net_worth_history.last().unwrap().net_worth, -535.75);
            assert!(old_disk.net_worth_history.iter().all(|point| point.estimated));
            assert!(load_state_file(&finance_path).net_worth_days.is_empty());
            mock.fail_replay_once.store(true, Ordering::SeqCst);
            let synced = upgraded.sync(Some("item-example-1".into())).await.unwrap();
            assert!(synced.items[0].error.is_none());
            let interrupted = load_state_file(&finance_path);
            assert!(interrupted.items[0].error.is_none());
            assert!(interrupted.merchant_logos_synced.is_empty());
            assert!(interrupted.transactions.iter().all(|tx| tx.logo_url.is_none()));
            assert_eq!(interrupted.items[0].cursor.as_deref(), Some("cursor_final_v2"));

            let upgraded = reload();
            let result = upgraded.sync(None).await.unwrap();
            assert!(result.items[0].error.is_none());
            assert_eq!(result.transactions.len(), 2, "must not reintroduce removed tx_dup");
            let coffee = result.transactions.iter().find(|tx| tx.transaction_id == "tx_1").unwrap();
            assert_eq!(coffee.amount, 18.75, "historical data must not overwrite today's ledger");
            assert_eq!(coffee.logo_url.as_deref(), Some("https://plaid-merchant-logos.plaid.com/coffee.png"));
            assert_eq!(result.items[0].cursor.as_deref(), Some("cursor_final_v2"));
            let calls = mock.sync_calls.load(Ordering::SeqCst);
            reload().sync(None).await.unwrap();
            assert_eq!(mock.sync_calls.load(Ordering::SeqCst), calls + 1, "no second backfill after restart");

            // 5. Block changing PLAID_CLIENT_ID or removing keys while items are linked.
            let change_err = finance
                .save_keys("different_client_id_12345".into(), mock.prod_secret.clone())
                .await
                .unwrap_err();
            assert!(change_err.contains("Unlink your connected banks"), "got: {change_err}");
            assert!(finance.remove_keys().await.is_err());

            // 6. Transient `/item/remove` error preserves Keychain token and local item!
            let unlink_err = finance.unlink_item("item-example-1".into()).await.unwrap_err();
            assert!(unlink_err.contains("Kept local connection intact"), "got: {unlink_err}");
            assert_eq!(finance.snapshot().await.unwrap().items.len(), 1);
            assert!(apex_adapters::keys::lookup(&item_token_key("item-example-1")).is_some());

            // 7. Successful `/item/remove` deletes Keychain token & local item, preserving monotonic slot count.
            mock.fail_unlink.store(false, Ordering::SeqCst);
            let after_unlink = finance.unlink_item("item-example-1".into()).await.unwrap();
            assert!(after_unlink.items.is_empty());
            assert!(after_unlink.accounts.is_empty());
            assert!(after_unlink.transactions.is_empty());
            assert!(after_unlink.net_worth_history.is_empty());
            assert!(load_state_file(&finance_path).net_worth_days.is_empty());
            assert_eq!(after_unlink.lifetime_slots_used, 1);
            assert!(apex_adapters::keys::lookup(&item_token_key("item-example-1")).is_none());

            // 8. Loopback handoff verifies 32-byte nonce AND Origin header!
            let changed_count = Arc::new(AtomicUsize::new(0));
            let changed_clone = Arc::clone(&changed_count);
            let loop_session = finance
                .link_begin(true, false, Arc::new(move || { changed_clone.fetch_add(1, Ordering::SeqCst); }))
                .await
                .unwrap();
            assert!(loop_session.host_browser_opened);
            let loop_url = finance.last_loopback_url.lock().unwrap().clone().unwrap();
            let parsed_url = reqwest::Url::parse(&loop_url).unwrap();
            let origin = format!("http://127.0.0.1:{}", parsed_url.port().unwrap());

            // Verify loopback HTML keeps the server alive on non-error user cancel so Retry works!
            let page_res = reqwest::Client::new().get(&loop_url).send().await.unwrap();
            assert_eq!(page_res.status().as_u16(), 200);
            let page_html = page_res.text().await.unwrap();
            let on_exit_block = page_html.split("onExit: (err) => {").nth(1).unwrap();
            let (err_branch, cancel_branch) = on_exit_block.split_once("} else {").unwrap();
            assert!(err_branch.contains("fetch(exitUrl"), "fatal error exit shuts down listener");
            assert!(
                !cancel_branch.split("retryBtn.addEventListener").next().unwrap().contains("fetch(exitUrl"),
                "non-error cancel with Retry button must NOT shut down listener"
            );

            // Cross-origin POST is rejected with 403!
            let bad_origin = reqwest::Client::new()
                .post(format!("{loop_url}/exchange"))
                .header("Origin", "https://evil.example")
                .json(&json!({ "publicToken": "public-production-abc" }))
                .send()
                .await
                .unwrap();
            assert_eq!(bad_origin.status().as_u16(), 403);

            // Simulate PRODUCT_NOT_READY right after token exchange on loopback handoff:
            // link_exchange MUST succeed (200 OK + FinanceChanged), persist the item & accounts,
            // and record item.error rather than stranding the Trial slot!
            mock.product_not_ready_once.store(true, Ordering::SeqCst);
            let good = reqwest::Client::new()
                .post(format!("{loop_url}/exchange"))
                .header("Origin", &origin)
                .json(&json!({
                    "publicToken": "public-production-abc",
                    "institutionId": "ins_example1",
                    "institutionName": "Example Bank"
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(good.status().as_u16(), 200);
            let good_json: Value = good.json().await.unwrap();
            assert_eq!(good_json["ok"].as_bool(), Some(true));
            assert!(good_json["warning"].as_str().unwrap().contains("preparing initial purchases"));
            assert_eq!(changed_count.load(Ordering::SeqCst), 1);

            let snap_pending_tx = finance.snapshot().await.unwrap();
            assert_eq!(snap_pending_tx.items.len(), 1);
            assert_eq!(snap_pending_tx.accounts.len(), 2, "accounts from /accounts/get are already visible");
            assert!(snap_pending_tx.items[0].cursor.is_none());
            assert!(snap_pending_tx.items[0].error.as_deref().unwrap().contains("preparing initial purchases"));
            assert!(snap_pending_tx.net_worth_history.iter().all(|point| point.estimated));
            assert!(load_state_file(&finance_path).net_worth_days.is_empty());

            // Follow-up sync clears PRODUCT_NOT_READY error and commits cursor_final_v1.
            let synced_snap = finance.sync(None).await.unwrap();
            assert!(synced_snap.items[0].error.is_none());
            assert_eq!(synced_snap.items[0].cursor.as_deref(), Some("cursor_final_v1"));
            assert!(synced_snap.net_worth_history.iter().any(|point| !point.estimated && point.net_worth == -535.75));

            // 9. MAX_SYNC_PAGES overflow must never commit a partial mid-pagination cursor!
            mock.endless_pagination.store(true, Ordering::SeqCst);
            let page_overflow = finance.sync(Some("item-example-1".into())).await.unwrap_err();
            assert!(page_overflow.contains("exceeded 50 pages"), "got: {page_overflow}");
            let after_overflow = finance.snapshot().await.unwrap();
            assert_eq!(
                after_overflow.items[0].cursor.as_deref(),
                Some("cursor_final_v1"),
                "pre-sync cursor must remain intact on MAX_SYNC_PAGES overflow"
            );
            assert!(after_overflow.items[0].error.as_deref().unwrap().contains("exceeded 50 pages"));
            mock.endless_pagination.store(false, Ordering::SeqCst);

            // Unlink again and verify remove_keys works cleanly.
            finance.unlink_item("item-example-1".into()).await.unwrap();
            let cleared = finance.remove_keys().await.unwrap();
            assert!(!cleared.configured);
            assert_eq!(cleared.key_source, FinanceKeySource::Missing);

            // 10. Keychain stall returns actionable timeout instead of hanging indefinitely.
            let stalled = blocking_keys_with_timeout(Duration::from_millis(25), || {
                std::thread::sleep(Duration::from_millis(120));
                Ok(())
            })
            .await
            .unwrap_err();
            assert!(
                stalled.contains("macOS Keychain") && stalled.contains("did not respond"),
                "unexpected timeout message: {stalled}"
            );

            server_handle.abort();
        });
    }

    #[test]
    fn institution_logo_backfill_caching_null_retry_product_not_ready_and_unlink() {
        let _guard = crate::KEYS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let dir = tempfile::tempdir().unwrap();
        apex_adapters::keys::use_file(dir.path());
        std::env::remove_var(KEY_CLIENT_ID);
        std::env::remove_var(KEY_SECRET);

        rt.block_on(async {
            let expected_logo = format!("data:image/png;base64,{TINY_PNG_B64}");
            let mock = Arc::new(MockPlaidState {
                prod_client_id: "65f0c112233445566778899a".into(),
                prod_secret: "prod_trial_secret_998877665544".into(),
                sandbox_secret: "sandbox_secret_112233445566".into(),
                mutation_once: AtomicBool::new(false),
                sync_calls: AtomicUsize::new(0),
                fail_unlink: AtomicBool::new(false),
                balance_get_called: AtomicBool::new(false),
                hosted_ready: AtomicBool::new(false),
                product_not_ready_once: AtomicBool::new(false),
                fail_replay_once: AtomicBool::new(false),
                endless_pagination: AtomicBool::new(false),
                hosted_link_requests: std::sync::Mutex::new(Vec::new()),
                reject_completion_redirect: AtomicBool::new(false),
                institution_logo: std::sync::Mutex::new(Some(format!("{}\n{}", &TINY_PNG_B64[..20], &TINY_PNG_B64[20..]))),
                institution_get_by_id_calls: AtomicUsize::new(0),
                fail_institution_logo_once: AtomicBool::new(false),
                institution_logo_options: std::sync::Mutex::new(Vec::new()),
                exchange_calls: AtomicUsize::new(0),
                fail_exchange_once: AtomicBool::new(false),
                invalid_link_token: AtomicBool::new(false),
                link_token_get_calls: AtomicUsize::new(0),
                hosted_second_bank: AtomicBool::new(false),
                enforce_single_use_public_tokens: AtomicBool::new(false),
                spent_public_tokens: std::sync::Mutex::new(HashSet::new()),
                fail_exchange_for_token_once: std::sync::Mutex::new(None),
            });
            let (prod_url, sb_url, server_handle) = spawn_mock_plaid(Arc::clone(&mock)).await;
            let reload = || Finance::with_endpoints(dir.path().to_path_buf(), prod_url.clone(), sb_url.clone(), false);
            let finance = reload();
            let finance_path = dir.path().join(FINANCE_FILE);

            finance
                .save_keys(mock.prod_client_id.clone(), mock.prod_secret.clone())
                .await
                .unwrap();

            // 1. Linking without an institution_name calls /institutions/get_by_id in resolve_institution_metadata,
            // captures the logo once, and does not double-fetch during the immediate initial sync.
            let snap = finance
                .link_exchange("public-production-abc".into(), None, None)
                .await
                .unwrap();
            assert_eq!(snap.items[0].institution_name, "Example Bank");
            assert_eq!(snap.items[0].institution_id.as_deref(), Some("ins_example1"));
            assert_eq!(snap.items[0].logo.as_deref(), Some(expected_logo.as_str()));
            assert_eq!(mock.institution_get_by_id_calls.load(Ordering::SeqCst), 1, "no double fetch on link_exchange");
            assert_eq!(
                mock.institution_logo_options.lock().unwrap().last(),
                Some(&json!({ "include_optional_metadata": true }))
            );

            // 2. Subsequent sync after reload skips /institutions/get_by_id completely.
            let reloaded = reload();
            let snap2 = reloaded.sync(None).await.unwrap();
            assert_eq!(snap2.items[0].logo.as_deref(), Some(expected_logo.as_str()));
            assert_eq!(mock.institution_get_by_id_calls.load(Ordering::SeqCst), 1, "cached logo must not re-fetch");

            // 3. Simulate a legacy finance.json missing institutionId, logo, and institutionLogosSynced.
            // A transient /institutions/get_by_id failure must NOT fail sync or set item.error,
            // still backfills institutionId from /accounts/get, and retries on the next sync.
            let mut legacy: Value = serde_json::from_str(&std::fs::read_to_string(&finance_path).unwrap()).unwrap();
            legacy.as_object_mut().unwrap().remove("institutionLogosSynced");
            legacy["items"][0].as_object_mut().unwrap().remove("institutionId");
            legacy["items"][0].as_object_mut().unwrap().remove("logo");
            std::fs::write(&finance_path, serde_json::to_vec(&legacy).unwrap()).unwrap();

            mock.fail_institution_logo_once.store(true, Ordering::SeqCst);
            let upgraded = reload();
            let after_transient = upgraded.sync(None).await.unwrap();
            assert!(after_transient.items[0].error.is_none(), "logo failure must never fail sync");
            assert_eq!(after_transient.items[0].institution_id.as_deref(), Some("ins_example1"));
            assert!(after_transient.items[0].logo.is_none());
            assert!(load_state_file(&finance_path).institution_logos_synced.is_empty(), "transient error leaves retry pending");
            assert_eq!(mock.institution_get_by_id_calls.load(Ordering::SeqCst), 2);

            // Retry succeeds and caches the canonical logo.
            let after_retry = reload().sync(None).await.unwrap();
            assert_eq!(after_retry.items[0].logo.as_deref(), Some(expected_logo.as_str()));
            assert!(load_state_file(&finance_path).institution_logos_synced.contains("item-example-1"));
            assert_eq!(mock.institution_get_by_id_calls.load(Ordering::SeqCst), 3);

            // 4. A bank whose logo is null is still marked synced so we don't re-fetch on every Sync.
            let mut no_logo_legacy: Value = serde_json::from_str(&std::fs::read_to_string(&finance_path).unwrap()).unwrap();
            no_logo_legacy.as_object_mut().unwrap().remove("institutionLogosSynced");
            no_logo_legacy["items"][0].as_object_mut().unwrap().remove("logo");
            std::fs::write(&finance_path, serde_json::to_vec(&no_logo_legacy).unwrap()).unwrap();
            *mock.institution_logo.lock().unwrap() = None;

            let null_logo_snap = reload().sync(None).await.unwrap();
            assert!(null_logo_snap.items[0].logo.is_none());
            assert!(load_state_file(&finance_path).institution_logos_synced.contains("item-example-1"));
            assert_eq!(mock.institution_get_by_id_calls.load(Ordering::SeqCst), 4);
            reload().sync(None).await.unwrap();
            assert_eq!(mock.institution_get_by_id_calls.load(Ordering::SeqCst), 4, "null logo must not re-fetch");

            // 5. Unlink clears institution_logos_synced.
            let finance = reload();
            finance.unlink_item("item-example-1".into()).await.unwrap();
            assert!(load_state_file(&finance_path).institution_logos_synced.is_empty());

            // 6. PRODUCT_NOT_READY on /transactions/sync still fetches and persists the bank logo.
            *mock.institution_logo.lock().unwrap() = Some(TINY_PNG_B64.into());
            mock.product_not_ready_once.store(true, Ordering::SeqCst);
            let pnr_snap = finance
                .link_exchange("public-production-abc".into(), Some("ins_example1".into()), Some("Example Bank".into()))
                .await
                .unwrap();
            assert!(pnr_snap.items[0].error.as_deref().unwrap().contains("preparing initial purchases"));
            assert_eq!(pnr_snap.items[0].logo.as_deref(), Some(expected_logo.as_str()));
            assert_eq!(mock.institution_get_by_id_calls.load(Ordering::SeqCst), 5);

            server_handle.abort();
        });
    }

    #[test]
    fn hosted_link_recovery_persists_retries_transient_exchange_and_survives_restart() {
        let _guard = crate::KEYS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let dir = tempfile::tempdir().unwrap();
        apex_adapters::keys::use_file(dir.path());
        std::env::remove_var(KEY_CLIENT_ID);
        std::env::remove_var(KEY_SECRET);

        rt.block_on(async {
            let mock = Arc::new(MockPlaidState {
                prod_client_id: "65f0c112233445566778899a".into(),
                prod_secret: "prod_trial_secret_998877665544".into(),
                sandbox_secret: "sandbox_secret_112233445566".into(),
                mutation_once: AtomicBool::new(false),
                sync_calls: AtomicUsize::new(0),
                fail_unlink: AtomicBool::new(false),
                balance_get_called: AtomicBool::new(false),
                hosted_ready: AtomicBool::new(false),
                product_not_ready_once: AtomicBool::new(false),
                fail_replay_once: AtomicBool::new(false),
                endless_pagination: AtomicBool::new(false),
                hosted_link_requests: std::sync::Mutex::new(Vec::new()),
                reject_completion_redirect: AtomicBool::new(false),
                institution_logo: std::sync::Mutex::new(Some(TINY_PNG_B64.into())),
                institution_get_by_id_calls: AtomicUsize::new(0),
                fail_institution_logo_once: AtomicBool::new(false),
                institution_logo_options: std::sync::Mutex::new(Vec::new()),
                exchange_calls: AtomicUsize::new(0),
                fail_exchange_once: AtomicBool::new(false),
                invalid_link_token: AtomicBool::new(false),
                link_token_get_calls: AtomicUsize::new(0),
                hosted_second_bank: AtomicBool::new(false),
                enforce_single_use_public_tokens: AtomicBool::new(false),
                spent_public_tokens: std::sync::Mutex::new(HashSet::new()),
                fail_exchange_for_token_once: std::sync::Mutex::new(None),
            });
            let (prod_url, sb_url, server_handle) = spawn_mock_plaid(Arc::clone(&mock)).await;
            let fast_schedule = LinkWatchSchedule {
                fast_interval: Duration::from_millis(20),
                fast_window: Duration::from_secs(5),
                medium_interval: Duration::from_millis(50),
                medium_window: Duration::from_secs(10),
                slow_interval: Duration::from_millis(100),
                max_watch: Duration::from_secs(30),
            };
            let finance_path = dir.path().join(FINANCE_FILE);

            // 1. Transient /item/public_token/exchange error MUST NOT drop pending_link_tokens.
            let finance = Finance::with_endpoints(dir.path().to_path_buf(), prod_url.clone(), sb_url.clone(), false);
            finance
                .save_keys(mock.prod_client_id.clone(), mock.prod_secret.clone())
                .await
                .unwrap();
            let session = finance.link_begin(false, true, Arc::new(|| {})).await.unwrap();
            let link_token = session.link_token.unwrap();
            assert_eq!(load_state_file(&finance_path).pending_link_tokens.len(), 1);

            mock.hosted_ready.store(true, Ordering::SeqCst);
            mock.fail_exchange_once.store(true, Ordering::SeqCst);
            assert!(finance.link_complete(link_token.clone()).await.is_err());
            assert_eq!(
                load_state_file(&finance_path).pending_link_tokens.len(),
                1,
                "transient exchange error must keep link_token for retry"
            );

            // Retry succeeds and clears pending_link_tokens.
            let done = finance.link_complete(link_token.clone()).await.unwrap();
            assert!(done.completed);
            assert_eq!(done.snapshot.items.len(), 1);
            assert!(load_state_file(&finance_path).pending_link_tokens.is_empty());

            // 2. Multi-bank partial exchange: when bank 1 succeeds and bank 2 fails transiently,
            //    retries (even after reload) MUST skip bank 1's single-use public_token and only exchange bank 2.
            finance.unlink_item("item-example-1".into()).await.unwrap();
            mock.hosted_ready.store(false, Ordering::SeqCst);
            mock.hosted_second_bank.store(true, Ordering::SeqCst);
            mock.spent_public_tokens.lock().unwrap().clear();
            mock.enforce_single_use_public_tokens.store(true, Ordering::SeqCst);
            *mock.fail_exchange_for_token_once.lock().unwrap() = Some("public-production-second".into());
            let multi_exchanges_before = mock.exchange_calls.load(Ordering::SeqCst);

            let multi_session = finance.link_begin(false, true, Arc::new(|| {})).await.unwrap();
            let multi_token = multi_session.link_token.unwrap();
            mock.hosted_ready.store(true, Ordering::SeqCst);

            let partial = finance.link_complete(multi_token.clone()).await.unwrap();
            assert!(partial.completed, "first bank succeeded immediately");
            assert_eq!(partial.snapshot.items.len(), 1);
            let persisted_partial = load_state_file(&finance_path);
            assert_eq!(persisted_partial.pending_link_tokens.len(), 1, "pending token stays for second bank retry");
            assert_eq!(
                persisted_partial.pending_link_tokens[0].exchanged_public_token_hashes.len(),
                1,
                "first bank's public_token hash persisted so it is never re-exchanged"
            );
            assert!(
                !std::fs::read_to_string(&finance_path).unwrap().contains("public-production-abc"),
                "raw public_token must never be persisted to finance.json"
            );

            // Reload from disk and retry: bank 1 MUST NOT be re-exchanged (mock would reject with INVALID_PUBLIC_TOKEN).
            let reloaded_multi =
                Finance::with_endpoints(dir.path().to_path_buf(), prod_url.clone(), sb_url.clone(), false);
            let multi_done = reloaded_multi.link_complete(multi_token).await.unwrap();
            assert!(multi_done.completed);
            assert_eq!(multi_done.snapshot.items.len(), 2, "both banks linked cleanly");
            assert!(load_state_file(&finance_path).pending_link_tokens.is_empty());
            assert_eq!(
                mock.exchange_calls.load(Ordering::SeqCst),
                multi_exchanges_before + 3,
                "1 for bank1 + 1 failed bank2 + 1 retried bank2 (bank1 never retried)"
            );

            reloaded_multi.unlink_item("item-example-2".into()).await.unwrap();
            reloaded_multi.unlink_item("item-example-1".into()).await.unwrap();
            mock.hosted_second_bank.store(false, Ordering::SeqCst);
            mock.enforce_single_use_public_tokens.store(false, Ordering::SeqCst);

            // 3. Background watcher MUST keep the token across multiple Pending (empty) polls while
            //    the user is still signing in, then recover once Plaid finishes (e.g. Chase App-to-App OAuth).
            mock.hosted_ready.store(false, Ordering::SeqCst);
            let exchanges_before = mock.exchange_calls.load(Ordering::SeqCst);
            let get_calls_before = mock.link_token_get_calls.load(Ordering::SeqCst);

            let watched = Finance::with_options(
                dir.path().to_path_buf(),
                prod_url.clone(),
                sb_url.clone(),
                false,
                Some(fast_schedule),
            );
            let changed_count = Arc::new(AtomicUsize::new(0));
            let changed_clone = Arc::clone(&changed_count);
            let watched_session = watched
                .link_begin(
                    false,
                    true,
                    Arc::new(move || {
                        changed_clone.fetch_add(1, Ordering::SeqCst);
                    }),
                )
                .await
                .unwrap();
            let watched_token = watched_session.link_token.unwrap();
            assert_eq!(load_state_file(&finance_path).pending_link_tokens.len(), 1);

            // Wait for at least 3 Pending polls before user finishes OAuth; token MUST remain pending.
            for _ in 0..100 {
                if mock.link_token_get_calls.load(Ordering::SeqCst) >= get_calls_before + 3 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            assert!(
                mock.link_token_get_calls.load(Ordering::SeqCst) >= get_calls_before + 3,
                "watcher polled Plaid while user was signing in"
            );
            assert_eq!(
                load_state_file(&finance_path).pending_link_tokens.len(),
                1,
                "Pending polls must NOT drop the link_token before sign-in finishes"
            );
            assert_eq!(changed_count.load(Ordering::SeqCst), 0);

            // Simulate user finishing Chase OAuth in Safari / Chase app later.
            mock.hosted_ready.store(true, Ordering::SeqCst);
            for _ in 0..100 {
                if changed_count.load(Ordering::SeqCst) > 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(changed_count.load(Ordering::SeqCst), 1, "watcher emitted FinanceChanged");
            assert_eq!(watched.snapshot().await.unwrap().items.len(), 1);
            assert!(load_state_file(&finance_path).pending_link_tokens.is_empty());

            // A late client link_complete after watcher recovery returns completed=true without double-exchanging!
            let late = watched.link_complete(watched_token).await.unwrap();
            assert!(late.completed);
            assert_eq!(late.snapshot.items.len(), 1);
            assert_eq!(
                mock.exchange_calls.load(Ordering::SeqCst),
                exchanges_before + 1,
                "must not double-exchange after background recovery"
            );

            // 4. Abandoned sign-in: watcher exits cleanly once max_watch elapses instead of polling forever,
            //    while keeping the token persisted for manual sync(None) rescue until LINK_TOKEN_TTL_MS.
            watched.unlink_item("item-example-1".into()).await.unwrap();
            mock.hosted_ready.store(false, Ordering::SeqCst);
            let short_watch = LinkWatchSchedule {
                fast_interval: Duration::from_millis(15),
                fast_window: Duration::from_millis(40),
                medium_interval: Duration::from_millis(20),
                medium_window: Duration::from_millis(60),
                slow_interval: Duration::from_millis(25),
                max_watch: Duration::from_millis(75),
            };
            let bounded = Finance::with_options(
                dir.path().to_path_buf(),
                prod_url.clone(),
                sb_url.clone(),
                false,
                Some(short_watch),
            );
            let abandoned_session = bounded.link_begin(false, true, Arc::new(|| {})).await.unwrap();
            assert!(abandoned_session.link_token.is_some());
            for _ in 0..50 {
                if !bounded.link_watcher_running.load(Ordering::Acquire) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            assert!(
                !bounded.link_watcher_running.load(Ordering::Acquire),
                "watcher must exit after max_watch elapses"
            );
            let calls_after_exit = mock.link_token_get_calls.load(Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(60)).await;
            assert_eq!(
                mock.link_token_get_calls.load(Ordering::SeqCst),
                calls_after_exit,
                "no further background Plaid calls after watcher exits"
            );
            // Token is still persisted until 6h TTL so sync(None) rescues it if user finishes later.
            assert_eq!(load_state_file(&finance_path).pending_link_tokens.len(), 1);
            drop(bounded);

            // 5. Pending link token survives daemon restart and is rescued by sync(None).
            mock.hosted_ready.store(true, Ordering::SeqCst);
            let after_restart =
                Finance::with_endpoints(dir.path().to_path_buf(), prod_url.clone(), sb_url.clone(), false);
            let rescued = after_restart.sync(None).await.unwrap();
            assert_eq!(rescued.items.len(), 1, "sync(None) rescues persisted Hosted Link across restart");
            assert!(load_state_file(&finance_path).pending_link_tokens.is_empty());

            // 6. Permanent INVALID_LINK_TOKEN removes the pending token cleanly.
            mock.hosted_ready.store(false, Ordering::SeqCst);
            let expired_session = after_restart.link_begin(false, true, Arc::new(|| {})).await.unwrap();
            let expired_token = expired_session.link_token.unwrap();
            assert_eq!(load_state_file(&finance_path).pending_link_tokens.len(), 1);
            mock.invalid_link_token.store(true, Ordering::SeqCst);
            assert!(after_restart.link_complete(expired_token).await.is_err());
            assert!(load_state_file(&finance_path).pending_link_tokens.is_empty());

            server_handle.abort();
        });
    }
}
