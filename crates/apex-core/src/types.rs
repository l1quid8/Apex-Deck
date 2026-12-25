use serde::{Deserialize, Serialize};

/// Stable identifier for a participant inside one room. Also used as the
/// `@handle` people and bots type to address it.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ParticipantId(pub String);

impl ParticipantId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ParticipantId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a participant is allowed to do to the workspace it runs in.
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// May read files but not change them.
    #[default]
    Read,
    /// May edit files and run commands, but each one is shown to the
    /// person first and only happens if they approve it.
    Ask,
    /// May edit files.
    Edits,
    /// May edit files and run commands.
    Full,
}

/// A coding agent Apex Deck knows how to run without being told the
/// command. The adapter builds the right command line for each one.
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentTool {
    ClaudeCode,
    Codex,
    Gemini,
    Grok,
    /// Meta's Muse Code, run through its session host on the person's
    /// own subscription.
    Muse,
}

impl AgentTool {
    /// Prefix used in gateway model IDs.
    pub fn prefix(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::Grok => "grok",
            Self::Muse => "muse",
        }
    }
}

impl std::fmt::Display for AgentTool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.prefix())
    }
}

impl std::str::FromStr for AgentTool {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "claude" | "claude_code" | "claudecode" => Ok(Self::ClaudeCode),
            "codex" => Ok(Self::Codex),
            "gemini" | "agy" | "antigravity" => Ok(Self::Gemini),
            "grok" => Ok(Self::Grok),
            "muse" => Ok(Self::Muse),
            _ => Err("unknown agent tool"),
        }
    }
}

/// How a participant is reached.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Backend {
    /// An HTTP API that speaks the OpenAI-style chat completions format.
    /// The API key is looked up at run time from the environment variable
    /// named in `api_key_env`; it is never stored in the config.
    OpenAiCompatible {
        base_url: String,
        model: String,
        #[serde(default)]
        api_key_env: Option<String>,
    },
    /// A known coding agent, run once per turn. `model` is passed to the
    /// tool as given; `None` uses whatever the tool is set up to use.
    Agent {
        tool: AgentTool,
        #[serde(default)]
        model: Option<String>,
    },
    /// A command-line tool run once per turn. The prompt is written to its
    /// standard input and the reply is read from its standard output.
    Cli {
        program: String,
        #[serde(default)]
        args: Vec<String>,
    },
    /// A canned participant that needs no model. Useful for demos and tests.
    Scripted {
        #[serde(default)]
        lines: Vec<String>,
    },
}

/// Everything needed to put one bot in a room.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParticipantConfig {
    pub id: ParticipantId,
    pub display_name: String,
    pub backend: Backend,
    /// Extra instructions that give this bot its character.
    #[serde(default)]
    pub persona: String,
    #[serde(default)]
    pub access: Access,
    /// Legacy profile field retained for wire compatibility. Image support comes from the model.
    #[serde(default)]
    pub can_read_images: bool,
    /// How hard the model should think, in the backend's own words (for
    /// example "low" or "high"). `None` leaves the backend's default.
    #[serde(default)]
    pub effort: Option<String>,
    /// Standard or fast output, for tools that offer both. `None` leaves
    /// the tool's own setting (Codex's `service_tier`, for example).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<Speed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<AgentAppearance>,
    /// Choices for a bot whose model makes pictures or videos. Unset
    /// choices use the defaults in `apex_adapters::media`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaSettings>,
    /// The voice this bot speaks with on calls (a Kokoro voice id such as
    /// "bf_emma"). `None` uses the app's default voice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
}

impl ParticipantConfig {
    /// Whether `next` changes only non-permission turn settings (display name,
    /// model within the same backend, reasoning effort, and speed).
    pub fn is_turn_setting_update(&self, next: &Self) -> bool {
        let mut permitted = self.clone();
        permitted.display_name = next.display_name.clone();
        permitted.effort = next.effort.clone();
        permitted.speed = next.speed;
        match (&mut permitted.backend, &next.backend) {
            (Backend::Agent { model, .. }, Backend::Agent { model: new, .. }) => *model = new.clone(),
            (Backend::OpenAiCompatible { model, .. }, Backend::OpenAiCompatible { model: new, .. }) => *model = new.clone(),
            _ => {}
        }
        &permitted == next
    }
}

