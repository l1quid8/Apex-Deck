use apex_core::{
    Approver, Backend, ContextUse, CutOff, DeltaSink, NoApprover, Participant, ParticipantConfig, ParticipantError, Progress,
    ProgressSink, Reply, Role, TurnRequest,
};
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{json, Value};

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::api_tools::{self, ToolBox, ToolCall};
use crate::Utf8Chunks;

pub mod shared;

/// Most times one reply may go back to its tools before it is stopped. This
/// is the backstop for a reply that keeps doing new things without finishing;
/// a reply that repeats itself is caught much sooner by `StuckRounds`. At 100
/// it cut off long but healthy work: a large refactor or a review reads and
/// edits more files than that.
const TOOL_ROUNDS_MAX: usize = 300;
/// How many times in a row the same rounds must repeat before a reply is
/// judged stuck. High enough that checking on a job a few times is not a loop.
const STUCK_REPEATS: usize = 6;
/// Longest repeating pattern looked for: A A A, A B A B, or A B C A B C.
const STUCK_PERIOD_MAX: usize = 3;

/// Notices a reply that keeps making the same tool calls and getting the same
/// results. Each round is reduced to one number from its calls (name and
/// arguments) and what they returned; the reply is stuck when the latest
/// rounds are one pattern of up to `STUCK_PERIOD_MAX` rounds repeated
/// `STUCK_REPEATS` times. A changed argument or a changed result is progress
/// and starts the count again, so this never fires on work that moves.
#[derive(Default)]
pub(crate) struct StuckRounds {
    recent: VecDeque<u64>,
}

impl StuckRounds {
    /// One call and its result, folded into the round's number.
    pub(crate) fn fold(round: &mut std::collections::hash_map::DefaultHasher, call: &ToolCall, result: &api_tools::ToolReply) {
        use std::hash::Hash;
        call.name.hash(round);
        call.arguments.trim().hash(round);
        result.text.hash(round);
        for image in &result.images {
            image.mime.hash(round);
            image.data.hash(round);
        }
    }

    /// Record a finished round. Returns how many times its pattern has now
    /// repeated when that reaches `STUCK_REPEATS`.
    pub(crate) fn push(&mut self, round: u64) -> Option<usize> {
        self.recent.push_back(round);
        while self.recent.len() > STUCK_REPEATS * STUCK_PERIOD_MAX {
            self.recent.pop_front();
        }
        let len = self.recent.len();
        (1..=STUCK_PERIOD_MAX).find_map(|period| {
            let span = period * STUCK_REPEATS;
            if len < span {
                return None;
            }
            let repeats = (len - span..len - period).all(|i| self.recent[i] == self.recent[i + period]);
            repeats.then_some(STUCK_REPEATS)
        })
    }
}
/// Recent replies whose thinking is kept for DeepSeek.
const REASONING_KEPT: usize = 32;
/// Most tool calls taken from one answer.
const TOOL_CALLS_MAX: usize = 64;
/// Most times one request to the model is trimmed and sent again.
const AUTO_COMPACT_TRIES_MAX: usize = 4;
/// Added to the instructions once anything has been trimmed. Not a message of
/// its own: some servers refuse two user messages in a row.
const TRIMMED_NOTE: &str = "[Auto-compact: earlier context was trimmed automatically to fit the model's context window.]";
/// How long a model that turned tools down goes without them. Long enough not
/// to re-ask on every reply, short enough that a proxy having a bad minute or
/// a corrected settings do-over gets another chance without reopening the chat.
const TOOLS_RETRY_AFTER: Duration = Duration::from_secs(600);

/// A participant backed by an HTTP API that speaks the OpenAI-style chat
/// completions format with server-sent event streaming. Direct OpenAI uses Responses.
///
/// In a chat it is given tools (`api_tools`): files, a shell, web pages and
/// the person's MCP servers, gated by its access level. Built with `new`
/// alone, as for summaries and ApexAgent's checks, it has none.
pub struct OpenAiCompatParticipant {
    config: ParticipantConfig,
    client: reqwest::Client,
    /// Where pictures and videos this bot makes are saved (`media.rs`).
    media_dir: Option<std::path::PathBuf>,
    attachment_roots: Vec<std::path::PathBuf>,
    /// How often a queued video is checked on.
    poll: std::time::Duration,
    tools: Option<Arc<ToolBox>>,
    /// Most tool rounds in one reply. `TOOL_ROUNDS_MAX` unless set.
    tool_rounds_max: usize,
    /// Until when the server's refusal of tools is honoured. Set for
    /// `TOOLS_RETRY_AFTER` after a refusal rather than forever, so one bad
    /// reply cannot leave the chat without a checklist for good. Changing this
    /// bot's settings builds a new participant, which clears it.
    tools_off_until: Mutex<Option<Instant>>,
    /// The thinking behind this bot's recent replies, by reply text.
    /// DeepSeek's own API refuses a request with tools unless the thinking
    /// of earlier replies is sent back with them.
    reasoning: Mutex<VecDeque<(String, String)>>,
}

impl OpenAiCompatParticipant {
    pub fn new(config: ParticipantConfig) -> Self {
        Self {
            config,
            client: reqwest::Client::new(),
            media_dir: None,
            attachment_roots: Vec::new(),
            poll: std::time::Duration::from_secs(5),
            tools: None,
            tool_rounds_max: TOOL_ROUNDS_MAX,
            tools_off_until: Mutex::new(None),
            reasoning: Mutex::new(VecDeque::new()),
        }
    }

    /// Lend the bot tools to work in the chat's folder with, as `context`
    /// describes it.
    pub fn with_tools(mut self, context: &crate::BuildContext) -> Self {
        let mut tools = ToolBox::new_with_bot(context, self.config.id.as_str());
        if self.config.has_deck_cli() {
            tools.deck = context.deck.clone();
            tools.bot_name = self.config.display_name.clone();
        }
        self.tools = Some(Arc::new(tools));
        self
    }

    /// The host-issued computer server as this turn's only tools.
    pub fn with_computer_tools_only(mut self, context: &crate::BuildContext) -> Self {
        let mut tools = ToolBox::new(context);
        tools.computer_only = true;
        self.tools = Some(Arc::new(tools));
        self
    }

    /// Read-only linked sub-thread lookup as this talk-only chat's only tool
    /// (zero file, shell, web, or MCP tools).
    pub fn with_linked_threads_only(mut self, context: &crate::BuildContext) -> Self {
        let mut tools = ToolBox::new_with_bot(context, self.config.id.as_str());
        tools.linked_threads_only = true;
        self.tools = Some(Arc::new(tools));
        self
    }

    /// Let the bot make pictures and videos when its model does, saving
    /// them in `dir`.
    pub fn with_media_dir(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.media_dir = dir;
        self
    }

    /// Configure host-authorized image input folders. Defaults to no local reads.
    pub fn with_attachment_roots(mut self, roots: Vec<std::path::PathBuf>) -> Self {
        self.attachment_roots = roots.into_iter().filter_map(|root| root.canonicalize().ok()).collect();
        self
    }

    /// Stop a reply after this many tool rounds instead of `TOOL_ROUNDS_MAX`.
    /// At least one round is always allowed.
    pub fn with_tool_rounds_max(mut self, rounds: usize) -> Self {
        self.tool_rounds_max = rounds.max(1);
        self
    }

    /// Check on queued videos this often. For tests.
    pub fn with_poll(mut self, poll: std::time::Duration) -> Self {
        self.poll = poll;
        self
    }
}

// Never send OpenAI's paid processing override to an arbitrary compatible server.
fn apply_speed(body: &mut Value, base_url: &str, speed: Option<apex_core::Speed>) {
    let Some(speed) = speed else { return };
    if is_direct_openai(base_url) {
        body["service_tier"] = json!(crate::presets::codex_service_tier(speed));
    }
}

pub(crate) fn is_direct_openai(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url.trim()) else { return false };
    url.scheme() == "https" && url.host_str() == Some("api.openai.com")
        && url.port_or_known_default() == Some(443) && url.path().trim_end_matches('/') == "/v1"
        && url.query().is_none() && url.fragment().is_none()
        && url.username().is_empty() && url.password().is_none()
}

/// Translate only the official OpenAI endpoint; compatible providers keep Chat Completions.
fn wire_body(base_url: &str, body: Value) -> Result<Value, ParticipantError> {
    if is_direct_openai(base_url) {
        crate::responses::request(&body).map_err(|e| ParticipantError::Failed(e.into()))
    } else {
        Ok(body)
    }
}

/// The JSON body for one turn.
pub(crate) fn request_body(model: &str, effort: Option<&str>, request: &TurnRequest, roots: &[std::path::PathBuf]) -> Result<Value, ParticipantError> {
    let loaded = crate::attachments::for_request(request, roots)?;
    let turns = loaded.with_note(&request.turns);
    let images = &loaded.images;
    let mut messages = vec![json!({ "role": "system", "content": request.system_with_notes() })];
    for (index, turn) in turns.iter().enumerate() {
        let role = match turn.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        let attached = crate::attachments::paths(&turn.content);
        let current: Vec<_> = images.iter().filter(|image| turn.role == Role::User && attached.contains(&image.path)
            && !turns[index + 1..].iter().any(|later| later.role == Role::User && crate::attachments::paths(&later.content).contains(&image.path))).collect();
        let content = if current.is_empty() { json!(turn.content) } else {
            let mut parts = vec![json!({ "type": "text", "text": turn.content })];
            parts.extend(current.iter().map(|image| json!({ "type": "image_url", "image_url": { "url": image.url() } })));
            json!(parts)
        };
        messages.push(json!({ "role": role, "content": content }));
    }
    // Without include_usage, OpenAI and some others send no token counts
    // when streaming. Servers that send them anyway ignore it.
    let mut body = json!({ "model": model, "messages": messages, "stream": true, "stream_options": { "include_usage": true } });
    // Only sent when set, because servers that do not know the field may
    // reject the request.
    if let Some(effort) = effort.map(str::trim).filter(|e| !e.is_empty()) {
        body["reasoning_effort"] = json!(effort);
    }
    Ok(body)
}

/// What one line of the event stream contributed.
#[derive(Debug, PartialEq)]
pub(crate) enum SseLine {
    Text(String),
    /// A piece of the model's thinking, which isn't part of the reply.
    Reasoning(String),
    Refusal(String),
    /// A piece of a tool call. The first piece of each call has its id and
    /// name; the arguments arrive in pieces after it.
    Tool { index: Option<usize>, id: Option<String>, name: Option<String>, arguments: String, extra: Option<String> },
    Error(String),
    Usage { input: Option<u64>, output: Option<u64>, cached: Option<u64>, cost_usd: Option<f64> },
    Context(ContextUse),
    /// The answer ended before the model had finished.
    CutOff(CutOff),
    Done,
    Ignored,
}

pub(crate) fn parse_sse_line(line: &str) -> Vec<SseLine> {
    let Some(data) = line.trim_end_matches('\r').strip_prefix("data:") else {
        return vec![SseLine::Ignored];
    };
    let data = data.trim();
    if data == "[DONE]" {
        return vec![SseLine::Done];
    }
    let Ok(value) = serde_json::from_str::<Value>(data) else {
        return vec![SseLine::Ignored];
    };

    if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
        let message = error["message"].as_str().or_else(|| error.as_str())
            .unwrap_or("provider reported an error in its response stream");
        return vec![SseLine::Error(message.to_owned())];
    }
    let mut out = Vec::new();
    let delta = &value["choices"][0]["delta"];
    // DeepSeek and vLLM call it reasoning_content; OpenRouter and Ollama, reasoning.
    for key in ["reasoning_content", "reasoning"] {
        if let Some(text) = delta[key].as_str().filter(|t| !t.is_empty()) {
            out.push(SseLine::Reasoning(text.to_string()));
        }
    }
    if let Some(text) = delta["content"].as_str() {
        if !text.is_empty() {
            out.push(SseLine::Text(text.to_string()));
        }
    }
    if let Some(text) = delta["refusal"].as_str().filter(|t| !t.is_empty()) {
        out.push(SseLine::Refusal(text.to_string()));
    }
    for call in delta["tool_calls"].as_array().into_iter().flatten() {
        out.push(SseLine::Tool {
            index: call["index"].as_u64().map(|i| i as usize),
            extra: call.get("extra_content").filter(|v| !v.is_null()).map(Value::to_string),
            id: call["id"].as_str().filter(|i| !i.is_empty()).map(str::to_string),
            name: call["function"]["name"].as_str().filter(|n| !n.is_empty()).map(str::to_string),
            arguments: match &call["function"]["arguments"] {
                Value::String(text) => text.clone(),
                // Some servers send the arguments whole, as an object.
                Value::Null => String::new(),
                other => other.to_string(),
            },
        });
    }
    match value["choices"][0]["finish_reason"].as_str() {
        Some("length") => out.push(SseLine::CutOff(CutOff::Length)),
        Some("content_filter") => out.push(SseLine::CutOff(CutOff::ContentFilter)),
        _ => {}
    }
    if let Ok(context) = serde_json::from_value::<ContextUse>(value["usage"]["context"].clone()) {
        if context.window_tokens > 0 { out.push(SseLine::Context(context)); }
    }
    if value["usage"].is_object() {
        let usage = &value["usage"];
        out.push(SseLine::Usage {
            input: usage["prompt_tokens"].as_u64(),
            output: usage["completion_tokens"].as_u64(),
            cached: usage["prompt_tokens_details"]["cached_tokens"].as_u64(),
            // Venice puts the cost beside the usage, OpenRouter inside it.
            cost_usd: value["cost"]["usd"].as_f64().or_else(|| usage["cost"].as_f64()).filter(|c| c.is_finite() && *c >= 0.0),
        });
    }
    if out.is_empty() {
        out.push(SseLine::Ignored);
    }
    out
}

/// What a turn cost in millionths of a dollar: the server's own figure when
/// it gives one, otherwise worked out from the model's listed prices.
pub fn cost_micros(
    reported_usd: Option<f64>,
    model: Option<&crate::ApiModel>,
    input: Option<u64>,
    cached: Option<u64>,
    output: Option<u64>,
) -> Option<u64> {
    if let Some(usd) = reported_usd {
        return Some((usd * 1_000_000.0).round() as u64);
    }
    let model = model?;
    let (price_in, price_out) = (model.price_in?, model.price_out?);
    let input = input? as f64;
    let cached = (cached.unwrap_or(0) as f64).min(input);
    // Prices are per million tokens, so tokens × price is millionths of a dollar.
    let micros = (input - cached) * price_in
        + cached * model.price_cached_in.unwrap_or(price_in)
        + output.unwrap_or(0) as f64 * price_out;
    Some(micros.round() as u64)
}

/// What to tell someone whose bot has no key under `name`.
/// Why there is no key under `name` for `address`.
fn no_key_for(name: &str, address: &str) -> String {
    if crate::keys::lookup_for(name, address).is_none() && crate::keys::present(name) {
        return format!("the key saved as {name} is for something else, so it isn't sent to {address}. Open this agent's settings and paste this provider's own key.");
    }
    no_key(name)
}

pub(crate) fn no_key(name: &str) -> String {
    format!("no API key is saved for {name}. Open this agent's settings and paste your key into API key, or add it in Settings → Providers → API keys.")
}

