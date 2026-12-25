//! Host-scoped plan usage, reset credits, and saved-profile API prepaid balances.
//!
//! Lets paired phones and desktop screens inspect provider quotas and redeem
//! resets directly from the More tab without requiring an open thread ID, while
//! reading strictly from this machine's saved profiles and installed tools (never
//! accepting arbitrary caller-supplied URLs or key names).

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use apex_adapters::{BuildContext, ResetOutcome};
use apex_core::{AgentTool, Backend, ParticipantConfig, PlanUsage, PlanWindow, ResetCredits, RoomEvent};
use futures::future::join_all;
use serde::{Deserialize, Serialize};

use crate::Host;

const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageProviderEntry {
    pub provider: AgentTool,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub shared_by: Vec<String>,
    pub windows: Vec<PlanWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<ResetCredits>,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageApiAccountEntry {
    pub id: String,
    pub label: String,
    pub shared_by: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance_usd: Option<f64>,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSnapshot {
    pub providers: Vec<UsageProviderEntry>,
    pub api_accounts: Vec<UsageApiAccountEntry>,
    pub fetched_at: i64,
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageResetOutcome {
    Reset,
    NothingToReset,
    NoCredit,
    AlreadyRedeemed,
}

impl From<ResetOutcome> for UsageResetOutcome {
    fn from(outcome: ResetOutcome) -> Self {
        match outcome {
            ResetOutcome::Reset => Self::Reset,
            ResetOutcome::NothingToReset => Self::NothingToReset,
            ResetOutcome::NoCredit => Self::NoCredit,
            ResetOutcome::AlreadyRedeemed => Self::AlreadyRedeemed,
        }
    }
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageResetReply {
    pub outcome: UsageResetOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanUsage>,
}

pub fn provider_short_name(tool: AgentTool) -> &'static str {
    match tool {
        AgentTool::ClaudeCode => "Claude",
        AgentTool::Codex => "Codex",
        AgentTool::Gemini => "Gemini",
        AgentTool::Grok => "Grok",
        AgentTool::Muse => "Muse",
    }
}

fn provider_order(tool: AgentTool) -> u8 {
    match tool {
        AgentTool::ClaudeCode => 0,
        AgentTool::Codex => 1,
        AgentTool::Gemini => 2,
        AgentTool::Grok => 3,
        AgentTool::Muse => 4,
    }
}

/// Known prepaid-balance API hosts supported by `apex_adapters::api_balance`.
/// Returns `(stable_id_prefix, friendly_label)` only for hosts with a balance API,
/// skipping local Ollama, loopback gateways, and providers without prepaid balance endpoints.
pub fn balance_api_host(base_url: &str) -> Option<(&'static str, &'static str)> {
    let host = reqwest::Url::parse(base_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_lowercase))?;
    match host.as_str() {
        "api.venice.ai" => Some(("venice", "Venice")),
        "openrouter.ai" => Some(("openrouter", "OpenRouter")),
        "api.deepseek.com" => Some(("deepseek", "DeepSeek")),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub(crate) struct GroupedReads {
    pub agent_reads: Vec<(AgentTool, Option<String>, Vec<String>)>,
    pub api_reads: Vec<(String, String, String, Option<String>, Vec<String>)>,
}

/// Group saved profiles into unique `(AgentTool, Option<model>)` plan queries and
/// unique `(base_url, api_key_env)` balance queries, keeping display names in order.
/// Account-wide providers collapse to `model = None` so they make one read and
/// share one cache slot; per-model providers (`plan_usage_is_per_model`) keep
/// distinct models separate.
pub(crate) fn group_profiles(profiles: &[ParticipantConfig]) -> GroupedReads {
    let mut agents: Vec<(AgentTool, Option<String>, Vec<String>)> = Vec::new();
    let mut apis: Vec<(String, String, String, Option<String>, Vec<String>)> = Vec::new();

    for profile in profiles {
        let who = profile.display_name.trim();
        let display = if who.is_empty() { profile.id.as_str() } else { who };
        match &profile.backend {
            Backend::Agent { tool, model } => {
                let normalized_model = if apex_adapters::plan_usage_is_per_model(*tool) {
                    model
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                } else {
                    None
                };
                if let Some(existing) = agents.iter_mut().find(|(t, m, _)| {
                    *t == *tool
                        && m.as_deref().map(str::to_lowercase)
                            == normalized_model.as_deref().map(str::to_lowercase)
                }) {
                    if !existing.2.iter().any(|n| n == display) {
                        existing.2.push(display.to_string());
                    }
                } else {
                    agents.push((*tool, normalized_model, vec![display.to_string()]));
                }
            }
            Backend::OpenAiCompatible { base_url, api_key_env, .. } => {
                let Some((prefix, label)) = balance_api_host(base_url) else {
                    continue;
                };
                let key_env = api_key_env
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                if key_env.is_none() {
                    continue;
                }
                let clean_base = base_url.trim().trim_end_matches('/').to_string();
                let id = format!("{prefix}:{}", key_env.as_deref().unwrap_or_default());
                if let Some(existing) = apis.iter_mut().find(|(existing_id, _, _, _, _)| *existing_id == id) {
                    if !existing.4.iter().any(|n| n == display) {
                        existing.4.push(display.to_string());
                    }
                } else {
                    apis.push((id, label.to_string(), clean_base, key_env, vec![display.to_string()]));
                }
            }
            _ => {}
        }
    }

    agents.sort_by(|a, b| provider_order(a.0).cmp(&provider_order(b.0)).then_with(|| a.1.cmp(&b.1)));
    GroupedReads { agent_reads: agents, api_reads: apis }
}

/// Two readings of one window can differ this much: a provider's reset time lands
/// either side of a second boundary from one read to the next.
const SAME_RESET_SECS: u64 = 60;

/// True when two sets of windows report the same per-model quota group (for
/// example, two Gemini models drawing from the shared family bucket).
/// Requires exact meter values so distinct groups with similar low usage are
/// not falsely merged.
fn same_plan(a: &[PlanWindow], b: &[PlanWindow]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.name == b.name
                && a.window_minutes == b.window_minutes
                && a.used_percent == b.used_percent
                && match (a.resets_at, b.resets_at) {
                    (Some(a), Some(b)) => a.abs_diff(b) <= SAME_RESET_SECS,
                    (None, None) => true,
                    _ => false,
                }
        })
}

/// Merge entries of the same `AgentTool`: account-wide providers always merge
/// into one card, while per-model providers merge only models that report the
/// same quota group windows and keep distinct quota groups separate.
pub(crate) fn merge_provider_entries(raw: Vec<(AgentTool, Option<String>, Vec<String>, Option<PlanUsage>)>) -> Vec<UsageProviderEntry> {
    let mut by_tool: BTreeMap<u8, Vec<UsageProviderEntry>> = BTreeMap::new();

    for (tool, model, names, plan) in raw {
        let per_model = apex_adapters::plan_usage_is_per_model(tool);
        let model = per_model.then_some(model).flatten();
        let windows = plan.as_ref().map(|p| p.windows.clone()).unwrap_or_default();
        let credits = plan.and_then(|p| p.reset_credits);
        let bucket = by_tool.entry(provider_order(tool)).or_default();

        let same = if per_model {
            bucket.iter_mut().find(|entry| same_plan(&entry.windows, &windows))
        } else {
            bucket.first_mut()
        };

        if let Some(same) = same {
            if same.windows.is_empty() && !windows.is_empty() {
                same.windows = windows;
            } else if same.windows.len() == windows.len()
                && same
                    .windows
                    .iter()
                    .zip(&windows)
                    .all(|(a, b)| a.name == b.name && a.window_minutes == b.window_minutes)
            {
                // Show the later reading: a window's meter only climbs until it resets.
                for (kept, other) in same.windows.iter_mut().zip(&windows) {
                    kept.used_percent = kept.used_percent.max(other.used_percent);
                    kept.resets_at = kept.resets_at.max(other.resets_at);
                }
            }
            if same.model != model {
                same.model = None;
            }
            for name in names {
                if !same.shared_by.contains(&name) {
                    same.shared_by.push(name);
                }
            }
            if same.credits.is_none() && credits.is_some() {
                same.credits = credits;
            }
        } else {
            bucket.push(UsageProviderEntry {
                provider: tool,
                label: provider_short_name(tool).to_string(),
                model,
                shared_by: names,
                windows,
                credits,
            });
        }
    }

    let mut out = Vec::new();
    for (_, mut entries) in by_tool {
        let multiple = entries.len() > 1;
        for entry in &mut entries {
            entry.shared_by.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
            if multiple {
                if let Some(model) = entry.model.as_deref() {
                    entry.label = format!("{} ({model})", provider_short_name(entry.provider));
                }
            }
        }
        out.extend(entries);
    }
    out
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl Host {
    pub(crate) fn usage_build_context(&self) -> BuildContext {
        BuildContext {
            path: crate::agents::login_path(),
            data_dir: Some(self.data_dir().to_path_buf()),
            ..Default::default()
        }
    }

    /// Read plan limits, reset credits, and prepaid API balances for this machine's
    /// saved profiles concurrently without requiring an open thread.
    pub async fn usage_snapshot(&self) -> Result<UsageSnapshot, String> {
        let profiles = self.chat_saved_profiles()?;
        let grouped = group_profiles(&profiles);
        let context = self.usage_build_context();

        let plan_futures = grouped.agent_reads.into_iter().map(|(tool, model, shared_by)| {
            let ctx = context.clone();
            async move {
                let plan = tokio::time::timeout(
                    FETCH_TIMEOUT,
                    apex_adapters::plan_usage(tool, model.as_deref(), &ctx),
                )
                .await
                .ok()
                .flatten();
                (tool, model, shared_by, plan)
            }
        });

        let balance_futures = grouped.api_reads.into_iter().map(|(id, label, base_url, key_env, mut shared_by)| {
            async move {
                shared_by.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
                // Look up whether the key exists on the blocking pool first so macOS Keychain
                // never stalls Tokio async worker threads when no key is saved.
                let env_name = key_env.clone();
                let has_key = match env_name {
                    Some(name) => tokio::time::timeout(
                        Duration::from_secs(3),
                        tokio::task::spawn_blocking(move || apex_adapters::keys::lookup(&name).is_some()),
                    )
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or(false),
                    None => false,
                };
                let balance_usd = if has_key {
                    tokio::time::timeout(
                        FETCH_TIMEOUT,
                        apex_adapters::api_balance(&base_url, key_env.as_deref()),
                    )
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
                } else {
                    None
                };
                UsageApiAccountEntry { id, label, shared_by, balance_usd }
            }
        });

        let (raw_plans, raw_balances) = tokio::join!(join_all(plan_futures), join_all(balance_futures));
        let providers = merge_provider_entries(raw_plans);
        let api_accounts = raw_balances
            .into_iter()
            .filter(|entry| entry.balance_usd.is_some())
            .collect();

        Ok(UsageSnapshot {
            providers,
            api_accounts,
            fetched_at: now_ms(),
        })
    }

    /// Spend one of `tool`'s usage resets outside any thread, and broadcast the
    /// refreshed plan to every currently open room on this host. `account` is
    /// the mark the credit was shown with, as for `room_plan_reset`.
    pub async fn usage_plan_reset(
        &self,
        tool: AgentTool,
        credit: Option<String>,
        key: Option<String>,
        account: Option<String>,
    ) -> Result<UsageResetReply, String> {
        let (reply, whose) = self.spend_reset(tool, credit.clone(), key, None, account.as_deref()).await?;
        self.note_reset_by_hand(tool, whose.as_deref(), credit.as_deref(), reply.outcome);
        Ok(reply)
    }

    /// `usage_plan_reset`, keeping why it failed for a caller that tries again.
    /// With `account`, nothing is sent unless that is who is signed in, and
    /// with `shown`, unless the credit was shown for that account. Gives
    /// whose reset it was too, when that is known.
    pub(crate) async fn spend_reset(
        &self,
        tool: AgentTool,
        credit: Option<String>,
        key: Option<String>,
        account: Option<&str>,
        shown: Option<&str>,
    ) -> Result<(UsageResetReply, Option<String>), apex_adapters::ResetFailure> {
        let context = self.usage_build_context();
        let (outcome, plan, whose) = apex_adapters::use_plan_reset(
            tool,
            credit.as_deref(),
            key.as_deref(),
            account,
            shown,
            &context,
        )
        .await?;
        if let Some(ref plan) = plan {
            let open: Vec<String> = self.rooms.lock().unwrap().keys().cloned().collect();
            for id in open {
                self.room_event(&id, RoomEvent::plan(plan));
            }
        }
        Ok((UsageResetReply {
            outcome: outcome.into(),
            plan,
        }, whose))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::{Access, ParticipantId, ResetCredit};

    fn make_agent(id: &str, name: &str, tool: AgentTool, model: Option<&str>) -> ParticipantConfig {
        ParticipantConfig {
            can_read_images: false,
            id: ParticipantId::new(id),
            display_name: name.to_string(),
            persona: String::new(),
            backend: Backend::Agent {
                tool,
                model: model.map(str::to_string),
            },
            effort: None,
            speed: None,
            access: Access::Read,
            appearance: None,
            media: None,
            voice: None,
        }
    }

    fn make_api(id: &str, name: &str, base_url: &str, key_env: Option<&str>) -> ParticipantConfig {
        ParticipantConfig {
            can_read_images: false,
            id: ParticipantId::new(id),
            display_name: name.to_string(),
            persona: String::new(),
            backend: Backend::OpenAiCompatible {
                base_url: base_url.to_string(),
                model: "test-model".to_string(),
                api_key_env: key_env.map(str::to_string),
            },
            effort: None,
            speed: None,
            access: Access::Read,
            appearance: None,
            media: None,
            voice: None,
        }
    }

    #[test]
    fn groups_saved_profiles_and_filters_non_balance_api_hosts() {
        let profiles = vec![
            make_agent("gayble", "Gayble", AgentTool::ClaudeCode, Some("claude-opus-4-7")),
            make_agent("opussy", "Opussy", AgentTool::ClaudeCode, Some("claude-opus-4-7")),
            make_agent("negron", "Negron", AgentTool::ClaudeCode, Some("claude-sonnet-4-6")),
            make_agent("null", "Null", AgentTool::Codex, Some("gpt-5.4")),
            make_agent("codex2", "Codex Two", AgentTool::Codex, None),
            make_agent("flash", "Flash", AgentTool::Gemini, Some("gemini-3.8-flash")),
            make_agent("argon1", "Argon One", AgentTool::Gemini, Some("gemini-4-argon")),
            make_agent("argon2", "Argon Two", AgentTool::Gemini, Some(" Gemini-4-Argon ")),
            make_api("ven1", "Venice Bot", "https://api.venice.ai/api/v1", Some("VENICE_API_KEY")),
            make_api("ven2", "Painter", "https://api.venice.ai/api/v1/", Some("VENICE_API_KEY")),
            make_api("local", "Ollama", "http://127.0.0.1:11434/v1", None),
            make_api("custom", "Gateway", "https://gateway.internal.example/v1", Some("GW_KEY")),
        ];

        let grouped = group_profiles(&profiles);
        // Account-wide providers (Claude, Codex) collapse to one model-less read each;
        // per-model Gemini keeps distinct models separate while deduping case/whitespace.
        assert_eq!(grouped.agent_reads.len(), 4);
        assert_eq!(grouped.agent_reads[0].0, AgentTool::ClaudeCode);
        assert_eq!(grouped.agent_reads[0].1, None);
        assert_eq!(grouped.agent_reads[0].2, vec!["Gayble", "Opussy", "Negron"]);
        assert_eq!(grouped.agent_reads[1].0, AgentTool::Codex);
        assert_eq!(grouped.agent_reads[1].1, None);
        assert_eq!(grouped.agent_reads[1].2, vec!["Null", "Codex Two"]);
        assert_eq!(grouped.agent_reads[2].0, AgentTool::Gemini);
        assert_eq!(grouped.agent_reads[2].1.as_deref(), Some("gemini-3.8-flash"));
        assert_eq!(grouped.agent_reads[2].2, vec!["Flash"]);
        assert_eq!(grouped.agent_reads[3].0, AgentTool::Gemini);
        assert_eq!(grouped.agent_reads[3].1.as_deref(), Some("gemini-4-argon"));
        assert_eq!(grouped.agent_reads[3].2, vec!["Argon One", "Argon Two"]);
        assert_eq!(grouped.api_reads.len(), 1);
        assert_eq!(grouped.api_reads[0].0, "venice:VENICE_API_KEY");
        assert_eq!(grouped.api_reads[0].1, "Venice");
        assert_eq!(grouped.api_reads[0].4, vec!["Venice Bot", "Painter"]);
    }

    #[test]
    fn merges_same_provider_models_with_identical_windows_and_preserves_distinct_quotas() {
        let shared_window = vec![PlanWindow {
            name: "five_hour".into(),
            used_percent: 92,
            window_minutes: Some(300),
            resets_at: Some(1_900_000_000),
        }];
        let credits = ResetCredits {
            available: 2,
            credits: vec![ResetCredit {
                id: "cr-1".into(),
                title: Some("Extra reset".into()),
                description: None,
                granted_at: 1_900_000_000,
                expires_at: Some(1_900_500_000),
            }],
            account: None,
        };
        let distinct_a = vec![PlanWindow {
            name: "argon".into(),
            used_percent: 40,
            window_minutes: Some(300),
            resets_at: None,
        }];
        let distinct_b = vec![PlanWindow {
            name: "carbon".into(),
            used_percent: 10,
            window_minutes: Some(300),
            resets_at: None,
        }];

        let merged = merge_provider_entries(vec![
            (
                AgentTool::ClaudeCode,
                Some("claude-opus-4-7".into()),
                vec!["Opussy".into(), "Gayble".into()],
                Some(PlanUsage {
                    provider: AgentTool::ClaudeCode,
                    windows: shared_window.clone(),
                    partial: false,
                    reset_credits: Some(credits.clone()),
                }),
            ),
            (
                AgentTool::ClaudeCode,
                Some("claude-sonnet-4-6".into()),
                vec!["Negron".into()],
                Some(PlanUsage {
                    provider: AgentTool::ClaudeCode,
                    windows: shared_window.clone(),
                    partial: false,
                    reset_credits: None,
                }),
            ),
            (
                AgentTool::Gemini,
                Some("gemini-argon".into()),
                vec!["Flash".into()],
                Some(PlanUsage {
                    provider: AgentTool::Gemini,
                    windows: distinct_a,
                    partial: false,
                    reset_credits: None,
                }),
            ),
            (
                AgentTool::Gemini,
                Some("gemini-carbon".into()),
                vec!["Cabron".into()],
                Some(PlanUsage {
                    provider: AgentTool::Gemini,
                    windows: distinct_b,
                    partial: false,
                    reset_credits: None,
                }),
            ),
        ]);

        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].label, "Claude");
        assert_eq!(merged[0].model, None);
        assert_eq!(merged[0].shared_by, vec!["Gayble", "Negron", "Opussy"]);
        assert_eq!(merged[0].credits, Some(credits));
        assert_eq!(merged[1].label, "Gemini (gemini-argon)");
        assert_eq!(merged[2].label, "Gemini (gemini-carbon)");
    }

    fn plan_windows(provider: AgentTool, five_hour: (u32, u64), seven_day: (u32, u64)) -> Option<PlanUsage> {
        let window = |name: &str, minutes: u64, (used_percent, resets_at): (u32, u64)| PlanWindow {
            name: name.into(),
            used_percent,
            window_minutes: Some(minutes),
            resets_at: Some(resets_at),
        };
        Some(PlanUsage {
            provider,
            windows: vec![window("five_hour", 300, five_hour), window("seven_day", 10_080, seven_day)],
            partial: false,
            reset_credits: None,
        })
    }

    #[test]
    fn account_wide_providers_never_split_even_on_divergent_or_failed_reads() {
        let merged = merge_provider_entries(vec![
            (
                AgentTool::ClaudeCode,
                Some("claude-fable-5-2".into()),
                vec!["Gayble".into()],
                None,
            ),
            (
                AgentTool::ClaudeCode,
                None,
                vec!["Opussy".into(), "Methos".into()],
                plan_windows(AgentTool::ClaudeCode, (47, 1_796_731_200), (63, 1_796_839_200)),
            ),
        ]);

        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].label, "Claude");
        assert_eq!(merged[0].model, None);
        assert_eq!(merged[0].shared_by, vec!["Gayble", "Methos", "Opussy"]);
        assert_eq!(merged[0].windows[0].resets_at, Some(1_796_731_200));
        assert_eq!(merged[0].windows[1].used_percent, 63);
    }

    #[test]
    fn merges_same_gemini_group_read_a_moment_apart_and_keeps_distinct_groups_apart() {
        // Two Gemini models drawing from the same shared family group whose reset
        // timestamps land either side of a second boundary merge into one card.
        let same_group = merge_provider_entries(vec![
            (
                AgentTool::Gemini,
                Some("gemini-3.8-flash".into()),
                vec!["Flash".into()],
                plan_windows(AgentTool::Gemini, (0, 1_796_731_199), (2, 1_796_839_199)),
            ),
            (
                AgentTool::Gemini,
                Some("gemini-3.5-pro".into()),
                vec!["Cabron".into()],
                plan_windows(AgentTool::Gemini, (0, 1_796_731_200), (2, 1_796_839_200)),
            ),
        ]);
        assert_eq!(same_group.len(), 1);
        assert_eq!(same_group[0].label, "Gemini");
        assert_eq!(same_group[0].model, None);
        assert_eq!(same_group[0].shared_by, vec!["Cabron", "Flash"]);
        assert_eq!(same_group[0].windows[0].resets_at, Some(1_796_731_200));

        // Two distinct Gemini quota groups with normalized five_hour/seven_day names
        // must NOT merge even when their meters are only 1-2 points apart.
        let small_meter_diff = merge_provider_entries(vec![
            (
                AgentTool::Gemini,
                Some("gemini-3.8-flash".into()),
                vec!["Flash".into()],
                plan_windows(AgentTool::Gemini, (0, 1_796_731_200), (2, 1_796_839_200)),
            ),
            (
                AgentTool::Gemini,
                Some("gemini-4-argon".into()),
                vec!["Argon".into()],
                plan_windows(AgentTool::Gemini, (0, 1_796_731_200), (0, 1_796_839_200)),
            ),
        ]);
        assert_eq!(small_meter_diff.len(), 2);
        assert_eq!(small_meter_diff[0].label, "Gemini (gemini-3.8-flash)");
        assert_eq!(small_meter_diff[1].label, "Gemini (gemini-4-argon)");

        // Distinct reset windows also stay apart.
        let other_reset = merge_provider_entries(vec![
            (
                AgentTool::Gemini,
                Some("gemini-3.8-flash".into()),
                vec!["Flash".into()],
                plan_windows(AgentTool::Gemini, (0, 1_796_731_200), (2, 1_796_839_200)),
            ),
            (
                AgentTool::Gemini,
                Some("gemini-4-argon".into()),
                vec!["Argon".into()],
                plan_windows(AgentTool::Gemini, (0, 1_796_734_800), (2, 1_796_839_200)),
            ),
        ]);
        assert_eq!(other_reset.len(), 2);
    }
}