impl Backend {
    /// The model setting as a reply records it: empty for a tool left on its
    /// own default, `None` for a backend with no model.
    pub fn model_setting(&self) -> Option<String> {
        match self {
            Self::OpenAiCompatible { model, .. } => Some(model.trim().to_string()),
            Self::Agent { model, .. } => Some(model.as_deref().unwrap_or_default().trim().to_string()),
            Self::Cli { .. } | Self::Scripted { .. } => None,
        }
    }

    pub fn enforces_print_read(&self) -> bool {
        match self {
            Self::Cli { .. } | Self::Agent { tool: AgentTool::Gemini, .. } => false,
            Self::Agent { tool: AgentTool::ClaudeCode | AgentTool::Codex | AgentTool::Grok | AgentTool::Muse, .. }
                | Self::OpenAiCompatible { .. } | Self::Scripted { .. } => true,
        }
    }
}

impl ParticipantConfig {
    /// Whether Deck gives this agent its command line (`"$APEX_DECK_BIN"`):
    /// every coding agent, custom command and text API model. Picture and
    /// video bots and scripted test bots have no shell to run it from. An API
    /// model gets it only on turns where it has tools (see `api_tools`).
    pub fn has_deck_cli(&self) -> bool {
        match self.backend {
            Backend::Agent { .. } | Backend::Cli { .. } => true,
            Backend::OpenAiCompatible { .. } => self.media.is_none(),
            Backend::Scripted { .. } => false,
        }
    }
}

/// How fast a bot's tool answers. Fast costs more on both Codex and Claude.
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speed {
    Standard,
    Fast,
}

/// What an image or video bot makes, as the person set it. Each choice is
/// sent only when the model lists it.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct MediaSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Video length such as "5s".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<bool>,
    /// Send the last description with each new message, since these models
    /// remember nothing. On when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_on_last: Option<bool>,
}

/// A model a tool offers, for the model picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelChoice {
    /// The name passed to the tool, exactly as it expects it.
    pub id: String,
    /// A friendlier name to show next to the id.
    #[serde(default)]
    pub label: Option<String>,
    /// The effort levels this model accepts. `None` means not known; an
    /// empty list means the model has no effort setting.
    #[serde(default)]
    pub efforts: Option<Vec<String>>,
}

/// Who wrote a message.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Speaker {
    Human,
    Bot(ParticipantId),
}

/// One entry in the shared transcript.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MessageOrigin {
    pub machine: String,
    pub room: String,
    pub seq: usize,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    /// Stable source position, independent of the editable transcript index.
    #[serde(default, rename = "originSeq", skip_serializing_if = "Option::is_none")]
    pub origin_seq: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<MessageOrigin>,
    #[serde(default, rename = "clientMessageId", alias = "client_message_id", skip_serializing_if = "Option::is_none")]
    pub client_message_id: Option<String>,
    #[serde(default, rename = "replyToClientMessageId", alias = "reply_to_client_message_id", skip_serializing_if = "Option::is_none")]
    pub reply_to_client_message_id: Option<String>,
    /// Display label for a reply merged after the chat moved to another host.
    #[serde(default, rename = "lateReplyFrom", skip_serializing_if = "Option::is_none")]
    pub late_reply_from: Option<String>,
    /// The model a bot's reply ran on, as its settings named it. Empty when the
    /// tool used its own default; absent on replies saved before this was
    /// recorded and from bots that have no model to name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<String>,
    /// Bundled Deck skill IDs applied to this human message's turn only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    /// Unavailable skill IDs dropped when sending a queued or stale draft.
    #[serde(default, rename = "droppedSkills", skip_serializing_if = "Vec::is_empty")]
    pub dropped_skills: Vec<String>,
    /// Position in the transcript, starting at 0.
    pub seq: usize,
    pub speaker: Speaker,
    pub text: String,
    /// When it was added, in milliseconds since the Unix epoch. Messages
    /// saved before this was recorded have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
}

impl Message {
    pub fn from_print_run(&self) -> bool {
        self.client_message_id.as_deref().into_iter().chain(self.reply_to_client_message_id.as_deref())
            .any(|id| id.starts_with("apex-print:"))
    }
}