/// The models an OpenAI-compatible server offers, sorted by id, with what
/// it says about each. Used to fill the model picker.
pub async fn list_models(base_url: &str, api_key_env: Option<&str>) -> Result<Vec<crate::ApiModel>, String> {
    crate::api_info::models(base_url, api_key_env).await
}

#[async_trait]
impl Participant for OpenAiCompatParticipant {
    fn config(&self) -> &ParticipantConfig {
        &self.config
    }

    /// A picture or video model costs money with every message, so it
    /// answers only when named.
    fn named_only(&self) -> bool {
        let Backend::OpenAiCompatible { base_url, model, api_key_env } = &self.config.backend else { return false };
        crate::api_info::cached_kind(base_url, api_key_env.as_deref(), model).is_some_and(|kind| kind != crate::ModelKind::Text)
    }

    async fn respond(
        &self,
        request: TurnRequest,
        on_delta: DeltaSink<'_>,
    ) -> Result<Reply, ParticipantError> {
        self.respond_with_progress(request, &|update| {
            if let Progress::Text(text) = update {
                on_delta(text);
            }
        })
        .await
    }

    /// With nobody to ask, a picture or video is never paid for.
    async fn respond_with_progress(
        &self,
        request: TurnRequest,
        on_progress: ProgressSink<'_>,
    ) -> Result<Reply, ParticipantError> {
        self.respond_with_approvals(request, on_progress, &NoApprover).await
    }

    async fn respond_with_approvals(
        &self,
        request: TurnRequest,
        on_progress: ProgressSink<'_>,
        approver: &dyn Approver,
    ) -> Result<Reply, ParticipantError> {
        let Backend::OpenAiCompatible { base_url, model, api_key_env } = &self.config.backend else {
            return Err(ParticipantError::NotConfigured("backend is not an HTTP API".into()));
        };
        let signed = approver.print_scope().is_some();

        // An image or video model makes a file instead of chatting. Only
        // Venice lists those, so other providers skip the lookup.
        if crate::api_info::is_venice(base_url) {
            if let Some(info) = crate::api_info::model(base_url, api_key_env.as_deref(), model).await.filter(|m| m.kind != crate::ModelKind::Text) {
                if approver.read_only_review() {
                    return Err(ParticipantError::NotConfigured("Choose a text model for code review.".into()));
                }
                if signed {
                    return Err(ParticipantError::NotConfigured("Signed print grants require a text model.".into()));
                }
                let dir = self.media_dir.as_deref().ok_or_else(|| ParticipantError::NotConfigured("this thread has no folder to save pictures and videos in".into()))?;
                let key = match api_key_env.as_deref().filter(|n| !n.is_empty()) {
                    Some(name) => Some(crate::keys::lookup_for(name, base_url).ok_or_else(|| ParticipantError::NotConfigured(no_key_for(name, base_url)))?),
                    None => None,
                };
                let job = crate::media::Job { client: &self.client, base_url, key, model: &info, settings: self.config.media.as_ref(), dir, attachment_roots: &self.attachment_roots, poll: self.poll, approver, bot: &self.config };
                return job.run(&request, on_progress).await;
            }
        }

        let key = match api_key_env.as_deref().filter(|n| !n.is_empty()) {
            Some(name) => Some(crate::keys::lookup_for(name, base_url).ok_or_else(|| ParticipantError::NotConfigured(no_key_for(name, base_url)))?),
            None => None,
        };
        let url = format!("{}/{}", base_url.trim().trim_end_matches('/'), if is_direct_openai(base_url) { "responses" } else { "chat/completions" });
        let effort = request.effort_override.as_deref().or(self.config.effort.as_deref());
        let latest_upload = if request.unseen.is_empty() {
            request.turns.iter().rev().find(|t| t.role == Role::User).map(|t| t.content.as_str())
        } else {
            request.unseen.iter().rev().find(|m| m.speaker == apex_core::Speaker::Human).map(|m| m.text.as_str())
        }.is_some_and(|text| !crate::attachments::paths(text).is_empty());
        let roots = if signed { &[][..] } else { &self.attachment_roots };
        let mut base = request_body(model, effort, &request, roots)?;
        apply_speed(&mut base, base_url, self.config.speed);
        let mut messages: Vec<Value> = base["messages"].as_array().cloned().unwrap_or_default();
        let system = request.system_with_notes().into_owned();
        // Never trimmed: what this reply is answering.
        let mut asked = messages_being_answered(&messages);

        // Tools in a chat turn, unless the model can't take them or this is
        // only the question about what the person will ask next.
        let next_steps = !signed && request.turns.last().is_some_and(|t| t.role == Role::User && apex_core::next_steps::is_ask(&t.content));
        let mut turn = match &self.tools {
            Some(tools) if !next_steps && tools_allowed(self.tools_off_until.lock().unwrap().to_owned(), Instant::now()) && crate::api_info::cached_tools(base_url, api_key_env.as_deref(), model) != Some(false) => {
                let access = request.access.unwrap_or(self.config.access);
                let turn = api_tools::Turn::new(tools, access, request.plan, self.config.access, approver, on_progress)
                    .with_computer(request.computer.as_ref()).with_cwd(request.cwd);
                // Screenshots unless the model list says this model takes no
                // pictures, the same rule as an attached image. A server
                // that says nothing gets tried; if it refuses, the picture
                // becomes a note and screenshots stay off for this reply.
                let supports_images = turn.has_computer_server() && crate::api_info::model(base_url, api_key_env.as_deref(), model)
                    .await.is_none_or(|m| m.image_input != Some(false));
                Some(turn.with_can_read_images(supports_images))
            }
            _ if signed => return Err(ParticipantError::NotConfigured(format!(
                "Signed print grants require tool calling, which is unavailable for {model}."
            ))),
            _ => None,
        };
        // Deck's command line, only while the shell is live at Full: checked
        // each round, so leaving Plan mode adds it. Never part of `system`,
        // so a server that later refuses tools gets the plain prompt with
        // NO_TOOLS.
        let (delegation_turn, command_turn) = (request.delegation_turn.clone(), request.command_turn.clone());
        let tool_prompt = |turn: &api_tools::Turn<'_>| {
            let cli = turn.deck_cli()
                .map(|deck| crate::phone_env::api_hints(delegation_turn.as_deref(), command_turn.as_deref(), false, deck, &self.config))
                .unwrap_or_default();
            format!("{system}{cli}{}", turn.instructions())
        };
        let deepseek = is_deepseek(base_url);
        match &turn {
            Some(turn) => {
                messages[0]["content"] = json!(tool_prompt(turn));
                if deepseek && !approver.stop_on_approval() {
                    self.restore_reasoning(&mut messages);
                }
            }
            None if self.tools.is_some() && !next_steps => messages[0]["content"] = json!(format!("{system}{}", api_tools::NO_TOOLS)),
            None => {}
        }

        let mut info: Option<tokio::task::JoinHandle<Option<crate::ApiModel>>> = None;
        let mut reply = Reply::default();
        let mut thinking = String::new();
        let mut thinking_off = false;
        // Thinking goes back with the tool calls it led to, unless the
        // server turns that down.
        let mut echo_thinking = true;
        // Set once the server has said it takes no pictures: this reply goes
        // on without them, and is never asked a second time.
        let mut images_off = false;
        let mut trimmed = false;
        let mut rounds: Vec<Usage> = Vec::new();
        let mut last_context_reported = false;
        let mut stopped_early = false;
        let mut stuck = StuckRounds::default();
        let mut stuck_after: Option<usize> = None;
        let mut failure: Option<ParticipantError> = None;
        // Sticky for this request's entire history, including failed calls and
        // retries that remove tools or reasoning from subsequent requests.
        let mut computer_content = messages_have_computer_content(&messages);
        // Indices refer only to images produced by tools in this request.
        // Human attachment parts never enter this queue.
        let mut computer_images: VecDeque<(usize, usize)> = VecDeque::new();
        'rounds: for round in 0.. {
            // A failure after tools have run keeps what the reply did so far.
            macro_rules! fail {
                ($error:expr) => {{
                    let error = $error;
                    if round == 0 {
                        return Err(error);
                    }
                    failure = Some(error);
                    break 'rounds;
                }};
            }
            if round == self.tool_rounds_max {
                stopped_early = true;
                break;
            }
            let mut auto_compact_tries = 0usize;
            let response = loop {
                if let Some(turn) = &turn {
                    messages[0]["content"] = json!(tool_prompt(turn));
                }
                computer_content |= messages_have_computer_content(&messages);
                let mut body = base.clone();
                body["messages"] = json!(messages);
                if trimmed {
                    let instructions = body["messages"][0]["content"].as_str().unwrap_or_default();
                    body["messages"][0]["content"] = json!(format!("{instructions}\n\n{TRIMMED_NOTE}"));
                }
                if let Some(turn) = &turn {
                    let defs = turn.definitions();
                    if !defs.is_empty() {
                        body["tools"] = json!(defs);
                        body["tool_choice"] = json!("auto");
                    }
                }
                if thinking_off {
                    body["thinking"] = json!({"type": "disabled"});
                }
                let body = match wire_body(base_url, body) {
                    Ok(body) => body,
                    Err(error) => fail!(error),
                };
                let mut call = self.client.post(&url).json(&body);
                if let Some(key) = &key {
                    call = call.bearer_auth(key);
                }
                let response = match call.send().await {
                    Ok(response) => response,
                    Err(e) => fail!(ParticipantError::Failed(format!("request to {url} failed: {e}"))),
                };
                let status = response.status();
                if status.is_success() {
                    break response;
                }
                let text = response.text().await.unwrap_or_default();
                let lower = text.to_ascii_lowercase();
                // DeepSeek wants the thinking of every earlier reply back;
                // when that isn't to hand, the turn goes on without thinking.
                if deepseek && turn.is_some() && !thinking_off && lower.contains("reasoning_content") {
                    thinking_off = true;
                    strip_reasoning(&mut messages);
                    continue;
                }
                // Another server that doesn't take thinking sent back.
                if !deepseek && echo_thinking && lower.contains("reasoning") && messages.iter().any(|m| m.get("reasoning_content").is_some()) {
                    echo_thinking = false;
                    strip_reasoning(&mut messages);
                    continue;
                }
                // A model that doesn't take tools: answer without them,
                // and say so, so it doesn't pretend. Only a reply that names
                // tools as unsupported lands here; any other 400 fails the
                // turn with its own message below.
                if turn.is_some() && (signed || round == 0) && matches!(status.as_u16(), 400 | 404 | 422 | 501) && refuses_tools(&lower) {
                    let now = Instant::now();
                    let off = cooldown_after_error(*self.tools_off_until.lock().unwrap(), status.as_u16(), &lower, now);
                    *self.tools_off_until.lock().unwrap() = off;
                    if signed {
                        if let Some(turn) = turn.as_mut() { turn.finish().await; }
                        return Err(ParticipantError::NotConfigured(format!(
                            "Signed print grants require tool calling, which {model} rejected."
                        )));
                    }
                    eprintln!("{}", tools_refused_diagnostic(model, &text, computer_content));
                    turn = None;
                    strip_reasoning(&mut messages);
                    messages[0]["content"] = json!(format!("{system}{}", api_tools::NO_TOOLS));
                    continue;
                }
                // A text-only server sent a picture, often one another agent
                // posted: ask once more with a note where each picture was.
                // Only a reply that names pictures as unsupported lands here.
                if !latest_upload && !images_off && matches!(status.as_u16(), 400 | 404 | 415 | 422 | 501) && refuses_images(&lower) && drop_images(&mut messages) {
                    images_off = true;
                    computer_images.clear();
                    turn = turn.map(|turn| turn.with_can_read_images(false));
                    continue;
                }
                if request.auto_compact
                    && auto_compact_tries < AUTO_COMPACT_TRIES_MAX
                    && matches!(status.as_u16(), 400 | 413 | 422)
                    && apex_core::auto_compact::is_context_overflow(&lower)
                    && compact_messages_for_context(&mut messages, &mut asked, &mut computer_images)
                {
                    auto_compact_tries += 1;
                    trimmed = true;
                    on_progress(Progress::Activity("Context limit reached — trimming older context and retrying…"));
                    continue;
                }
                let snippet = provider_text(&text, 300, computer_content);
                let hint = match status.as_u16() {
                    401 | 403 if key.is_none() => " This server wants an API key. Open this agent's settings and paste one into API key.",
                    401 | 403 => " The saved API key was refused. Open this agent's settings and paste a new one into API key.",
                    _ => "",
                };
                fail!(ParticipantError::Failed(format!("{url} returned {status}: {snippet}{hint}")));
            };

            // The model's context size and prices, looked up while the reply
            // streams. The list is cached, so this rarely costs a request.
            if info.is_none() {
                info = Some(tokio::spawn({
                    let (base_url, key, model) = (base_url.clone(), api_key_env.clone(), model.clone());
                    async move { crate::api_info::model(&base_url, key.as_deref(), &model).await }
                }));
            }

            // Later rounds continue the same reply: keep their text apart.
            let gap = !reply.text.is_empty() && !reply.text.ends_with("\n\n");
            let mut separated = !gap;
            let mut on_text = |text: &str| {
                if !separated {
                    separated = true;
                    let joint = if reply.text.ends_with('\n') { "\n" } else { "\n\n" };
                    on_progress(Progress::Text(joint));
                    reply.text.push_str(joint);
                }
                on_progress(Progress::Text(text));
                reply.text.push_str(text);
            };
            let streamed = match read_stream(response, &url, &mut on_text, &mut computer_content).await {
                Ok(streamed) => streamed,
                Err(error) => fail!(error),
            };
            last_context_reported = streamed.context.is_some();
            if let Some(context) = streamed.context { on_progress(Progress::Context(context)); }
            rounds.push(streamed.usage);
            thinking.push_str(&streamed.reasoning);
            let run_calls = finish_round(&mut reply, &streamed);
            let Some(turn) = turn.as_mut().filter(|_| run_calls) else { break };

            let mut said = json!({
                "role": "assistant",
                "content": streamed.text,
                "tool_calls": streamed.calls.iter().map(|c| {
                    let mut call = json!({
                        "id": c.id,
                        "type": "function",
                        "function": {"name": c.name, "arguments": if c.arguments.trim().is_empty() { "{}" } else { c.arguments.as_str() }}
                    });
                    if let Some(extra) = c.extra.as_deref().and_then(|e| serde_json::from_str::<Value>(e).ok()) {
                        call["extra_content"] = extra;
                    }
                    call
                }).collect::<Vec<_>>()
            });
            if !streamed.refusal.is_empty() {
                said["refusal"] = json!(streamed.refusal);
            }
            if !streamed.reasoning.is_empty() && !thinking_off && echo_thinking {
                said["reasoning_content"] = json!(streamed.reasoning);
            }
            messages.push(said);
            let mut image_parts = Vec::new();
            let image_message = messages.len() + streamed.calls.len();
            let mut round_mark = std::collections::hash_map::DefaultHasher::new();
            for call in &streamed.calls {
                let result = turn.run(call).await;
                if approver.stopped() { break 'rounds; }
                StuckRounds::fold(&mut round_mark, call, &result);
                messages.push(json!({"role": "tool", "tool_call_id": call.id, "content": result.text}));
                if !result.images.is_empty() {
                    let snapshot = serde_json::from_str::<Value>(&call.arguments).ok()
                        .and_then(|args| args["arguments"]["snapshot"].as_str().map(str::to_string));
                    image_parts.push(json!({"type":"text", "text":format!("Computer image from tool call {}{}", call.id,
                        snapshot.map(|id| format!(", snapshot {id}")).unwrap_or_default())}));
                    for image in result.images {
                        if images_off {
                            image_parts.push(json!({"type":"text", "text":IMAGE_NOT_SENT}));
                            continue;
                        }
                        computer_images.push_back((image_message, image_parts.len()));
                        image_parts.push(json!({"type":"image_url", "image_url":{"url":format!("data:{};base64,{}",image.mime,image.data)}}));
                    }
                }
            }
            if !image_parts.is_empty() {
                messages.push(json!({"role":"user", "content":image_parts}));
            }
            while computer_images.len() > 2 {
                let (message, part) = computer_images.pop_front().unwrap();
                messages[message]["content"][part] = json!({"type":"text", "text":"[older computer image omitted]"});
            }
            // Checked after the results are in the history, so a continued
            // reply starts from a complete round.
            if let Some(repeats) = stuck.push(std::hash::Hasher::finish(&round_mark)) {
                stuck_after = Some(repeats);
                break;
            }
        }
        if let Some(turn) = turn.as_mut() {
            turn.finish().await;
        }
        if let Some(error) = failure {
            let note = format!("\n\n[The reply stopped early: {error}]");
            on_progress(Progress::Text(&note));
            reply.text.push_str(&note);
        }
        if stopped_early {
            let note = format!("\n\n[Stopped: this reply went back to its tools {} times. Say continue to keep going.]", self.tool_rounds_max);
            on_progress(Progress::Text(&note));
            reply.text.push_str(&note);
        }
        if let Some(repeats) = stuck_after {
            let note = format!("\n\n[Stopped: this reply made the same tool calls and got the same results {repeats} times in a row. Say what to try instead, or say continue to keep going.]");
            on_progress(Progress::Text(&note));
            reply.text.push_str(&note);
        }
        if deepseek && !approver.stop_on_approval() && !thinking.is_empty() && !thinking_off {
            // Keyed by the text the chat saves, which is what comes back.
            self.remember_reasoning(&reply.saved_text(), thinking);
        }

        let info = match info {
            Some(lookup) => lookup.await.ok().flatten(),
            None => None,
        };
        let sum = |pick: fn(&Usage) -> Option<u64>| -> Option<u64> {
            rounds.iter().filter_map(pick).reduce(|a, b| a.saturating_add(b))
        };
        reply.input_tokens = sum(|u| u.input);
        reply.output_tokens = sum(|u| u.output);
        reply.cached_input_tokens = sum(|u| u.cached);
        reply.cost_micros = rounds
            .iter()
            .filter_map(|u| cost_micros(u.cost_usd, info.as_ref(), u.input, u.cached, u.output))
            .reduce(|a, b| a.saturating_add(b));
        // Estimate only when the latest request did not report its own context.
        // The next request carries its input plus what came back.
        if !last_context_reported {
            if let (Some(window), Some(last)) = (info.as_ref().and_then(|m| m.context_tokens), rounds.last()) {
                if let Some(input) = last.input {
                    let used = input.saturating_add(last.output.unwrap_or(0));
                    on_progress(Progress::Context(ContextUse { estimated: true, used_tokens: used.min(window), window_tokens: window }));
                }
            }
        }
        // Gateway telemetry is an optional capability. Older/other APIs may not
        // implement it; never fail a completed reply because usage is unavailable.
        if let Some(provider) = gateway_provider(model) {
            let bucket = gateway_plan_model(base_url, api_key_env.as_deref(), model);
            let unknown = apex_core::PlanUsage { provider, windows:Vec::new(), partial:false, reset_credits:None };
            on_progress(Progress::RemotePlan { plan:&unknown, model:&bucket });
            let mut request = self.client.post(format!("{}/usage", base_url.trim_end_matches('/')))
                .timeout(Duration::from_secs(10)).json(&json!({"model":model}));
            if let Some(secret) = api_key_env.as_deref().and_then(|name| crate::keys::lookup_for(name, base_url)) { request = request.bearer_auth(secret); }
            if let Ok(response) = request.send().await {
                if response.status().is_success() {
                    if let Ok(value) = response.json::<Value>().await {
                        if value["object"] == "apex.gateway.usage" && value["model"] == *model {
                            let mut plan = serde_json::from_value::<apex_core::PlanUsage>(value["subscription"].clone()).ok()
                                .filter(|p|p.provider == provider && p.windows.iter().all(|w|w.used_percent<=100))
                                .unwrap_or(apex_core::PlanUsage { provider, windows:Vec::new(), partial:false, reset_credits:None });
                            plan.reset_credits = None;
                            on_progress(Progress::RemotePlan { plan:&plan, model:&bucket });
                        }
                    }
                }
            }
        }

        Ok(reply)
    }

    async fn cancel_active_turn(&self) -> Result<bool, String> {
        match &self.tools {
            Some(tools) => {
                let p = tools.processes.terminate_all().await?;
                let m = tools.mcp.terminate_all().await?;
                Ok(p || m)
            }
            None => Ok(false),
        }
    }
}

/// What one request used, as the server reported it.
#[derive(Debug, Default, Clone, Copy)]
struct Usage {
    input: Option<u64>,
    output: Option<u64>,
    cached: Option<u64>,
    cost_usd: Option<f64>,
}

/// One streamed answer: its text, its thinking and any tool calls.
#[derive(Debug, Default)]
struct Streamed {
    text: String,
    refusal: String,
    reasoning: String,
    calls: Vec<ToolCall>,
    context: Option<ContextUse>,
    usage: Usage,
    cut_off: Option<CutOff>,
}

/// Mark the reply with how this answer ended, and say whether to run its
/// tool calls. Those of a cut-off answer may be incomplete, so none are run.
fn finish_round(reply: &mut Reply, streamed: &Streamed) -> bool {
    reply.cut_off = streamed.cut_off;
    streamed.cut_off.is_none() && !streamed.calls.is_empty()
}

/// Read an event stream to its end, passing on the text as it arrives.
async fn read_stream(response: reqwest::Response, url: &str, on_text: &mut (dyn FnMut(&str) + Send), computer_content: &mut bool) -> Result<Streamed, ParticipantError> {
    let mut out = Streamed::default();
    let mut decoder = Utf8Chunks::default();
    let mut line = String::new();
    let mut stream = response.bytes_stream();
    let mut responses = (url.trim_end_matches('/').ends_with("/responses"))
        .then(crate::responses::Stream::default);
    let mut done = false;
    let mut handle = |line: &str, out: &mut Streamed, done: &mut bool, computer_content: &mut bool| -> Result<(), ParticipantError> {
        for item in parse_sse_line(line) {
            match item {
                SseLine::Text(text) => {
                    on_text(&text);
                    out.text.push_str(&text);
                }
                SseLine::Reasoning(text) => out.reasoning.push_str(&text),
                SseLine::Refusal(text) => {
                    on_text(&text);
                    out.refusal.push_str(&text);
                }
                SseLine::Tool { index, id, name, arguments, extra } => {
                    // Without an index, a new id starts a new call; anything
                    // else continues the last one.
                    let index = match index {
                        Some(i) => i,
                        None => match (&id, out.calls.last()) {
                            (Some(new), Some(last)) if !last.id.is_empty() && last.id != *new => out.calls.len(),
                            (_, Some(_)) => out.calls.len() - 1,
                            (_, None) => 0,
                        },
                    };
                    if index >= TOOL_CALLS_MAX {
                        return Err(ParticipantError::Failed(format!("stream from {url} sent more than {TOOL_CALLS_MAX} tool calls at once")));
                    }
                    while out.calls.len() <= index {
                        out.calls.push(ToolCall::default());
                    }
                    let call = &mut out.calls[index];
                    if extra.is_some() {
                        call.extra = extra;
                    }
                    if let Some(id) = id {
                        call.id = id;
                    }
                    if let Some(name) = name {
                        call.name = name;
                    }
                    call.arguments.push_str(&arguments);
                    // Incomplete JSON is normal while streaming any MCP tool.
                    // Only commit known computer content now; an error/end below
                    // treats still-malformed calls conservatively as private.
                    if serde_json::from_str::<Value>(&call.arguments).is_ok() {
                        *computer_content |= call.has_computer_content();
                    }
                }
                SseLine::Context(context) => out.context = Some(context),
                SseLine::CutOff(cut_off) => out.cut_off = Some(cut_off),
                SseLine::Usage { input, output, cached, cost_usd } => out.usage = Usage { input, output, cached, cost_usd },
                SseLine::Error(message) => {
                    *computer_content |= out.calls.iter().any(ToolCall::has_computer_content);
                    let message = provider_text(&message, usize::MAX, *computer_content);
                    return Err(ParticipantError::Failed(format!("stream from {url} failed: {message}")));
                }
                SseLine::Done => *done = true,
                SseLine::Ignored => {}
            }
        }
        Ok(())
    };
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| ParticipantError::Failed(format!("stream from {url} broke: {e}")))?;
        if let Some(translator) = responses.as_mut() {
            let frames = translator.push(&chunk);
            // Calls stay buffered until success, but provider failures may echo
            // their private arguments before any executable call is emitted.
            *computer_content |= translator.may_have_computer_content();
            let frames = frames.map_err(|e| ParticipantError::Failed(format!("stream from {url} failed: {e}")))?;
            for frame in frames {
                handle(&format!("data: {frame}"), &mut out, &mut done, computer_content)?;
            }
            if translator.done { break; }
            continue;
        }
        line.push_str(&decoder.push(&chunk));
        while let Some(end) = line.find('\n') {
            let complete: String = line.drain(..=end).collect();
            handle(complete.trim_end_matches('\n'), &mut out, &mut done, computer_content)?;
        }
        if done {
            break;
        }
    }
    if let Some(translator) = responses {
        translator.end().map_err(|e| ParticipantError::Failed(format!("stream from {url} failed: {e}")))?;
        done = true;
    }
    if !done {
        line.push_str(&decoder.finish());
        if !line.is_empty() {
            handle(&line, &mut out, &mut done, computer_content)?;
        }
    }
    *computer_content |= out.calls.iter().any(ToolCall::has_computer_content);
    // A call without a name can't be run; one without an id gets one, since
    // its result has to point back at it.
    out.calls.retain(|c| !c.name.is_empty());
    for (n, call) in out.calls.iter_mut().enumerate() {
        if call.id.is_empty() {
            call.id = format!("call_{n}");
        }
    }
    Ok(out)
}

/// Provider error bodies may quote the entire request, including tool input
/// and output. Decide before formatting anything destined for history/logs.
fn provider_text(text: &str, limit: usize, computer_content: bool) -> String {
    if computer_content { "[computer content hidden]".into() } else { text.chars().take(limit).collect() }
}

fn tools_refused_diagnostic(model: &str, text: &str, computer_content: bool) -> String {
    format!("[apex-deck] {model} turned tools down; answering without them until {:?} from now: {}", TOOLS_RETRY_AFTER, provider_text(text, 200, computer_content))
}

fn messages_have_computer_content(messages: &[Value]) -> bool {
    messages.iter().filter_map(|message| message["tool_calls"].as_array()).flatten().any(|call| {
        ToolCall { name: call["function"]["name"].as_str().unwrap_or("").into(),
            arguments: call["function"]["arguments"].as_str().unwrap_or("").into(), ..Default::default() }.has_computer_content()
    })
}

/// Whether an error says the model doesn't take tools at all, as opposed
/// to some other complaint that happens to mention them.
fn refuses_tools(lower: &str) -> bool {
    let about_tools = lower.contains("tool") || lower.contains("function call");
    let refusal = ["not support", "unsupported", "doesn't support", "not supported", "not available for this model", "not enabled for this model"];
    about_tools && refusal.iter().any(|r| lower.contains(r))
}

/// What stands in for a picture the server would not take.
const IMAGE_NOT_SENT: &str = "[A picture was attached here but not sent: this model's server does not accept images. Say that you could not see it.]";

/// Whether an error says the server takes no pictures at all, as opposed to
/// a complaint about one picture's size or format.
pub(crate) fn refuses_images(lower: &str) -> bool {
    // Wordings that can only mean a server with no eyes.
    const EXACT: [&str; 6] = [
        "requires starting ds4-server with --vision",
        "image_url is only supported by certain models",
        "unknown variant `image_url`",
        "unknown variant \"image_url\"",
        "unknown variant 'image_url'",
        "not a multimodal model",
    ];
    // Wordings that also open a limit: "images are not supported above
    // 20 MB", "does not support image formats other than png". These count
    // only when the statement stops there.
    const STATEMENTS: [&str; 12] = [
        "image input is not supported",
        "image inputs are not supported",
        "images are not supported",
        "vision is not supported",
        "not support image inputs",
        "not support image input",
        "not support images",
        "not support vision",
        "n't support image inputs",
        "n't support image input",
        "n't support images",
        "n't support vision",
    ];
    EXACT.iter().any(|r| lower.contains(r))
        || STATEMENTS.iter().any(|r| lower.match_indices(r).any(|(at, _)| statement_ends(&lower[at + r.len()..])))
}

/// Whether what follows a refusal leaves it a flat "no": nothing, closing
/// punctuation, "by/for this model", or llama.cpp's " - hint: ..." suffix.
/// A following word ("above", "larger", "on the free plan") makes it a limit.
fn statement_ends(rest: &str) -> bool {
    let rest = ["by", "for", "with", "on"].iter()
        .flat_map(|word| ["this model", "the model"].map(|model| format!(" {word} {model}")))
        .find_map(|tail| rest.strip_prefix(tail.as_str()))
        .unwrap_or(rest);
    let after = rest.trim_start();
    after.is_empty()
        || (after.len() == rest.len() && after.starts_with(['.', ';', '!', '"', '\'', '\\', '}', ')', ']']))
        || after.starts_with("- hint")
}

/// Swap every picture in the request for a note saying it was left out.
/// False when there was no picture to take out.
fn drop_images(messages: &mut [Value]) -> bool {
    let mut dropped = false;
    for part in messages.iter_mut().filter_map(|m| m["content"].as_array_mut()).flatten().filter(|p| p["type"] == "image_url") {
        *part = json!({"type":"text", "text":IMAGE_NOT_SENT});
        dropped = true;
    }
    dropped
}

/// What a failed reply leaves the cooldown at. A model that says outright it
/// has no tools waits out [`TOOLS_RETRY_AFTER`]. Anything else — a
/// context-length 400 that merely mentions functions, a schema complaint, a
/// server error — leaves the cooldown exactly as it was, whether that is
/// nothing or a refusal from a reply or two ago.
fn cooldown_after_error(was: Option<Instant>, status: u16, lower: &str, now: Instant) -> Option<Instant> {
    if matches!(status, 400 | 404 | 422 | 501) && refuses_tools(lower) {
        Some(now + TOOLS_RETRY_AFTER)
    } else {
        was
    }
}

/// Whether a refusal of tools still stands. The refusal is a cooldown, not a
/// verdict: once it runs out the next reply tries tools again.
fn tools_allowed(off_until: Option<Instant>, now: Instant) -> bool {
    match off_until {
        Some(until) => now >= until,
        None => true,
    }
}

/// DeepSeek's own API, the one that wants earlier thinking sent back.
fn is_deepseek(base_url: &str) -> bool {
    reqwest::Url::parse(base_url.trim()).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)).as_deref() == Some("api.deepseek.com")
}