/// How full a participant's context window was on its latest request: the
/// tokens the model was given against the most it can take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextUse {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub estimated: bool,
    pub used_tokens: u64,
    pub window_tokens: u64,
}

/// One rate-limit window of a provider plan, as the tool reports it.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanWindow {
    /// The tool's own name for the window, such as "five_hour" or "primary".
    pub name: String,
    /// How much of the window is used, 0 to 100.
    pub used_percent: u32,
    /// How long the window is, when reported.
    #[serde(default)]
    pub window_minutes: Option<u64>,
    /// When the window starts over, in Unix seconds, when reported.
    #[serde(default)]
    pub resets_at: Option<u64>,
}

/// How much of a provider account's plan is used. The plan belongs to the
/// account, so every agent on that provider shares it.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanUsage {
    pub provider: AgentTool,
    pub windows: Vec<PlanWindow>,
    /// True when only the windows listed changed, and any others keep their
    /// last value. False when this is the whole picture.
    #[serde(default)]
    pub partial: bool,
    /// Resets the provider has granted, which put the plan's windows back to
    /// empty when used. `None` when this report didn't say, so the last
    /// known credits still stand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_credits: Option<ResetCredits>,
}

/// The usage resets an account can use, as its provider lists them.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ResetCredits {
    /// How many are available. The provider may list fewer than this.
    pub available: u64,
    /// The ones it listed, soonest to expire first.
    pub credits: Vec<ResetCredit>,
    /// An opaque mark for the account they belong to. Given back with a request
    /// to use one, so a reset shown for one account is never used on another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

/// One usage reset a provider granted.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResetCredit {
    /// The provider's own id, given back to use it.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Unix seconds.
    pub granted_at: u64,
    /// Unix seconds, or `None` when it never expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
}

/// Tokens a participant has used in one thread, over the turns that
/// reported a count. Saved with the thread.
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct TokenTotals {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_reported_turns: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_reported_turns: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input: Option<u64>,
    pub input: u64,
    pub output: u64,
    /// Turns that reported a count.
    pub turns: u64,
    /// What those turns cost in millionths of a US dollar, as the provider reported it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cost_micros: u64,
    /// Turns whose cost wasn't reported. Their cost is unknown, not zero.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unknown_cost_turns: u64,
    /// Costs that were estimated (such as a media quote), in millionths of a US dollar.
    /// Kept apart from `cost_micros` so totals never present an estimate as reported.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub estimated_cost_micros: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl TokenTotals {
    /// Count one turn. A side the backend didn't report adds nothing to the
    /// tokens. A missing cost is counted as unknown, never as $0.
    pub fn add(&mut self, input: Option<u64>, output: Option<u64>, cost_micros: Option<u64>) {
        self.input_reported_turns = Some(self.input_reported_turns.unwrap_or(self.turns) + u64::from(input.is_some()));
        self.output_reported_turns = Some(self.output_reported_turns.unwrap_or(self.turns) + u64::from(output.is_some()));
        self.input = self.input.saturating_add(input.unwrap_or(0));
        self.output = self.output.saturating_add(output.unwrap_or(0));
        match cost_micros {
            Some(cost) => self.cost_micros = self.cost_micros.saturating_add(cost),
            None => self.unknown_cost_turns = self.unknown_cost_turns.saturating_add(1),
        }
        self.turns += 1;
    }

    /// Count one turn whose cost is an estimate rather than a reported figure.
    pub fn add_estimate(&mut self, input: Option<u64>, output: Option<u64>, estimated_micros: u64) {
        self.input_reported_turns = Some(self.input_reported_turns.unwrap_or(self.turns) + u64::from(input.is_some()));
        self.output_reported_turns = Some(self.output_reported_turns.unwrap_or(self.turns) + u64::from(output.is_some()));
        self.input = self.input.saturating_add(input.unwrap_or(0));
        self.output = self.output.saturating_add(output.unwrap_or(0));
        self.estimated_cost_micros = self.estimated_cost_micros.saturating_add(estimated_micros);
        self.turns += 1;
    }

    /// Count one turn from a reply. An estimated cost lands in `estimated_cost_micros`.
    pub fn add_turn(&mut self, input: Option<u64>, output: Option<u64>, cost_micros: Option<u64>, estimated: bool) {
        match cost_micros {
            Some(cost) if estimated => self.add_estimate(input, output, cost),
            _ => self.add(input, output, cost_micros),
        }
    }
}