/// Take the thinking out of every message, for a request without it.
fn strip_reasoning(messages: &mut [Value]) {
    for message in messages {
        if let Some(fields) = message.as_object_mut() {
            fields.remove("reasoning_content");
        }
    }
}

/// The positions of the messages a reply is answering: every user message
/// since the last reply, or the latest one when there are none.
fn messages_being_answered(messages: &[Value]) -> Vec<usize> {
    let since = messages.iter().rposition(|m| m["role"] == "assistant").map_or(0, |i| i + 1);
    let mut asked: Vec<usize> = (since..messages.len()).filter(|&i| messages[i]["role"] == "user").collect();
    if asked.is_empty() {
        asked.extend(messages.iter().rposition(|m| m["role"] == "user"));
    }
    asked
}

/// Shrink `messages` in-place after a context-window overflow error so an
/// OpenAI-compatible turn (including a mid-tool-loop round) can retry without
/// repeating completed tool calls. The messages at `asked` are never removed or
/// shortened. Each call does the first of these that changes anything:
///
/// 1. shorten the tool results of older tool steps;
/// 2. remove the oldest half of the earlier chat and of the older tool steps;
/// 3. shorten the tool results of the latest tool step.
///
/// Chat is removed as whole question-and-answer pairs, and a tool step as a
/// whole: the calls, their results and their screenshots. `asked` and `images`
/// (message and part of each tool screenshot) are moved to match.
fn compact_messages_for_context(messages: &mut Vec<Value>, asked: &mut [usize], images: &mut VecDeque<(usize, usize)>) -> bool {
    let latest_step = messages.iter().rposition(|m| m.get("tool_calls").is_some()).unwrap_or(messages.len());
    if shorten_tool_results(&mut messages[..latest_step]) {
        return true;
    }

    let mut chat = Vec::new();
    let mut steps = Vec::new();
    let mut at = usize::from(messages.first().is_some_and(|m| m["role"] == "system"));
    while at < messages.len() {
        if asked.contains(&at) {
            at += 1;
            continue;
        }
        let is = |i: usize, role: &str| !asked.contains(&i) && messages.get(i).is_some_and(|m| m["role"] == role);
        let mut end = at;
        if messages[at].get("tool_calls").is_some() {
            end += 1;
            while is(end, "tool") {
                end += 1;
            }
            // The step's screenshots follow its results.
            if is(end, "user") && messages[end]["content"].is_array() {
                end += 1;
            }
            if at != latest_step {
                steps.push(at..end);
            }
        } else {
            while is(end, "user") {
                end += 1;
            }
            while is(end, "assistant") && messages[end].get("tool_calls").is_none() {
                end += 1;
            }
            end = end.max(at + 1);
            chat.push(at..end);
        }
        at = end;
    }

    let oldest_half = |units: Vec<std::ops::Range<usize>>| {
        let count = (units.len() / 2).max(1);
        units.into_iter().take(count)
    };
    let dropped: Vec<_> = oldest_half(chat).chain(oldest_half(steps)).collect();
    if dropped.is_empty() {
        return shorten_tool_results(&mut messages[latest_step..]);
    }
    let gone = |i: usize| dropped.iter().any(|range| range.contains(&i));
    let moved = |i: usize| i - (0..i).filter(|&before| gone(before)).count();
    images.retain(|&(message, _)| !gone(message));
    for (message, _) in images.iter_mut() {
        *message = moved(*message);
    }
    for index in asked.iter_mut() {
        *index = moved(*index);
    }
    let mut index = 0;
    messages.retain(|_| {
        index += 1;
        !gone(index - 1)
    });
    true
}

/// Cut the middle out of each long tool result. False when none was long.
fn shorten_tool_results(messages: &mut [Value]) -> bool {
    const TOOL_KEEP_HEAD: usize = 800;
    const TOOL_KEEP_TAIL: usize = 200;
    const TRUNCATED: &str = "\n...[truncated automatically to fit context window]...\n";

    let mut changed = false;
    for msg in messages.iter_mut().filter(|m| m["role"] == "tool") {
        if let Some(text) = msg["content"].as_str() {
            let total = text.chars().count();
            if total > TOOL_KEEP_HEAD + TOOL_KEEP_TAIL + TRUNCATED.len() + 200 {
                let head: String = text.chars().take(TOOL_KEEP_HEAD).collect();
                let tail: String = text.chars().skip(total - TOOL_KEEP_TAIL).collect();
                msg["content"] = json!(format!("{head}{TRUNCATED}{tail}"));
                changed = true;
            }
        }
    }
    changed
}

impl OpenAiCompatParticipant {
    fn remember_reasoning(&self, reply: &str, thinking: String) {
        let mut kept = self.reasoning.lock().unwrap();
        kept.push_back((reply.trim().to_string(), thinking));
        while kept.len() > REASONING_KEPT {
            kept.pop_front();
        }
    }