#[cfg(test)]
mod token_totals_tests {
    use super::TokenTotals;

    #[test]
    fn token_totals_distinguish_missing_sides_from_zero() {
        let mut use_ = TokenTotals::default();
        use_.add(None, Some(4), None);
        assert_eq!(use_.input_reported_turns, Some(0));
        assert_eq!(use_.output_reported_turns, Some(1));
        use_.add(Some(0), None, None);
        assert_eq!(use_.input_reported_turns, Some(1));
        assert_eq!(use_.output_reported_turns, Some(1));
    }

    #[test]
    fn unknown_cost_is_counted_not_zeroed() {
        let mut totals = TokenTotals::default();
        totals.add(Some(10), Some(2), Some(500));
        totals.add(Some(10), Some(2), None);
        totals.add_estimate(None, None, 7_000);
        assert_eq!(totals.cost_micros, 500, "reported cost is only what the provider reported");
        assert_eq!(totals.unknown_cost_turns, 1, "a turn without a cost is unknown");
        assert_eq!(totals.estimated_cost_micros, 7_000, "estimates stay separate from reported cost");
        assert_eq!(totals.turns, 3);
        let loaded: TokenTotals = serde_json::from_str(r#"{"input":1,"output":2,"turns":1}"#).unwrap();
        assert_eq!((loaded.unknown_cost_turns, loaded.estimated_cost_micros), (0, 0), "old saved totals still load");
    }
}

/// Saved visual identity; has no effect on model behavior.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentAppearance {
    pub seed: String,
    pub color: String,
}

/// A participant that was removed from a room, remembered so remaining agents
/// know they left and do not keep `@mention`ing them.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormerParticipant {
    pub id: ParticipantId,
    pub display_name: String,
    pub mention: String,
}

#[cfg(test)]
mod turn_setting_update_tests {
    use super::*;

    fn agent_config() -> ParticipantConfig {
        ParticipantConfig {
            id: ParticipantId::new("a"),
            display_name: "Alpha".into(),
            backend: Backend::Agent { tool: AgentTool::Codex, model: Some("gpt-5.4".into()) },
            persona: "helpful".into(),
            access: Access::Ask,
            can_read_images: false,
            effort: Some("low".into()),
            speed: Some(Speed::Standard),
            appearance: None,
            media: None,
            voice: None,
        }
    }

    #[test]
    fn turn_setting_update_allows_only_non_permission_turn_fields() {
        let base = agent_config();

        let mut next = base.clone();
        next.display_name = "Alpha 2".into();
        next.effort = Some("high".into());
        next.speed = Some(Speed::Fast);
        next.backend = Backend::Agent { tool: AgentTool::Codex, model: Some("gpt-5.4-mini".into()) };
        assert!(base.is_turn_setting_update(&next));

        let mut access_changed = base.clone();
        access_changed.access = Access::Read;
        assert!(!base.is_turn_setting_update(&access_changed));

        let mut tool_changed = base.clone();
        tool_changed.backend = Backend::Agent { tool: AgentTool::ClaudeCode, model: Some("gpt-5.4".into()) };
        assert!(!base.is_turn_setting_update(&tool_changed));

        let mut persona_changed = base.clone();
        persona_changed.persona = "strict".into();
        assert!(!base.is_turn_setting_update(&persona_changed));

        let mut api_base = base.clone();
        api_base.backend = Backend::OpenAiCompatible {
            base_url: "https://api.example.com/v1".into(),
            model: "m1".into(),
            api_key_env: Some("KEY_A".into()),
        };
        let mut api_model = api_base.clone();
        api_model.backend = Backend::OpenAiCompatible {
            base_url: "https://api.example.com/v1".into(),
            model: "m2".into(),
            api_key_env: Some("KEY_A".into()),
        };
        assert!(api_base.is_turn_setting_update(&api_model));

        let mut api_url = api_base.clone();
        api_url.backend = Backend::OpenAiCompatible {
            base_url: "https://other.example.com/v1".into(),
            model: "m1".into(),
            api_key_env: Some("KEY_A".into()),
        };
        assert!(!api_base.is_turn_setting_update(&api_url));
    }
}