    /// Put the thinking back on this bot's earlier replies. A reply from
    /// before the chat was opened has none to hand, and gets an empty one.
    fn restore_reasoning(&self, messages: &mut [Value]) {
        let kept = self.reasoning.lock().unwrap();
        for message in messages.iter_mut().filter(|m| m["role"] == "assistant") {
            let text = message["content"].as_str().unwrap_or("").trim().to_string();
            let thinking = kept.iter().rev().find(|(reply, _)| *reply == text).map(|(_, t)| t.clone()).unwrap_or_default();
            message["reasoning_content"] = json!(thinking);
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    // Real HTTP + stdio MCP boundaries. A missing image collection, wrong
    // protocol order, over-broad pruning or missing opt-in breaks these tests.
    #[cfg(unix)]
    async fn screenshot_roundtrip(can_read_images: bool, server: &str) -> (Vec<Value>, Vec<String>, String) {
        screenshot_roundtrip_with(Some(can_read_images), false, server).await
    }

    /// `vision` is what the model list says (None: nothing); `refuse` makes
    /// the server turn down any request carrying a picture, as a text-only
    /// local server does. A refusing run sends no uploaded picture, so the
    /// only pictures are screenshots.
    #[cfg(unix)]
    async fn screenshot_roundtrip_with(vision: Option<bool>, refuse: bool, server: &str) -> (Vec<Value>, Vec<String>, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let received = bodies.clone();
        let server_name = server.to_string();
        let http = tokio::spawn(async move {
            let mut round = 0;
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let header_end = loop {
                    let mut buffer = [0; 8192];
                    let n = socket.read(&mut buffer).await.unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buffer[..n]);
                    if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") { break end + 4; }
                };
                let headers = String::from_utf8_lossy(&bytes[..header_end]);
                let length: usize = headers.lines().find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("content-length").then(|| value.trim().parse().unwrap())
                }).unwrap_or(0);
                let models = headers.starts_with("GET ");
                while bytes.len() < header_end + length {
                    let mut buffer = [0; 8192];
                    let n = socket.read(&mut buffer).await.unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buffer[..n]);
                }
                if models {
                    let body = match vision {
                        Some(vision) => json!({"data":[{"id":"fixture-vision","model_spec":{"capabilities":{"supportsVision":vision}}}]}),
                        None => json!({"data":[{"id":"fixture-vision"}]}),
                    }.to_string();
                    socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
                    continue;
                }
                let request: Value = serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap();
                let has_image = request.to_string().contains("\"image_url\"");
                received.lock().unwrap().push(request);
                if refuse && has_image {
                    let body = r#"{"error":{"message":"vision is not supported by this model","type":"invalid_request_error"}}"#;
                    socket.write_all(format!("HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
                    continue;
                }
                let delta = if round < 3 {
                    let count = if round == 0 { 2 } else { 1 };
                    json!({"tool_calls": (0..count).map(|index| json!({"index":index,"id":format!("shot-{round}-{index}"),"type":"function","function":{
                        "name":"mcp_call","arguments":json!({"server":server_name,"tool":"get_screenshot","arguments":{"snapshot":format!("snapshot-{round}-{index}")}}).to_string()
                    }})).collect::<Vec<_>>()})
                } else { json!({"content":"done"}) };
                let body = format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices":[{"delta":delta}]}));
                socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
                round += 1;
                if round == 4 { break; }
            }
        });
        let script = r#"
count=0
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) result='{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}' ;;
    *'"tools/list"'*) result='{"tools":[{"name":"get_screenshot","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":true}}]}' ;;
    *'"tools/call"'*)
      count=$((count+1))
      case "$count" in
        1) data='AQ==' ;; 2) data='Ag==' ;; 3) data='Aw==' ;; *) data='BA==' ;;
      esac
      result='{"content":[{"type":"text","text":"SCREEN_SECRET"},{"type":"image","mimeType":"image/png","data":"'"$data"'"}]}' ;;
    *) continue ;;
  esac
  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;
        let config: ParticipantConfig = serde_json::from_value(json!({"id":"vision", "display_name":"Vision", "backend":{
            "kind":"open_ai_compatible", "base_url":format!("http://{address}/v1"),"model":"fixture-vision"
        }, "can_read_images":vision != Some(true)})).unwrap();
        let tools = ToolBox {
            mcp: api_tools::mcp_client::fixture_pool(vec![api_tools::mcp_client::ServerSpec { name:server.into(), transport:api_tools::mcp_client::Transport::Stdio{
                command:"sh".into(), args:vec!["-c".into(),script.into()],env:vec![]
            }}]),
            ..ToolBox::new(&crate::BuildContext::default())
        };
        let mut bot = OpenAiCompatParticipant::new(config);
        bot.tools = Some(Arc::new(tools));
        let path = std::env::temp_dir().join(format!("apex-tool-upload-{}-{}-{server}-{vision:?}-{refuse}.png",std::process::id(),address.port()));
        std::fs::write(&path,b"\x89PNG\r\n\x1a\nupload").unwrap();
        bot = bot.with_attachment_roots(vec![path.parent().unwrap().to_path_buf()]);
        let request = TurnRequest { computer: None, effort_override:None,access:None,system:"test".into(),turns:vec![apex_core::ViewTurn{
            role:Role::User,content:if refuse { "Look at the screen.".into() } else { format!("Attached image: {}",path.display()) }
        }],unseen:vec![],plan:false,cwd:None, ..Default::default() };
        let work = Mutex::new(Vec::new());
        let reply = bot.respond_with_progress(request,&|progress| if let Progress::Work(step)=progress {
            work.lock().unwrap().push(serde_json::to_string(step).unwrap());
        }).await.unwrap();
        http.await.unwrap();
        let _ = std::fs::remove_file(path);
        let bodies = bodies.lock().unwrap().clone();
        (bodies,work.into_inner().unwrap(),reply.text)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tool_message_stays_text_and_image_follows_as_user_message() {
        let (bodies,work,reply) = screenshot_roundtrip(true,"apex-computer").await;
        assert_eq!(reply,"done");
        let messages = bodies[1]["messages"].as_array().unwrap();
        assert_eq!(messages[3]["role"],"tool");
        assert!(messages[3]["content"].as_str().unwrap().contains("[image (image/png, 1 bytes) attached]"));
        assert!(!messages[3]["content"].as_str().unwrap().contains("not shown"));
        assert_eq!(messages[4]["role"],"tool");
        assert!(messages[4]["content"].as_str().unwrap().contains("[image (image/png, 1 bytes) attached]"));
        assert!(!messages[4]["content"].as_str().unwrap().contains("not shown"));
        assert_eq!(messages.len(),6,"tool round must add one image user message");
        assert_eq!(messages[5]["role"],"user");
        let images: Vec<_> = messages[5]["content"].as_array().unwrap().iter().filter_map(|p|p["image_url"]["url"].as_str()).collect();
        assert_eq!(images,["data:image/png;base64,AQ==","data:image/png;base64,Ag=="]);
        let attribution = messages[5]["content"].to_string();
        assert!(attribution.contains("shot-0-0") && attribution.contains("shot-0-1"));
        assert!(work.iter().all(|step| !step.contains("SCREEN_SECRET") && !step.contains("AQ==") && !step.contains("snapshot-")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_the_latest_two_tool_images_stay_in_the_request() {
        let (bodies,_,_) = screenshot_roundtrip(true,"apex-computer").await;
        let messages = bodies[3]["messages"].as_array().unwrap();
        let images: Vec<_> = messages.iter().filter_map(|m|m["content"].as_array()).flatten().filter_map(|p|p["image_url"]["url"].as_str()).collect();
        assert_eq!(images.len(),3,"one uploaded attachment plus the latest two computer images");
        assert_eq!(images[0],"data:image/png;base64,iVBORw0KGgp1cGxvYWQ=");
        assert_eq!(&images[1..],["data:image/png;base64,Aw==","data:image/png;base64,BA=="]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn all_tool_replies_come_before_the_image_message() {
        let (bodies,_,_) = screenshot_roundtrip(true,"apex-computer").await;
        for body in bodies.iter().skip(1) {
            let messages = body["messages"].as_array().unwrap();
            for (index, message) in messages.iter().enumerate().filter(|(_,m)|m["tool_calls"].is_array()) {
                for (offset,call) in message["tool_calls"].as_array().unwrap().iter().enumerate() {
                    assert_eq!(messages[index+offset+1]["role"],"tool","all replies precede image user message");
                    assert_eq!(messages[index+offset+1]["tool_call_id"],call["id"]);
                }
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bot_without_can_read_images_gets_no_image_and_the_notice() {
        let (bodies,_,_) = screenshot_roundtrip(false,"apex-computer").await;
        let messages = bodies[3]["messages"].as_array().unwrap();
        let tool_results: Vec<_> = messages.iter().filter(|m|m["role"]=="tool").collect();
        assert!(tool_results.iter().all(|m|m["content"].as_str().unwrap().contains("This model can't read screenshots and relies on accessibility text.")));
        assert!(!bodies[3].to_string().contains("SCREEN_SECRET"),"capture must be refused");
        let images = messages.iter().filter_map(|m|m["content"].as_array()).flatten().filter(|p|p["type"]=="image_url").count();
        assert_eq!(images,1,"only the ordinary uploaded attachment remains");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn model_list_that_says_nothing_still_gets_screenshots() {
        let (bodies,_,reply) = screenshot_roundtrip_with(None,false,"apex-computer").await;
        assert_eq!(reply,"done");
        let messages = bodies[1]["messages"].as_array().unwrap();
        let images: Vec<_> = messages[5]["content"].as_array().unwrap().iter().filter_map(|p|p["image_url"]["url"].as_str()).collect();
        assert_eq!(images,["data:image/png;base64,AQ==","data:image/png;base64,Ag=="]);
        assert!(messages.iter().filter(|m|m["role"]=="tool").all(|m|!m["content"].as_str().unwrap().contains("can't read screenshots")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn server_that_refuses_a_screenshot_falls_back_to_text_for_the_reply() {
        let (bodies,_,reply) = screenshot_roundtrip_with(None,true,"apex-computer").await;
        assert_eq!(reply,"done","a refused picture must not fail the reply");
        let last = bodies.last().unwrap();
        assert!(!last.to_string().contains("\"image_url\""),"no picture is sent again after the refusal");
        assert!(last.to_string().contains("not sent: this model's server does not accept images"),"the refused picture becomes a note");
        let tool_results: Vec<_> = last["messages"].as_array().unwrap().iter().filter(|m|m["role"]=="tool").collect();
        assert!(tool_results.last().unwrap()["content"].as_str().unwrap().contains("This model can't read screenshots"),
            "later screenshots in the reply are refused up front");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn images_from_other_servers_stay_text_stubs() {
        let (bodies,_,_) = screenshot_roundtrip(true,"weather").await;
        assert!(bodies[3].to_string().contains("[image (image/png, 3 bytes) not shown]"), "{}", bodies[3]);
        let messages = bodies[3]["messages"].as_array().unwrap();
        assert_eq!(messages.iter().filter_map(|m|m["content"].as_array()).flatten().filter(|p|p["type"]=="image_url").count(),1);
    }

    async fn fixture_stream(body: String) -> reqwest::Response {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            socket.read(&mut request).unwrap();
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        });
        reqwest::get(format!("http://{address}")).await.unwrap()
    }

    #[tokio::test]
    async fn direct_responses_stream_preserves_tools_and_reasoning_replay() {
        let output = json!([
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"Checking"},{"type":"refusal","refusal":"Cannot do another part"}]},
            {"type":"reasoning","id":"rs_test","summary":[],"encrypted_content":"opaque"},
            {"type":"function_call","id":"fc_test","call_id":"call_test","name":"read_file","arguments":"{\"path\":\"proof.txt\"}"}
        ]);
        let event = json!({"type":"response.completed","response":{"id":"resp_test","model":"gpt-6.1-sol","status":"completed","output":output,"usage":{"input_tokens":13,"output_tokens":7,"input_tokens_details":{"cached_tokens":4}}}});
        let response = fixture_stream(format!("data: {event}\n\n")).await;
        let streamed = read_stream(response, "https://api.openai.com/v1/responses", &mut |_| {}, &mut false).await.unwrap();
        assert_eq!(streamed.calls.len(), 1);
        assert_eq!(streamed.calls[0].name, "read_file");
        assert_eq!(streamed.calls[0].id, "call_test");
        assert_eq!(streamed.usage.input, Some(13));
        assert_eq!(streamed.usage.cached, Some(4));
        let extra: Value = serde_json::from_str(streamed.calls[0].extra.as_ref().unwrap()).unwrap();
        assert_eq!(extra["apex_responses"]["output"], output);
        let said = json!({"role":"assistant","content":streamed.text,"refusal":streamed.refusal,
            "tool_calls":[{"id":streamed.calls[0].id,"type":"function","function":{"name":streamed.calls[0].name,"arguments":streamed.calls[0].arguments},"extra_content":extra}]});
        let dir = std::env::temp_dir().join(format!("apex-direct-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let proof = format!("proof-{:?}", std::time::SystemTime::now());
        std::fs::write(dir.join("proof.txt"), &proof).unwrap();
        let tools = ToolBox::new(&crate::BuildContext { cwd: Some(dir.clone()), ..Default::default() });
        let progress = |_: Progress<'_>| {};
        let approver = NoApprover;
        let mut turn = api_tools::Turn::new(&tools, apex_core::Access::Read, false, apex_core::Access::Read, &approver, &progress);
        let result = turn.run(&streamed.calls[0]).await;
        turn.finish().await;
        std::fs::remove_dir_all(dir).unwrap();
        assert!(result.text.contains(&proof), "{}", result.text);
        let body = wire_body("https://api.openai.com/v1", json!({"model":"gpt-6.1-sol","reasoning_effort":"high","messages":[said,{"role":"tool","tool_call_id":"call_test","content":result.text}]})).unwrap();
        assert_eq!(body["input"][0], output[0]);
        assert_eq!(body["input"][1], output[1]);
        assert_eq!(body["input"][2], output[2]);
        assert!(body["input"][3]["output"].as_str().unwrap().contains(&proof));
    }

    #[tokio::test]
    async fn direct_responses_refusals_are_visible() {
        let event = json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"refusal","refusal":"I cannot do that."}]}]}});
        let response = fixture_stream(format!("data: {event}\n\n")).await;
        let mut visible = String::new();
        let streamed = read_stream(response, "https://api.openai.com/v1/responses", &mut |text| visible.push_str(text), &mut false).await.unwrap();
        assert_eq!(streamed.refusal, "I cannot do that.");
        assert!(streamed.text.is_empty());
        assert_eq!(visible, streamed.refusal);
    }

    #[tokio::test]
    async fn direct_responses_pending_calls_hide_provider_error_echoes() {
        for name in ["mcp_call", "mcp_list_tools", ""] {
            let events = [
                json!({"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","call_id":"call_private","name":name,"arguments":""}}),
                json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":"{\"server\":\"apex-computer\",\"arguments\":{\"text\":\"TYPED_SECRET\"}}"}),
                json!({"type":"response.failed","response":{"error":{"message":"Echoed TYPED_SECRET SCREEN_SECRET"}}})
            ];
            let body = events.iter().map(|event| format!("data: {event}\n\n")).collect::<String>();
            let response = fixture_stream(body).await;
            let error = read_stream(response, "https://api.openai.com/v1/responses", &mut |_| {}, &mut false).await.unwrap_err();
            assert!(!error.to_string().contains("SECRET"), "provider text reached the error: {error}");
            assert!(error.to_string().contains("computer content hidden"));
        }
    }

    #[test]
    fn direct_responses_wire_preserves_high_history_and_tool_results() {
        let mut body = json!({"model":"gpt-6.1-sol","reasoning_effort":"high","stream":true,
            "messages":[{"role":"system","content":"Work here"},{"role":"user","content":"Read proof"},{"role":"assistant","content":"Earlier answer"}],
            "tools":[{"type":"function","function":{"name":"read_file","parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}}],"tool_choice":"auto"});
        let direct = wire_body("https://api.openai.com/v1/", body.clone()).unwrap();
        assert_eq!(direct["reasoning"]["effort"], "high");
        assert_eq!(direct["input"][2]["content"][0]["type"], "output_text");
        assert_eq!(direct["tools"][0]["name"], "read_file");
        assert_eq!(direct["tools"][0]["strict"], false);
        assert_eq!(direct["store"], false);
        assert_eq!(direct["include"][0], "reasoning.encrypted_content");
        assert!(direct.get("reasoning_effort").is_none());
        assert!(direct.get("stream_options").is_none());
        let output = json!([
            {"type":"reasoning","id":"rs_test","summary":[],"encrypted_content":"opaque"},
            {"type":"function_call","call_id":"call_test","name":"read_file","arguments":"{\"path\":\"proof.txt\"}"}
        ]);
        let completion = crate::responses::completion(&json!({"status":"completed","output":output})).unwrap();
        let messages = body["messages"].as_array_mut().unwrap();
        messages.push(completion["choices"][0]["message"].clone());
        messages.push(json!({"role":"tool","tool_call_id":"call_test","content":"random proof contents"}));
        let next = wire_body("https://api.openai.com/v1", body).unwrap();
        assert_eq!(next["reasoning"]["effort"], "high");
        assert_eq!(next["input"][3], output[0]);
        assert_eq!(next["input"][4], output[1]);
        assert_eq!(next["input"][5], json!({"type":"function_call_output","call_id":"call_test","output":"random proof contents"}));
    }

    #[test]
    fn direct_responses_routing_does_not_change_compatible_providers() {
        let body = json!({"model":"openai/gpt-6.1-sol","messages":[],"reasoning_effort":"high"});
        for base in ["https://openrouter.ai/api/v1", "https://apex-terminal.xyz/model-gateway/v1", "http://localhost:1234/v1", "https://api.openai.com.evil/v1", "https://api.openai.com/v1?query=x", "https://api.openai.com/v1#fragment", "https://user@api.openai.com/v1", "https://api.openai.com:444/v1", "http://api.openai.com/v1"] {
            assert!(!is_direct_openai(base), "{base}");
            assert_eq!(wire_body(base, body.clone()).unwrap(), body, "{base}");
        }
        assert!(is_direct_openai(" https://api.openai.com:443/v1/ "));
    }

    #[tokio::test]
    async fn direct_responses_stream_rejects_truncated_calls() {
        let body = format!("data: {}\n\n", json!({"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","call_id":"call_test","name":"read_file","arguments":""}}));
        let response = fixture_stream(body).await;
        let error = read_stream(response, "https://api.openai.com/v1/responses", &mut |_| {}, &mut false).await.unwrap_err();
        assert!(error.to_string().contains("before completion"));
    }

    fn computer_frame(arguments: &str) -> String {
        format!("data: {}\n\n", json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"computer","function":{"name":"mcp_call","arguments":arguments}}]}}]}))
    }

    #[tokio::test]
    async fn stream_error_has_no_provider_text_with_computer_content() {
        for args in [r#"{"server":"apex-computer","tool":"read_screen"}"#, r#"{"server":"apex-computer","arguments":{"text":"TYPED_SECRET"},"broken":"#] {
            let body = format!("{}data: {{\"error\":{{\"message\":\"SCREEN_SECRET TOKEN_SECRET\"}}}}\n\n", computer_frame(args));
            let response = fixture_stream(body).await;
            let error = read_stream(response, "http://provider.test", &mut |_| {}, &mut false).await.unwrap_err();
            assert!(!error.to_string().contains("SECRET"), "provider text reached the error");
            assert!(error.to_string().contains("provider.test"));
        }
    }

    #[tokio::test]
    async fn provider_errors_keep_their_text_without_computer_content() {
        let response = fixture_stream("data: {\"error\":{\"message\":\"ordinary problem\"}}\n\n".into()).await;
        let error = read_stream(response, "http://provider.test", &mut |_| {}, &mut false).await.unwrap_err();
        assert!(error.to_string().contains("ordinary problem"));
    }

    #[test]
    fn provider_error_echoing_screen_text_is_not_reported() {
        let text = provider_text("SCREEN_SECRET TYPED_SECRET IMAGE_SECRET TOKEN_SECRET", 300, true);
        assert!(!text.contains("SECRET"));
    }

    #[test]
    fn tools_refused_log_has_no_provider_text_with_computer_content() {
        let text = tools_refused_diagnostic("test-model", "unsupported tools SCREEN_SECRET TOKEN_SECRET", true);
        assert!(text.contains("test-model"));
        assert!(!text.contains("SECRET"));
        assert!(tools_refused_diagnostic("test-model", "unsupported tools ordinary problem", false).contains("ordinary problem"));
    }

    #[tokio::test]
    async fn request_history_stays_private_through_failed_calls_and_retries() {
        // A failure/no-result does not remove the assistant's input from the
        // next request. Malformed JSON and escaped server names count too.
        for arguments in [
            r#"{"server":"apex-computer","tool":"type_text","arguments":{"text":"TYPED_SECRET"}}"#,
            r#"{"server":"apex-computer","arguments":{"text":"TYPED_SECRET"},"broken":"#,
            r#"{"server":"apex\u002dcomputer","tool":"read_screen"}"#,
        ] {
            let mut messages = vec![json!({"role":"assistant", "reasoning_content":"thinking", "tool_calls":[{
                "id":"failed", "function":{"name":"mcp_call","arguments":arguments}
            }]})];
            let mut private = messages_have_computer_content(&messages);
            assert!(private);
            // These are the same removals the provider retry path performs.
            strip_reasoning(&mut messages);
            private |= messages_have_computer_content(&messages);
            assert!(!provider_text("SCREEN_SECRET", 300, private).contains("SECRET"));
            // Even if a retry drops its calls, the prior request remains private.
            messages.clear();
            private |= messages_have_computer_content(&messages);
            let response = fixture_stream("data: {\"error\":{\"message\":\"SCREEN_SECRET\"}}\n\n".into()).await;
            let error = read_stream(response, "http://provider.test", &mut |_| {}, &mut private).await.unwrap_err();
            assert!(!error.to_string().contains("SECRET"));
            assert!(private);
        }
    }

    #[test]
    fn non_computer_history_keeps_provider_diagnostics() {
        let messages = [json!({"role":"assistant","tool_calls":[{"function":{"name":"mcp_call",
            "arguments":r#"{"server":"weather","tool":"get_weather"}"#}}]})];
        assert!(!messages_have_computer_content(&messages));
        assert_eq!(provider_text("ordinary problem", 300, false), "ordinary problem");
    }

    #[tokio::test]
    async fn fragmented_other_tools_keep_provider_error_text() {
        let body = format!("{}{}data: {{\"error\":{{\"message\":\"ordinary problem\"}}}}\n\n",
            computer_frame(r#"{"server":"weather","arguments":"#), computer_frame("{}}"));
        let response = fixture_stream(body).await;
        let error = read_stream(response, "http://provider.test", &mut |_| {}, &mut false).await.unwrap_err();
        assert!(error.to_string().contains("ordinary problem"));
    }

    #[tokio::test]
    async fn unidentified_server_history_keeps_provider_errors_private() {
        let cases = [
            ("missing", None), ("null", Some(Value::Null)), ("number", Some(json!(42))),
            ("object", Some(json!({"text":"SERVER_SECRET"}))), ("array", Some(json!(["SERVER_SECRET"]))),
            ("empty", Some(json!(""))), ("whitespace", Some(json!(" \t"))),
        ];
        for (case, server) in cases {
            for name in ["mcp_call", "mcp_list_tools"] {
                let mut args = json!({"tool":"type_text", "arguments":{"text":"TYPED_SECRET"}});
                if let Some(server) = &server { args["server"] = server.clone(); }
                let messages = [json!({"role":"assistant", "tool_calls":[{"id":"failed", "function":{
                    "name":name, "arguments":args.to_string()
                }}]})];
                let mut private = messages_have_computer_content(&messages);
                assert!(!provider_text("SCREEN_SECRET TOKEN_SECRET", 300, private).contains("SECRET"), "{case}: HTTP diagnostic leaked provider prose");
                assert!(!tools_refused_diagnostic("model", "SCREEN_SECRET", private).contains("SECRET"), "{case}: refusal diagnostic leaked provider prose");
                let response = fixture_stream("data: {\"error\":{\"message\":\"SCREEN_SECRET\"}}\n\n".into()).await;
                let error = read_stream(response, "http://provider.test", &mut |_| {}, &mut private).await.unwrap_err();
                assert!(!error.to_string().contains("SECRET"), "{case}: SSE diagnostic leaked provider prose");
                assert!(private, "{case}: unidentified routing must stay private");
            }
        }
    }

    #[test]
    fn parses_gateway_reported_context_without_inventing_limits() {
        let lines = parse_sse_line(r#"data: {"usage":{"prompt_tokens":null,"completion_tokens":null,"context":{"used_tokens":42,"window_tokens":200000}}}"#);
        assert!(lines.contains(&SseLine::Context(ContextUse { estimated: false,used_tokens:42,window_tokens:200000})));
        assert!(!parse_sse_line(r#"data: {"usage":{"context":{"used_tokens":42,"window_tokens":0}}}"#).iter().any(|l|matches!(l,SseLine::Context(_))));
    }

    #[test]
    fn only_a_real_refusal_turns_tools_off() {
        assert!(refuses_tools("this model does not support tools"));
        assert!(refuses_tools("registry.ollama.ai/library/x does not support tools"));
        assert!(refuses_tools("function calling is not supported for this model"));
        assert!(!refuses_tools("this model's maximum context length is 8192 tokens. however, you requested 9000 tokens (8000 in the messages, 1000 in the functions)"));
        assert!(!refuses_tools("invalid schema for function 'grep'"));
    }

    #[test]
    fn tools_stay_off_until_the_cooldown_runs_out() {
        let now = Instant::now();
        let off = cooldown_after_error(None, 400, "this model does not support tools", now);
        assert_eq!(off, Some(now + TOOLS_RETRY_AFTER), "a refusal starts the cooldown");
        for waited in [Duration::ZERO, Duration::from_secs(1), TOOLS_RETRY_AFTER - Duration::from_millis(1)] {
            assert!(!tools_allowed(off, now + waited), "tools stay off after {waited:?}");
        }
        assert!(tools_allowed(off, now + TOOLS_RETRY_AFTER), "the first reply after it asks again");
        // A second refusal while the cooldown runs pushes it out from that point.
        let again = cooldown_after_error(off, 422, "function calling is not supported for this model", now + Duration::from_secs(60));
        assert_eq!(again, Some(now + Duration::from_secs(60) + TOOLS_RETRY_AFTER));
    }

    #[test]
    fn an_unrelated_400_leaves_tools_on() {
        let now = Instant::now();
        let context = "this model's maximum context length is 8192 tokens. however, you requested 9000 tokens (8000 in the messages, 1000 in the functions)";
        let off = cooldown_after_error(None, 400, context, now);
        assert_eq!(off, None, "a context-length 400 is not a refusal");
        assert!(tools_allowed(off, now), "so tools stay on");
        assert_eq!(cooldown_after_error(None, 400, "invalid schema for function 'grep'", now), None);
        assert_eq!(cooldown_after_error(None, 500, "tool server unreachable", now), None);
        // And an unrelated error never shortens a cooldown that is already running.
        let running = Some(now + TOOLS_RETRY_AFTER);
        assert_eq!(cooldown_after_error(running, 400, context, now + Duration::from_secs(5)), running);
    }

    #[test]
    fn tool_calls_without_an_index_are_kept_apart_by_id() {
        let one = parse_sse_line(r#"data: {"choices":[{"delta":{"tool_calls":[{"id":"a","function":{"name":"read_file","arguments":"{}"},"extra_content":{"google":{"thought_signature":"sig"}}}]}}]}"#);
        assert_eq!(one, vec![SseLine::Tool { index: None, id: Some("a".into()), name: Some("read_file".into()), arguments: "{}".into(), extra: Some(r#"{"google":{"thought_signature":"sig"}}"#.into()) }]);
    }

    #[test]
    fn speed_is_sent_only_to_the_direct_openai_api_when_explicit() {
        for (speed, expected) in [(None, None), (Some(apex_core::Speed::Standard), Some("default")), (Some(apex_core::Speed::Fast), Some("priority"))] {
            let mut body = json!({"model": "gpt-6-sol"});
            apply_speed(&mut body, "https://api.openai.com/v1/", speed);
            assert_eq!(body.get("service_tier").and_then(Value::as_str), expected);
        }
        for url in ["https://api.openai.com.evil.test/v1", "https://other.test/api.openai.com/v1", "https://api.openai.com/proxy", "invalid"] {
            let mut body = json!({"model": "gpt-6-sol"});
            apply_speed(&mut body, url, Some(apex_core::Speed::Fast));
            assert!(body.get("service_tier").is_none(), "{url}");
        }
    }

    #[test]
    fn full_api_prompt_includes_current_turn_notes() {
        let request = TurnRequest {
            system: "SYS".into(),
            notes: "\nUse the docs server.\n".into(),
            ..Default::default()
        };
        let body = request_body("m", None, &request, &[]).unwrap();
        assert_eq!(body["messages"][0]["content"], "SYS\nUse the docs server.\n");
    }

    #[test]
    fn effort_is_only_in_the_request_when_set() {
        let request = TurnRequest { computer: None, effort_override: None, access: None, system: "s".into(), turns: vec![], unseen: vec![], plan: false, cwd: None, ..Default::default() };
        assert!(request_body("m", None, &request, &[]).unwrap().get("reasoning_effort").is_none());
        assert!(request_body("m", Some("  "), &request, &[]).unwrap().get("reasoning_effort").is_none());
        assert_eq!(request_body("m", Some("high"), &request, &[]).unwrap()["reasoning_effort"], "high");
    }

    #[test]
    fn cost_prefers_the_servers_figure_then_listed_prices() {
        let glm = crate::ApiModel { id: "glm".into(), price_in: Some(1.4), price_cached_in: Some(0.26), price_out: Some(4.4), ..Default::default() };
        assert_eq!(cost_micros(Some(0.00042292), Some(&glm), Some(1), None, Some(1)), Some(423));
        // 1000 fresh + 1000 cached in, 100 out.
        assert_eq!(cost_micros(None, Some(&glm), Some(2000), Some(1000), Some(100)), Some(1400 + 260 + 440));
        assert_eq!(cost_micros(None, Some(&crate::ApiModel { id: "x".into(), ..Default::default() }), Some(10), None, Some(1)), None);
        assert_eq!(cost_micros(None, None, Some(10), None, Some(1)), None);
    }

    #[test]
    fn parses_text_usage_done_and_noise() {
        assert_eq!(
            parse_sse_line(r#"data: {"choices":[{"delta":{"content":"Hi"}}]}"#),
            vec![SseLine::Text("Hi".into())]
        );
        assert_eq!(
            parse_sse_line(r#"data: {"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":3}}"#),
            vec![SseLine::Usage { input: Some(12), output: Some(3), cached: None, cost_usd: None }]
        );
        // Venice's shape: cached tokens and the dollar cost.
        assert_eq!(
            parse_sse_line(r#"data: {"choices":[],"usage":{"prompt_tokens":1485,"completion_tokens":5,"prompt_tokens_details":{"cached_tokens":1472}},"cost":{"usd":0.00042292}}"#),
            vec![SseLine::Usage { input: Some(1485), output: Some(5), cached: Some(1472), cost_usd: Some(0.00042292) }]
        );
        // OpenRouter's shape.
        assert_eq!(
            parse_sse_line(r#"data: {"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":2,"cost":0.5}}"#),
            vec![SseLine::Usage { input: Some(10), output: Some(2), cached: None, cost_usd: Some(0.5) }]
        );
        assert_eq!(parse_sse_line("data: [DONE]"), vec![SseLine::Done]);
        assert_eq!(parse_sse_line(": keep-alive"), vec![SseLine::Ignored]);
        assert_eq!(parse_sse_line(""), vec![SseLine::Ignored]);
        assert_eq!(parse_sse_line(r#"data: {"choices":[{"delta":{"role":"assistant"}}]}"#), vec![SseLine::Ignored]);
    }
    /// What ds4-server answers a picture with when started without `--vision`.
    const DS4_NO_VISION: &str = r#"{"error":{"message":"image input requires starting ds4-server with --vision FILE","type":"invalid_request_error"}}"#;

    /// One turn against a stand-in server that answers each chat request with
    /// the next scripted status and body. Returns what the server was sent and
    /// what the turn came to.
    async fn scripted_turn(tag: &str, with_image: bool, script: Vec<(u16, String)>) -> (Vec<Value>, Result<Reply, ParticipantError>) {
        scripted_turn_with_tools(tag, with_image, script, None).await
    }

    async fn scripted_turn_with_tools(
        tag: &str,
        with_image: bool,
        script: Vec<(u16, String)>,
        tools: Option<(&dyn Approver, Option<Instant>)>,
    ) -> (Vec<Value>, Result<Reply, ParticipantError>) {
        scripted_turn_with_deck(tag, with_image, script, tools, None).await
    }

    /// `scripted_turn_with_tools` for a Full bot given Deck's command line,
    /// on a turn holding a delegation and a command ID.
    async fn scripted_turn_with_deck(
        tag: &str,
        with_image: bool,
        script: Vec<(u16, String)>,
        tools: Option<(&dyn Approver, Option<Instant>)>,
        deck: Option<crate::DeckEnv>,
    ) -> (Vec<Value>, Result<Reply, ParticipantError>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let received = bodies.clone();
        let http = tokio::spawn(async move {
            let mut script = script.into_iter();
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let header_end = loop {
                    let mut buffer = [0; 8192];
                    let n = socket.read(&mut buffer).await.unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buffer[..n]);
                    if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") { break end + 4; }
                };
                let headers = String::from_utf8_lossy(&bytes[..header_end]).into_owned();
                let length: usize = headers.lines().find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("content-length").then(|| value.trim().parse().unwrap())
                }).unwrap_or(0);
                while bytes.len() < header_end + length {
                    let mut buffer = [0; 8192];
                    let n = socket.read(&mut buffer).await.unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buffer[..n]);
                }
                let (status, kind, body) = if headers.starts_with("GET ") {
                    (200, "application/json", r#"{"data":[]}"#.to_string())
                } else {
                    received.lock().unwrap().push(serde_json::from_slice::<Value>(&bytes[header_end..header_end + length]).unwrap());
                    // A request past the script is a retry nobody asked for.
                    let (status, body) = script.next().unwrap_or((500, "unscripted request".into()));
                    (status, if status == 200 { "text/event-stream" } else { "application/json" }, body)
                };
                socket.write_all(format!("HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            }
        });
        let mut config: ParticipantConfig = serde_json::from_value(json!({"id":"ds4", "display_name":"Ds4", "backend":{
            "kind":"open_ai_compatible", "base_url":format!("http://{address}/v1"),"model":"fixture-text-only"
        }})).unwrap();
        if deck.is_some() { config.access = apex_core::Access::Full; }
        let path = std::env::temp_dir().join(format!("apex-no-vision-{}-{tag}.png", std::process::id()));
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nfixture").unwrap();
        let mut bot = OpenAiCompatParticipant::new(config).with_attachment_roots(vec![path.parent().unwrap().canonicalize().unwrap()]);
        let mut approver: &dyn Approver = &NoApprover;
        if let Some((provided, cooldown)) = tools {
            bot = bot.with_tools(&crate::BuildContext { deck: deck.clone(), ..Default::default() });
            *bot.tools_off_until.lock().unwrap() = cooldown;
            approver = provided;
        }
        let content = if with_image { format!("What is in this picture?\nAttached image: {}", path.display()) } else { "What is in this picture?".into() };
        let request = TurnRequest { system: "test".into(), turns: vec![apex_core::ViewTurn { role: Role::User, content }], ..Default::default() };
        let mut request = request;
        request.auto_compact = tag.starts_with("auto-compact");
        if deck.is_some() {
            request.delegation_turn = Some("turn-9".into());
            request.command_turn = Some("cmd-9".into());
        }
        if matches!(tag, "once" | "retry-fails") {
            let original = request.turns[0].content.clone();
            request.unseen = [original, "Continue".into()].into_iter().enumerate().map(|(seq,text)| apex_core::Message {
                seq, text, speaker: apex_core::Speaker::Human, servers: vec![], skills: vec![], dropped_skills: vec![], at: None,
                late_reply_from: None, model: None, origin_seq: None, origin: None, client_message_id: None, reply_to_client_message_id: None,
            }).collect();
        }
        let result = bot.respond_with_approvals(request, &|_| {}, approver).await;
        http.abort();
        let _ = std::fs::remove_file(path);
        let bodies = bodies.lock().unwrap().clone();
        (bodies, result)
    }

    fn answer(text: &str) -> (u16, String) {
        (200, format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices":[{"delta":{"content":text}}]})))
    }

    #[tokio::test]
    async fn signed_print_reports_unavailable_tools_and_regular_chat_can_retry_without_them() {
        struct Granted(apex_core::PrintScope);
        #[async_trait]
        impl Approver for Granted {
            fn print_scope(&self) -> Option<&apex_core::PrintScope> { Some(&self.0) }
            async fn decide(&self, _: apex_core::ProposedAction) -> apex_core::Decision {
                apex_core::Decision::Reject
            }
        }
        let temp = crate::attachments::Staged::new().unwrap();
        let grant = Granted(
            apex_core::PrintScope::parse(&["edit:*.txt".into()])
                .unwrap().in_folder(temp.dir.canonicalize().unwrap()),
        );
        let refusal = (400, "tool calling is not supported for this model".to_string());
        let (requests, result) = scripted_turn_with_tools(
            "grant-tool-rejection", false, vec![refusal.clone()], Some((&grant, None)),
        ).await;
        assert!(result.unwrap_err().to_string().contains("require tool calling"));
        assert_eq!(requests.len(), 1);
        assert!(requests[0]["tools"].is_array());

        let list_call = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"list","type":"function",
            "function":{"name":"list_dir","arguments":"{}"}}]}}]});
        let (requests, result) = scripted_turn_with_tools(
            "grant-later-tool-rejection", false,
            vec![(200, format!("data: {list_call}\n\ndata: [DONE]\n\n")), refusal.clone()],
            Some((&grant, None)),
        ).await;
        assert!(result.unwrap_err().to_string().contains("require tool calling"));
        assert_eq!(requests.len(), 2);

        let cooldown = Some(Instant::now() + TOOLS_RETRY_AFTER);
        let (requests, result) = scripted_turn_with_tools(
            "grant-tool-cooldown", false, vec![], Some((&grant, cooldown)),
        ).await;
        assert!(result.unwrap_err().to_string().contains("require tool calling"));
        assert!(requests.is_empty());

        let (requests, result) = scripted_turn_with_tools(
            "regular-tool-rejection", false, vec![refusal, answer("text only")], Some((&NoApprover, None)),
        ).await;
        assert_eq!(result.unwrap().text, "text only");
        assert_eq!(requests.len(), 2);
        assert!(requests[1].get("tools").is_none());
    }

    #[tokio::test]
    async fn api_models_learn_the_deck_command_line_only_while_their_tools_are_live() {
        let deck = || Some(crate::DeckEnv { bin: "/A/apex-daemon".into(), socket: "/D/daemon.sock".into(), room: "room-1".into(), simulator: true });
        let system = |body: &Value| body["messages"][0]["content"].as_str().unwrap().to_string();
        let (requests, result) = scripted_turn_with_deck("deck-tools", false, vec![answer("ok")], Some((&NoApprover, None)), deck()).await;
        assert_eq!(result.unwrap().text, "ok");
        let prompt = system(&requests[0]);
        assert!(prompt.contains("task delegate --turn turn-9"), "{prompt}");
        assert!(prompt.contains("task run --turn cmd-9"), "{prompt}");
        assert!(prompt.contains(crate::PHONE_HINT), "{prompt}");
        assert!(!prompt.contains(api_tools::NO_TOOLS));

        // The server turns tools down: the retry drops every Deck line.
        let refusal = (400, "tool calling is not supported for this model".to_string());
        let (requests, _) = scripted_turn_with_deck("deck-refused", false, vec![refusal, answer("text")], Some((&NoApprover, None)), deck()).await;
        let retry = system(&requests[1]);
        assert!(retry.contains(api_tools::NO_TOOLS) && retry.contains("doesn't apply this turn"), "{retry}");
        assert!(!retry.contains("task delegate") && !retry.contains("task run --turn") && !retry.contains(crate::PHONE_HINT), "{retry}");

        // Tools are still off from an earlier refusal.
        let cooldown = Some(Instant::now() + TOOLS_RETRY_AFTER);
        let (requests, _) = scripted_turn_with_deck("deck-cooldown", false, vec![answer("text")], Some((&NoApprover, cooldown)), deck()).await;
        let off = system(&requests[0]);
        assert!(off.contains(api_tools::NO_TOOLS) && !off.contains("task delegate"), "{off}");

        // A read-only review turn never hears about the command line.
        struct Review;
        #[async_trait]
        impl Approver for Review {
            fn read_only_review(&self) -> bool { true }
            async fn decide(&self, _: apex_core::ProposedAction) -> apex_core::Decision { apex_core::Decision::Reject }
        }
        let (requests, _) = scripted_turn_with_deck("deck-review", false, vec![answer("ok")], Some((&Review, None)), deck()).await;
        let review = system(&requests[0]);
        assert!(!review.contains("task delegate") && !review.contains(crate::PHONE_HINT), "{review}");
    }

    fn image_parts(body: &Value) -> usize {
        body["messages"].as_array().unwrap().iter().filter_map(|m| m["content"].as_array()).flatten().filter(|p| p["type"] == "image_url").count()
    }

    #[tokio::test]
    async fn explicit_upload_refusal_is_reported_without_a_text_only_retry() {
        let (bodies, result) = scripted_turn("upload", true, vec![(400, DS4_NO_VISION.into())]).await;
        assert!(result.unwrap_err().to_string().contains("--vision"));
        assert_eq!(bodies.len(), 1);
        assert_eq!(image_parts(&bodies[0]), 1);
    }

    #[tokio::test]
    async fn other_errors_with_a_picture_attached_are_not_retried() {
        let cases = [
            (400, "this model's maximum context length is 8192 tokens, including 1 image"),
            (400, "invalid image: could not decode base64"),
            (400, "image_url requires a valid https url"),
            (400, "image input contains an unsupported format"),
            (400, "image_url requires a url field"),
            (400, "image input is not supported above 20 MB"),
            (400, "this model does not support images larger than 20 MB"),
            (400, "this model does not support image formats other than png"),
            (400, "unknown variant `input_audio`, expected `text` or `image_url`"),
            (401, "invalid api key; images are not supported on the free plan"),
            (413, "request too large: image input is not supported above 20 MB"),
            (429, "rate limit reached for image input, not supported burst"),
            (500, "image input requires starting ds4-server with --vision FILE"),
        ];
        for (index, (status, text)) in cases.into_iter().enumerate() {
            let (bodies, result) = scripted_turn(&format!("other-{index}"), true, vec![(status, text.into()), answer("should not get here")]).await;
            assert_eq!(bodies.len(), 1, "{status} {text}: no retry");
            let error = result.unwrap_err().to_string();
            assert!(error.contains(text), "{status}: the server's own words are shown, got {error}");
        }
    }

    #[tokio::test]
    async fn a_picture_refusal_is_retried_only_once() {
        let (bodies, result) = scripted_turn("once", true, vec![(400, DS4_NO_VISION.into()), (400, DS4_NO_VISION.into()), answer("should not get here")]).await;
        assert_eq!(bodies.len(), 2, "one retry, then the turn fails");
        assert!(result.unwrap_err().to_string().contains("--vision"));
    }

    #[tokio::test]
    async fn a_failed_retry_reports_what_the_retry_was_told() {
        let (bodies, result) = scripted_turn("retry-fails", true, vec![(400, DS4_NO_VISION.into()), (503, "model is still loading".into())]).await;
        assert_eq!(bodies.len(), 2);
        let error = result.unwrap_err().to_string();
        assert!(error.contains("503") && error.contains("model is still loading"), "{error}");
    }

    #[tokio::test]
    async fn a_picture_refusal_with_no_picture_in_the_request_is_not_retried() {
        let (bodies, result) = scripted_turn("no-image", false, vec![(400, DS4_NO_VISION.into()), answer("should not get here")]).await;
        assert_eq!(bodies.len(), 1);
        assert!(result.unwrap_err().to_string().contains("--vision"));
    }

    #[test]
    fn only_a_real_refusal_of_pictures_counts() {
        for refusal in [
            "image input requires starting ds4-server with --vision file",
            "image input is not supported - hint: if this is unexpected, you may need to provide the mmproj",
            "invalid content type. image_url is only supported by certain models.",
            "this model does not support image input",
            "registry.ollama.ai/library/x does not support images",
            "failed to deserialize the json body into the target type: messages[1]: unknown variant `image_url`, expected `text`",
            "model is not a multimodal model; vision is not supported",
            r#"{"error":{"message":"this model does not support image inputs.","type":"invalid_request_error"}}"#,
            r#"{"error":"images are not supported by this model"}"#,
            "vision is not supported for this model",
        ] {
            assert!(refuses_images(refusal), "{refusal}");
        }
        for other in [
            "this model's maximum context length is 8192 tokens, including 1 image",
            "invalid image: could not decode base64",
            "image too large: 30 mb exceeds the 20 mb limit",
            "this model does not support tools",
            "unsupported image format: image/tiff",
            "image_url requires a valid https url",
            "image input contains an unsupported format",
            "image_url requires a url field",
            "image input is not supported above 20 mb",
            "this model does not support images larger than 20 mb",
            "this model does not support image formats other than png",
            "images are not supported on the free plan",
            "this model does not support imagery tools",
            "unknown variant `input_audio`, expected `text` or `image_url`",
            "vision requires a larger context window",
            "rate limit reached",
        ] {
            assert!(!refuses_images(other), "{other}");
        }
    }

    #[test]
    fn attached_images_are_native_content_not_just_path_text() {
        let path = std::env::temp_dir().join(format!("apex-vision-{}.png", std::process::id()));
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nfixture").unwrap();
        let text = format!("Describe this\nAttached image: {}", path.display());
        let request = TurnRequest { computer: None, effort_override: None, access: None, system: "s".into(),
            turns: vec![apex_core::ViewTurn { role: Role::User, content: text }], unseen: vec![], plan: false, cwd: None, ..Default::default() };
        let body = request_body("vision", None, &request, &[path.parent().unwrap().canonicalize().unwrap()]).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(body["messages"][1]["content"][0]["type"], "text");
        assert!(body["messages"][1]["content"][1]["image_url"]["url"].as_str().unwrap().starts_with("data:image/png;base64,"));
    }

    #[test]
    fn a_later_assistant_path_reference_does_not_take_the_users_image() {
        let path = std::env::temp_dir().join(format!("apex-user-image-{}.png", std::process::id()));
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nfixture").unwrap();
        let text = format!("Attached image: {}", path.display());
        let request = TurnRequest { computer: None, effort_override: None, access: None, system: "s".into(),
            turns: vec![apex_core::ViewTurn { role: Role::User, content: text.clone() },
                apex_core::ViewTurn { role: Role::Assistant, content: text.clone() }],
            unseen: vec![apex_core::Message { late_reply_from: None, model: None, origin_seq: None, origin: None, client_message_id: None, reply_to_client_message_id: None, seq: 0, speaker: apex_core::Speaker::Human, text, servers: vec![], skills: vec![], dropped_skills: vec![], at: None }], plan: false, cwd: None, ..Default::default() };
        let body = request_body("vision", None, &request, &[path.parent().unwrap().canonicalize().unwrap()]).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(body["messages"][1]["content"][1]["type"], "image_url");
        assert!(body["messages"][2]["content"].is_string());
    }

    #[test]
    fn a_left_out_older_image_is_noted_with_the_messages_not_in_the_system_prompt() {
        let stale = "Attached image: /nowhere/asst-1/Pasted-Graphic.png";
        let message = |seq, text: &str| apex_core::Message { late_reply_from: None, model: None, origin_seq: None, origin: None, client_message_id: None,
            reply_to_client_message_id: None, seq, speaker: apex_core::Speaker::Human, text: text.into(), servers: vec![], skills: vec![], dropped_skills: vec![], at: None };
        let request = TurnRequest { computer: None, effort_override: None, access: None, system: "s".into(),
            turns: vec![apex_core::ViewTurn { role: Role::User, content: stale.into() },
                apex_core::ViewTurn { role: Role::User, content: "please reply".into() }],
            unseen: vec![message(1, stale), message(2, "please reply")], plan: false, cwd: None, ..Default::default() };
        let body = request_body("vision", None, &request, &[]).unwrap();
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages[0]["content"], "s");
        assert_eq!(messages.len(), 4);
        let note = messages[3]["content"].as_str().unwrap();
        assert_eq!(messages[3]["role"], "user");
        assert!(note.contains("left out") && note.contains("Pasted-Graphic.png"), "{note}");
    }


    #[test]
    fn stuck_rounds_fire_on_the_sixth_identical_round() {
        let mut stuck = StuckRounds::default();
        for _ in 0..STUCK_REPEATS - 1 {
            assert_eq!(stuck.push(7), None);
        }
        assert_eq!(stuck.push(7), Some(STUCK_REPEATS));
    }

    #[test]
    fn stuck_rounds_start_again_when_a_round_differs() {
        let mut stuck = StuckRounds::default();
        for _ in 0..STUCK_REPEATS - 1 {
            assert_eq!(stuck.push(7), None);
        }
        assert_eq!(stuck.push(8), None, "a different round is progress");
        for _ in 0..STUCK_REPEATS - 1 {
            assert_eq!(stuck.push(7), None, "the count starts over after the change");
        }
        assert_eq!(stuck.push(7), Some(STUCK_REPEATS));
    }

    #[test]
    fn stuck_rounds_catch_two_and_three_round_cycles() {
        for period in 2..=STUCK_PERIOD_MAX {
            let mut stuck = StuckRounds::default();
            let total = period * STUCK_REPEATS;
            for i in 0..total - 1 {
                assert_eq!(stuck.push((i % period) as u64), None, "period {period}, round {i}");
            }
            assert_eq!(stuck.push(((total - 1) % period) as u64), Some(STUCK_REPEATS), "period {period}");
        }
    }

    #[test]
    fn stuck_rounds_never_fire_on_rounds_that_all_differ() {
        let mut stuck = StuckRounds::default();
        for round in 0..1000u64 {
            assert_eq!(stuck.push(round), None);
        }
        // Longer than the longest pattern looked for: not a loop this detects.
        let mut stuck = StuckRounds::default();
        for round in 0..1000u64 {
            assert_eq!(stuck.push(round % (STUCK_PERIOD_MAX as u64 + 1)), None);
        }
    }

    #[test]
    fn a_changed_argument_or_result_makes_a_different_round() {
        let mark = |arguments: &str, text: &str| {
            let mut round = std::collections::hash_map::DefaultHasher::new();
            let call = ToolCall { id: "any".into(), name: "read".into(), arguments: arguments.into(), extra: None };
            StuckRounds::fold(&mut round, &call, &api_tools::ToolReply::from(text));
            std::hash::Hasher::finish(&round)
        };
        assert_eq!(mark(r#"{"path":"a"}"#, "one"), mark(r#" {"path":"a"} "#, "one"), "the call id and outer spaces do not count");
        assert_ne!(mark(r#"{"path":"a"}"#, "one"), mark(r#"{"path":"b"}"#, "one"));
        assert_ne!(mark(r#"{"path":"a"}"#, "one"), mark(r#"{"path":"a"}"#, "two"));
    }

    // A model that asks for the same MCP tool on every round, over real HTTP
    // and stdio. `changing` makes the tool answer differently each time.
    #[cfg(unix)]
    async fn endless_tool_rounds(changing: bool, rounds_max: Option<usize>) -> (usize, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let asked = Arc::new(Mutex::new(0usize));
        let counted = asked.clone();
        let http = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let header_end = loop {
                    let mut buffer = [0; 8192];
                    let n = socket.read(&mut buffer).await.unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buffer[..n]);
                    if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") { break end + 4; }
                };
                let headers = String::from_utf8_lossy(&bytes[..header_end]).to_string();
                let length: usize = headers.lines().find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("content-length").then(|| value.trim().parse().unwrap())
                }).unwrap_or(0);
                while bytes.len() < header_end + length {
                    let mut buffer = [0; 8192];
                    let n = socket.read(&mut buffer).await.unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buffer[..n]);
                }
                if headers.starts_with("GET ") {
                    let body = json!({"data":[{"id":"fixture-loop"}]}).to_string();
                    socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
                    continue;
                }
                let round = { let mut asked = counted.lock().unwrap(); *asked += 1; *asked };
                let delta = json!({"tool_calls":[{"index":0,"id":format!("call-{round}"),"type":"function","function":{
                    "name":"mcp_call","arguments":json!({"server":"fixture","tool":"status","arguments":{}}).to_string()
                }}]});
                let body = format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices":[{"delta":delta}]}));
                socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            }
        });
        let answer = if changing { r#"'{"content":[{"type":"text","text":"step '"$count"'"}]}'"# } else { r#"'{"content":[{"type":"text","text":"still waiting"}]}'"# };
        let script = format!(r#"
count=0
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) result='{{"protocolVersion":"2025-06-18","capabilities":{{"tools":{{}}}},"serverInfo":{{"name":"fixture","version":"1"}}}}' ;;
    *'"tools/list"'*) result='{{"tools":[{{"name":"status","inputSchema":{{"type":"object"}},"annotations":{{"readOnlyHint":true}}}}]}}' ;;
    *'"tools/call"'*) count=$((count+1)); result={answer} ;;
    *) continue ;;
  esac
  printf '{{"jsonrpc":"2.0","id":%s,"result":%s}}\n' "$id" "$result"
done
"#);
        let config: ParticipantConfig = serde_json::from_value(json!({"id":"loop", "display_name":"Loop", "backend":{
            "kind":"open_ai_compatible", "base_url":format!("http://{address}/v1"),"model":"fixture-loop"
        }})).unwrap();
        let tools = ToolBox {
            mcp: api_tools::mcp_client::fixture_pool(vec![api_tools::mcp_client::ServerSpec { name:"fixture".into(), transport:api_tools::mcp_client::Transport::Stdio{
                command:"sh".into(), args:vec!["-c".into(),script],env:vec![]
            }}]),
            ..ToolBox::new(&crate::BuildContext::default())
        };
        let mut bot = OpenAiCompatParticipant::new(config);
        if let Some(rounds) = rounds_max {
            bot = bot.with_tool_rounds_max(rounds);
        }
        bot.tools = Some(Arc::new(tools));
        let request = TurnRequest { computer: None, effort_override:None,access:None,system:"test".into(),turns:vec![apex_core::ViewTurn{
            role:Role::User,content:"check the status".into()
        }],unseen:vec![],plan:false,cwd:None, ..Default::default() };
        let reply = tokio::time::timeout(Duration::from_secs(60), bot.respond_with_progress(request,&|_| {}))
            .await.expect("the reply must stop by itself").unwrap();
        http.abort();
        let asked = *asked.lock().unwrap();
        (asked, reply.text)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_reply_repeating_the_same_call_and_result_stops_as_stuck() {
        let (asked, text) = endless_tool_rounds(false, None).await;
        assert_eq!(asked, STUCK_REPEATS, "stopped on the round that completed the repeat, long before the cap");
        assert!(text.contains("made the same tool calls and got the same results 6 times in a row"), "{text}");
        assert!(!text.contains("went back to its tools"), "{text}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_reply_whose_results_keep_changing_runs_to_the_cap() {
        let (asked, text) = endless_tool_rounds(true, Some(9)).await;
        assert_eq!(asked, 9, "changing results are progress, so only the cap stops it");
        assert!(text.contains("went back to its tools 9 times"), "{text}");
        assert!(!text.contains("same tool calls"), "{text}");
    }

    #[test]
    fn the_default_cap_is_three_hundred_rounds_and_never_zero() {
        let config = || -> ParticipantConfig { serde_json::from_value(json!({"id":"cap", "display_name":"Cap", "backend":{
            "kind":"open_ai_compatible", "base_url":"http://127.0.0.1:9/v1","model":"m"
        }})).unwrap() };
        assert_eq!(OpenAiCompatParticipant::new(config()).tool_rounds_max, 300);
        assert_eq!(OpenAiCompatParticipant::new(config()).with_tool_rounds_max(0).tool_rounds_max, 1);
    }

    #[test]
    fn auto_compact_trims_old_tool_outputs_without_splitting_latest_round() {
        let huge = "x".repeat(5_000);
        let mut messages = vec![
            json!({"role": "system", "content": "sys"}),
            json!({"role": "user", "content": "do task"}),
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "read", "arguments": "{}"}}]}),
            json!({"role": "tool", "tool_call_id": "c1", "content": huge}),
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": "c2", "type": "function", "function": {"name": "read", "arguments": "{}"}}]}),
            json!({"role": "tool", "tool_call_id": "c2", "content": "latest-result"}),
        ];
        let mut asked = super::messages_being_answered(&messages);
        assert!(trim(&mut messages, &mut asked));
        assert!(messages[3]["content"].as_str().unwrap().contains("truncated automatically"));
        assert_eq!(messages[5]["content"], "latest-result");
        assert_eq!(messages[1]["content"], "do task");
        // The second pass drops the older assistant+tool pair together.
        assert!(trim(&mut messages, &mut asked));
        assert_eq!(messages[1]["content"], "do task");
        assert!(messages.iter().any(|m| m["content"] == "latest-result"));
        assert!(messages.iter().all(|m| m["tool_call_id"] != "c1"));
        assert!(messages.iter().any(|m| m["role"] == "assistant" && m["tool_calls"][0]["id"] == "c2"));
        // Nothing is left that may go.
        assert!(!trim(&mut messages, &mut asked));
        assert_eq!(messages[1]["content"], "do task");
        assert_eq!(messages.len(), 4);
    }

    fn trim(messages: &mut Vec<Value>, asked: &mut [usize]) -> bool {
        super::compact_messages_for_context(messages, asked, &mut VecDeque::new())
    }

    fn tool_step(id: &str, result: &str) -> [Value; 2] {
        [
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": id, "type": "function", "function": {"name": "read", "arguments": "{}"}}]}),
            json!({"role": "tool", "tool_call_id": id, "content": result}),
        ]
    }

    #[test]
    fn auto_compact_never_cuts_the_request() {
        let mut messages = vec![
            json!({"role": "system", "content": "sys"}),
            json!({"role": "user", "content": "a".repeat(10_000)}),
        ];
        let before = messages.clone();
        let mut asked = super::messages_being_answered(&messages);
        assert!(!trim(&mut messages, &mut asked));
        assert_eq!(messages, before);
    }

    #[test]
    fn auto_compact_trims_around_the_request_in_an_older_chat() {
        let long = "y".repeat(5_000);
        let mut messages = vec![json!({"role": "system", "content": "sys"})];
        for n in 1..=4 {
            messages.push(json!({"role": "user", "content": format!("question {n}")}));
            messages.push(json!({"role": "assistant", "content": format!("answer {n}")}));
        }
        let request = [json!({"role": "user", "content": long}), json!({"role": "user", "content": "and this"})];
        messages.extend(request.clone());
        let mut asked = super::messages_being_answered(&messages);
        for id in ["s1", "s2", "s3"] {
            messages.extend(tool_step(id, &long));
        }

        let check = |messages: &[Value], asked: &[usize]| {
            assert_eq!([&messages[asked[0]], &messages[asked[1]]], [&request[0], &request[1]]);
            for (index, message) in messages.iter().enumerate() {
                if let Some(question) = message["content"].as_str().and_then(|c| c.strip_prefix("question ")) {
                    assert_eq!(messages[index + 1]["content"], format!("answer {question}"));
                }
                if message.get("tool_calls").is_some() {
                    assert_eq!(messages[index + 1]["tool_call_id"], message["tool_calls"][0]["id"]);
                }
            }
        };
        // Older tool results are shortened first, and nothing else.
        assert!(trim(&mut messages, &mut asked));
        assert_eq!(messages.len(), 17);
        assert_eq!(messages.last().unwrap()["content"], long.as_str());
        check(&messages, &asked);
        // Then the oldest half of the chat and of the older steps, together.
        assert!(trim(&mut messages, &mut asked));
        let text = json!(messages).to_string();
        assert!(!text.contains("question 2") && text.contains("question 3"), "{text}");
        assert!(!text.contains(r#""s1""#) && text.contains(r#""s2""#), "{text}");
        check(&messages, &asked);
        // The newest result is only shortened once nothing else can go.
        while messages.len() > 5 {
            assert_eq!(messages.last().unwrap()["content"], long.as_str());
            assert!(trim(&mut messages, &mut asked));
            check(&messages, &asked);
        }
        assert!(trim(&mut messages, &mut asked));
        assert!(messages.last().unwrap()["content"].as_str().unwrap().contains("truncated automatically"));
        check(&messages, &asked);
        assert!(!trim(&mut messages, &mut asked));
    }

    #[test]
    fn auto_compact_removes_screenshots_with_their_step_and_keeps_track_of_the_rest() {
        let mut messages = vec![
            json!({"role": "system", "content": "sys"}),
            json!({"role": "user", "content": "look"}),
        ];
        let mut asked = super::messages_being_answered(&messages);
        let mut images = VecDeque::new();
        for id in ["s1", "s2", "s3", "s4"] {
            messages.extend(tool_step(id, "ok"));
            images.push_back((messages.len(), 1));
            messages.push(json!({"role": "user", "content": [
                {"type": "text", "text": format!("Computer image from tool call {id}")},
                {"type": "image_url", "image_url": {"url": id}},
            ]}));
        }
        // As the reply loop leaves it: only the last two screenshots are held.
        images.drain(..2);

        assert!(super::compact_messages_for_context(&mut messages, &mut asked, &mut images));
        assert_eq!(messages.len(), 11);
        assert!(!json!(messages).to_string().contains("s1"));
        let held = |messages: &[Value], images: &VecDeque<(usize, usize)>| -> Vec<String> {
            images.iter().map(|&(m, p)| messages[m]["content"][p]["image_url"]["url"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(held(&messages, &images), ["s3", "s4"]);
        assert!(super::compact_messages_for_context(&mut messages, &mut asked, &mut images));
        assert!(super::compact_messages_for_context(&mut messages, &mut asked, &mut images));
        assert_eq!(held(&messages, &images), ["s4"]);
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[1]["content"], "look");
    }

    #[test]
    fn auto_compact_keeps_a_request_with_a_picture() {
        let request = json!({"role": "user", "content": [
            {"type": "text", "text": "what is this"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,AQ=="}},
        ]});
        let mut messages = vec![
            json!({"role": "system", "content": "sys"}),
            json!({"role": "user", "content": "earlier"}),
            json!({"role": "assistant", "content": "reply"}),
            request.clone(),
        ];
        let mut asked = super::messages_being_answered(&messages);
        messages.extend(tool_step("s1", "one"));
        messages.extend(tool_step("s2", "two"));
        assert!(trim(&mut messages, &mut asked));
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[1], request);
        assert!(!trim(&mut messages, &mut asked));
        assert_eq!(messages[1], request);
    }

    #[tokio::test]
    async fn auto_compact_keeps_the_request_through_repeated_overflows() {
        // The file read is outside the project, so each read is asked about.
        struct Allow;
        #[async_trait]
        impl Approver for Allow {
            async fn decide(&self, _: apex_core::ProposedAction) -> apex_core::Decision { apex_core::Decision::Approve }
        }
        let path = std::env::temp_dir().join(format!("apex-auto-compact-{}.txt", std::process::id()));
        std::fs::write(&path, "line of the file\n".repeat(400)).unwrap();
        let step = |id: &str| {
            let call = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"type":"function",
                "function":{"name":"read_file","arguments":json!({"path":path}).to_string()}}]}}]});
            (200, format!("data: {call}\n\ndata: [DONE]\n\n"))
        };
        let full = || (400, "this model's maximum context length is 8192 tokens".to_string());
        let script = vec![step("s1"), step("s2"), full(), full(), step("s3"), full(), answer("done")];
        let (bodies, result) = scripted_turn_with_tools("auto-compact", false, script, Some((&Allow, None))).await;
        std::fs::remove_file(&path).unwrap();
        assert_eq!(result.unwrap().text, "done");
        assert_eq!(bodies.len(), 7);

        let results = |body: &Value| -> Vec<(String, bool)> {
            body["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "tool").map(|m| {
                let text = m["content"].as_str().unwrap();
                assert!(text.contains("line of the file"), "{text}");
                (m["tool_call_id"].as_str().unwrap().to_string(), text.contains("truncated automatically"))
            }).collect()
        };
        for (index, body) in bodies.iter().enumerate() {
            let messages = body["messages"].as_array().unwrap();
            assert_eq!(messages[1], json!({"role":"user","content":"What is in this picture?"}), "request {index}");
            assert_eq!(messages.iter().filter(|m| m["role"] == "user").count(), 1, "request {index}");
            let instructions = messages[0]["content"].as_str().unwrap();
            assert_eq!(instructions.matches(TRIMMED_NOTE).count(), usize::from(index >= 3), "request {index}");
        }
        let expected = |list: &[(&str, bool)]| list.iter().map(|(id, cut)| (id.to_string(), *cut)).collect::<Vec<_>>();
        assert_eq!(results(&bodies[2]), expected(&[("s1", false), ("s2", false)]));
        assert_eq!(results(&bodies[3]), expected(&[("s1", true), ("s2", false)]));
        assert_eq!(results(&bodies[4]), expected(&[("s2", false)]));
        assert_eq!(results(&bodies[5]), expected(&[("s2", false), ("s3", false)]));
        assert_eq!(results(&bodies[6]), expected(&[("s2", true), ("s3", false)]));
    }
}

/// Keep this namespace in sync with src/gatewayTelemetry.ts; never contains secrets.
fn gateway_plan_model(base: &str, key: Option<&str>, model: &str) -> String {
    format!("gateway:{}", json!([base.trim().trim_end_matches('/'), key.unwrap_or(""), model]))
}
fn gateway_provider(model: &str) -> Option<apex_core::AgentTool> {
    use apex_core::AgentTool;
    match model.split('/').next()? {
        "claude" => Some(AgentTool::ClaudeCode), "codex" => Some(AgentTool::Codex),
        "muse" => Some(AgentTool::Muse), "grok" => Some(AgentTool::Grok), "gemini" => Some(AgentTool::Gemini), _ => None,
    }
}

#[cfg(test)]
mod cut_off_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A local server answering each POST with the next event stream, and
    /// counting them. Anything else (the model list) is not found.
    async fn serve(streams: Vec<String>) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let mut buffer = [0; 8192];
                // Read the whole request, so closing doesn't reset the reply.
                loop {
                    let n = socket.read(&mut buffer).await.unwrap();
                    bytes.extend_from_slice(&buffer[..n]);
                    let text = String::from_utf8_lossy(&bytes);
                    let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                    let length = head.lines().find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length").then(|| value.trim().parse::<usize>().unwrap())
                    }).unwrap_or(0);
                    if n == 0 || body.len() >= length { break; }
                }
                let (status, body) = if bytes.starts_with(b"POST") {
                    let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    ("200 OK", streams.get(n).cloned().unwrap_or_default())
                } else {
                    ("404 Not Found", String::new())
                };
                socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            }
        });
        (format!("http://{address}/v1"), asked)
    }

    fn events(chunks: &[Value]) -> String {
        chunks.iter().map(|chunk| format!("data: {chunk}\n\n")).collect::<String>() + "data: [DONE]\n\n"
    }

    fn choice(delta: Value, finish: Value) -> Value {
        json!({"choices":[{"delta":delta,"finish_reason":finish}]})
    }

    async fn reply(base_url: &str, tools: bool) -> Reply {
        let config: ParticipantConfig = serde_json::from_value(json!({"id":"cut", "display_name":"Cut", "backend":{
            "kind":"open_ai_compatible", "base_url":base_url, "model":"fixture-cut"
        }})).unwrap();
        let mut bot = OpenAiCompatParticipant::new(config);
        if tools {
            bot = bot.with_tools(&crate::BuildContext::default());
        }
        bot.respond(TurnRequest::default(), &|_| {}).await.unwrap()
    }

    #[tokio::test]
    async fn chat_completions_marks_a_cut_off_reply() {
        for (reason, cut_off) in [("length", CutOff::Length), ("content_filter", CutOff::ContentFilter)] {
            // The usage arrives after, in a chunk with no reason of its own.
            let (url, _) = serve(vec![events(&[
                choice(json!({"content":"half an ans"}), Value::Null),
                choice(json!({}), json!(reason)),
                json!({"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":2}}),
            ])]).await;
            let reply = reply(&url, false).await;
            assert_eq!(reply.text, "half an ans", "the note is added when the chat saves it");
            assert_eq!(reply.cut_off, Some(cut_off));
            assert_eq!(reply.output_tokens, Some(2));
        }
        let (url, _) = serve(vec![events(&[choice(json!({"content":"all of it"}), json!("stop"))])]).await;
        assert_eq!(reply(&url, false).await.cut_off, None);
    }

    #[tokio::test]
    async fn an_empty_cut_off_reply_is_still_marked() {
        let (url, _) = serve(vec![events(&[choice(json!({"reasoning_content":"hmm"}), json!("length"))])]).await;
        let reply = reply(&url, false).await;
        assert_eq!(reply.saved_text(), CutOff::Length.note());
    }

    #[tokio::test]
    async fn tool_calls_from_a_cut_off_answer_are_not_run() {
        let call = json!({"tool_calls":[{"index":0,"id":"a","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"no"}}]});
        let (url, asked) = serve(vec![
            events(&[choice(call, json!("length"))]),
            events(&[choice(json!({"content":"went on"}), json!("stop"))]),
        ]).await;
        let reply = reply(&url, true).await;
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1, "no result was sent back");
        assert_eq!(reply.cut_off, Some(CutOff::Length));
        assert_eq!(reply.text, "");
    }

    /// Local servers can't be reached through the Responses route, so this
    /// drives its stream reader and the helper the reply loop finishes with.
    #[tokio::test]
    async fn responses_marks_a_cut_off_reply() {
        for (reason, cut_off) in [("max_output_tokens", CutOff::Length), ("content_filter", CutOff::ContentFilter)] {
            let incomplete = json!({"type":"response.incomplete","response":{
                "id":"resp","model":"gpt","created_at":1,"status":"incomplete",
                "incomplete_details":{"reason":reason},
                "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"half"}]}]
            }});
            let (url, _) = serve(vec![format!("data: {incomplete}\n\n")]).await;
            let url = format!("{url}/responses");
            let response = reqwest::Client::new().post(&url).send().await.unwrap();
            let streamed = read_stream(response, &url, &mut |_| {}, &mut false).await.unwrap();
            let mut reply = Reply::text(streamed.text.clone());
            assert!(!finish_round(&mut reply, &streamed));
            assert_eq!(reply.text, "half");
            assert_eq!(reply.cut_off, Some(cut_off));
        }
    }
}
