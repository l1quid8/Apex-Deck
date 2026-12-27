//! Models a tool reports for the account it is signed in to.
//!
//! The interface ships with a list of known model names for each tool, but
//! what an account can actually use changes more often than Apex Deck is
//! released. Where a tool keeps its own list on disk, this reads it so the
//! picker shows what that install really offers. [`installed_models`] starts
//! no process and makes no request; [`reported_models`] may also ask the
//! provider. Every failure just means "nothing found".

use std::path::PathBuf;

use apex_core::{AgentTool, ModelChoice};
use serde_json::Value;

/// The models `tool` lists for this computer's account, best first. Empty
/// when the tool keeps no list, has never been run, or the list cannot be
/// read; the interface then falls back to its built-in names.
pub fn installed_models(tool: AgentTool) -> Vec<ModelChoice> {
    match tool {
        AgentTool::Codex => codex_home()
            .and_then(|home| std::fs::read_to_string(home.join("models_cache.json")).ok())
            .map(|text| codex_models_from_cache(&text))
            .unwrap_or_default(),
        AgentTool::Grok => grok_home()
            .and_then(|home| std::fs::read_to_string(home.join("models_cache.json")).ok())
            .map(|text| grok_models_from_cache(&text))
            .unwrap_or_default(),
        AgentTool::Muse => muse_catalogs().iter().flat_map(|text| muse_models_from_catalog(text)).fold(Vec::new(), |mut all, model| {
            if !all.iter().any(|m: &ModelChoice| m.id == model.id) {
                all.push(model);
            }
            all
        }),
        // Claude Code saves only its extra options, not a full list, so
        // [`reported_models`] reads those beside Anthropic's answer. Gemini
        // CLI keeps no list of models on disk.
        AgentTool::ClaudeCode | AgentTool::Gemini => Vec::new(),
    }
}

/// The models `tool` offers this computer's account, for the model picker.
/// Claude Code saves only its extra options on disk, so for Claude this asks
/// Anthropic which models the signed-in account may use, then adds the
/// saved extras (such as a `[1m]` variant). Antigravity is asked with
/// `agy models`. Other tools read their saved list. `path` is the login
/// `PATH` used to find `agy`.
pub async fn reported_models(tool: AgentTool, path: Option<&str>) -> Vec<ModelChoice> {
    match tool {
        AgentTool::ClaudeCode => {}
        AgentTool::Gemini => return agy_models(path).await,
        _ => return installed_models(tool),
    }
    let saved = claude_config()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| claude_models_from_config(&text))
        .unwrap_or_default();
    let mut all = crate::claude_usage::account_models().await;
    for model in saved {
        if !all.iter().any(|m| m.id == model.id) {
            all.push(model);
        }
    }
    all
}

/// Ask Antigravity which models the signed-in account may use, with
/// `agy models`. The answer is kept for ten minutes, and a failed ask returns
/// the last good answer or nothing. The older `gemini` CLI has no way to list
/// models, so it gives nothing and the picker keeps its built-in names.
async fn agy_models(path: Option<&str>) -> Vec<ModelChoice> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    const FRESH: Duration = Duration::from_secs(600);
    static SAVED: Mutex<Option<(Instant, Vec<ModelChoice>)>> = Mutex::new(None);
    if let Some((at, models)) = SAVED.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if at.elapsed() < FRESH {
            return models.clone();
        }
    }
    let program = if std::env::var_os("APEX_GATEWAY_AGY_HOME").is_some() { "agy" } else { crate::presets::resolve_gemini_program(path) };
    if program != "agy" && program != "antigravity" {
        return Vec::new();
    }
    let answer = ask_agy(program, path).await;
    let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    match answer {
        Some(models) => {
            *saved = Some((Instant::now(), models.clone()));
            models
        }
        None => saved.as_ref().map(|(_, models)| models.clone()).unwrap_or_default(),
    }
}

/// Run `agy models` now. `agy` also renews its own sign-in here when that has run out.
pub(crate) async fn ask_agy(program: &str, path: Option<&str>) -> Option<Vec<ModelChoice>> {
    let mut command = tokio::process::Command::new(crate::executable::program(program, path));
    command.arg("models").env("NO_COLOR", "1").env("TERM", "dumb").current_dir(std::env::temp_dir());
    if let Some(path) = path {
        command.env("PATH", path);
    }
    if let Some(home) = std::env::var_os("APEX_GATEWAY_AGY_HOME") {
        command.env("HOME", home);
    }
    command.kill_on_drop(true).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let output = tokio::time::timeout(std::time::Duration::from_secs(15), command.output()).await.ok()?.ok()?;
    if !output.status.success() {
        return None;
    }
    let models = agy_models_from_list(&String::from_utf8_lossy(&output.stdout));
    (!models.is_empty()).then_some(models)
}

/// Read `agy models`: one `id<TAB>name` line per model, with a line per
/// effort level (`gemini-4-argon-high`, "Gemini 4 Argon (High)"). Antigravity
/// also takes the plain id with `--effort`, which is how Deck runs it, so the
/// levels fold into one model that lists them. Lines without a tab, such as
/// "Fetching available models...", are skipped.
pub fn agy_models_from_list(text: &str) -> Vec<ModelChoice> {
    const LEVELS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];
    let mut found: Vec<ModelChoice> = Vec::new();
    for line in text.lines() {
        let Some((id, name)) = line.split_once('\t') else { continue };
        let (id, name) = (id.trim(), name.trim());
        if id.is_empty() || id.contains(char::is_whitespace) {
            continue;
        }
        let level = LEVELS.iter().find(|level| id.len() > level.len() + 1 && id.ends_with(&format!("-{level}")));
        let (base, level) = match level {
            Some(level) => (&id[..id.len() - level.len() - 1], Some(level.to_string())),
            None => (id, None),
        };
        let label = match &level {
            Some(level) => {
                let tail = format!("({level})");
                let lower = name.to_lowercase();
                if lower.ends_with(&tail) { name[..name.len() - tail.len()].trim_end() } else { name }
            }
            None => name,
        };
        let label = Some(label).filter(|l| !l.is_empty() && *l != base).map(str::to_string);
        match found.iter_mut().find(|m| m.id == base) {
            Some(known) => {
                if let Some(level) = level {
                    let efforts = known.efforts.get_or_insert_with(Vec::new);
                    if !efforts.contains(&level) {
                        efforts.push(level);
                    }
                }
            }
            None => found.push(ModelChoice { id: base.to_string(), label, efforts: level.map(|l| vec![l]) }),
        }
    }
    for model in &mut found {
        if let Some(efforts) = model.efforts.as_mut() {
            efforts.sort_by_key(|e| LEVELS.iter().position(|l| l == e));
        }
    }
    found
}

/// The user's home folder. Windows sets `USERPROFILE` and usually no `HOME`,
/// so reading `HOME` alone finds no saved login there.
pub(crate) fn home_dir() -> Option<PathBuf> {
    home_from(|name| std::env::var_os(name))
}

fn home_from(env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    ["HOME", "USERPROFILE"].into_iter().find_map(|name| env(name).filter(|dir| !dir.is_empty())).map(PathBuf::from)
}

/// Claude Code's settings file: `.claude.json` in `$CLAUDE_CONFIG_DIR`, or
/// in the home folder.
pub(crate) fn claude_config() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join(".claude.json"));
    }
    Some(home_dir()?.join(".claude.json"))
}

/// Read the extra model options Claude Code saves for the account in
/// `additionalModelOptionsCache`: entries with a `value` it passes as the
/// model and a `label`. The layout is Claude Code's own, so anything else
/// gives nothing.
pub fn claude_models_from_config(json: &str) -> Vec<ModelChoice> {
    let Ok(root) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let Some(options) = root.get("additionalModelOptionsCache").and_then(Value::as_array) else { return Vec::new() };
    let mut found: Vec<ModelChoice> = Vec::new();
    for option in options {
        let Some(id) = option.get("value").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else { continue };
        if found.iter().any(|m| m.id == id) {
            continue;
        }
        let label = option.get("description").or_else(|| option.get("label")).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty() && *s != id).map(str::to_string);
        found.push(ModelChoice { id: id.to_string(), label, efforts: None });
    }
    found
}

/// Where Muse keeps its data: `$MUSE_HOME`, else `muse` in the XDG data
/// folder, which defaults to `~/.local/share`.
fn muse_home() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("MUSE_HOME").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join("muse"));
    }
    Some(home_dir()?.join(".local/share/muse"))
}

/// The model lists Muse saved, one per provider it has asked.
fn muse_catalogs() -> Vec<String> {
    let Some(dir) = muse_home().map(|home| home.join("model-catalog")) else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();
    files.into_iter().filter_map(|path| std::fs::read_to_string(path).ok()).collect()
}

/// Read a model list Muse saves after asking Meta what the signed-in
/// account may use: `rows` with a `model_id`, a `visibility`, whether it is
/// the default, and the effort tiers it accepts. Hidden rows, such as the
/// `-contributor` twins, are left out. The default comes first, then the
/// newest by release date.
pub fn muse_models_from_catalog(json: &str) -> Vec<ModelChoice> {
    let Ok(root) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let Some(rows) = root.get("rows").and_then(Value::as_array) else { return Vec::new() };
    let mut found: Vec<(bool, String, ModelChoice)> = Vec::new();
    for row in rows {
        let id = row.get("model_id").and_then(Value::as_str).unwrap_or("").trim();
        if id.is_empty() || row.get("visibility").and_then(Value::as_str) != Some("visible") || found.iter().any(|(_, _, m)| m.id == id) {
            continue;
        }
        let label = row
            .get("display_label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != id)
            .map(str::to_string);
        let efforts = row.get("reasoning_effort_variants").and_then(Value::as_array).map(|tiers| {
            tiers.iter().filter_map(|tier| tier.get("tier").and_then(Value::as_str)).map(str::to_string).collect()
        });
        let default = row.get("is_default").and_then(Value::as_bool).unwrap_or(false);
        let released = row.get("release_date").and_then(Value::as_str).unwrap_or("").to_string();
        found.push((default, released, ModelChoice { id: id.to_string(), label, efforts }));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    found.into_iter().map(|(_, _, model)| model).collect()
}

/// How many tokens `model` can take, from Muse's saved list.
pub(crate) fn muse_context_limit(model: &str) -> Option<u64> {
    muse_catalogs().iter().find_map(|text| {
        let root = serde_json::from_str::<Value>(text).ok()?;
        root.get("rows")?
            .as_array()?
            .iter()
            .find(|row| row.get("model_id").and_then(Value::as_str) == Some(model))?
            .get("context_limit")?
            .as_u64()
    })
}

/// Where Codex keeps its settings: `$CODEX_HOME`, or `.codex` in the home
/// folder.
fn codex_home() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CODEX_HOME").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    Some(home_dir()?.join(".codex"))
}

/// What one login file says, read again only when the file has changed. Who is
/// signed in is asked for every few seconds, and Claude's file can be large.
pub(crate) struct LastRead(std::sync::Mutex<Option<(PathBuf, std::time::SystemTime, u64, String)>>);

impl LastRead {
    /// A file changed this recently can change again without its time showing it.
    const SETTLED: std::time::Duration = std::time::Duration::from_secs(3);

    pub(crate) const fn new() -> Self {
        Self(std::sync::Mutex::new(None))
    }

    pub(crate) async fn read(&self, path: &std::path::Path, parse: impl Fn(&str) -> Option<String>) -> std::io::Result<Option<String>> {
        let meta = tokio::fs::metadata(path).await?;
        let (changed, len) = (meta.modified()?, meta.len());
        if let Some((at, when, size, said)) = self.0.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            if at == path && *when == changed && *size == len {
                return Ok(Some(said.clone()));
            }
        }
        let said = parse(&tokio::fs::read_to_string(path).await?);
        let settled = changed.elapsed().is_ok_and(|age| age >= Self::SETTLED);
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = said.clone().filter(|_| settled).map(|said| (path.to_path_buf(), changed, len, said));
        Ok(said)
    }
}

/// The account Codex is signed in to. Empty when its login names none, as
/// with an API key, or is kept outside `auth.json`. `None` when the file is
/// there but can't be read, such as while Codex is writing it.
pub(crate) async fn codex_account() -> Option<String> {
    static LAST: LastRead = LastRead::new();
    match LAST.read(&codex_home()?.join("auth.json"), codex_account_in).await {
        Ok(account) => account,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
        Err(_) => None,
    }
}

fn codex_account_in(login: &str) -> Option<String> {
    let login: Value = serde_json::from_str(login).ok()?;
    Some(login["tokens"]["account_id"].as_str().unwrap_or_default().trim().to_string())
}

/// Where Grok keeps its settings: `$GROK_HOME`, or `.grok` in the home
/// folder.
pub(crate) fn grok_home() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("GROK_HOME").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    Some(home_dir()?.join(".grok"))
}

/// Read the model list Grok saves after it asks the server what the
/// signed-in account may use: a `models` map whose entries have an `info`
/// with an `id`, a display `name`, a `hidden` flag and the effort levels
/// the model accepts. As with Codex, only what is recognised is taken, and
/// models Grok hides are left out. The map is unordered, so the list is put
/// newest first by name: `grok-4.7`, `grok-4.7-build-fast`, `grok-4.6`.
pub fn grok_models_from_cache(json: &str) -> Vec<ModelChoice> {
    let Ok(root) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let Some(models) = root.get("models").and_then(Value::as_object) else { return Vec::new() };

    let mut found: Vec<ModelChoice> = Vec::new();
    for (key, model) in models {
        let info = model.get("info").unwrap_or(&Value::Null);
        let id = info.get("id").and_then(Value::as_str).unwrap_or(key).trim();
        let hidden = info.get("hidden").and_then(Value::as_bool).unwrap_or(false);
        if id.is_empty() || hidden || found.iter().any(|m| m.id == id) {
            continue;
        }
        let label = info
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != id)
            .map(str::to_string);
        let efforts = match info.get("supports_reasoning_effort").and_then(Value::as_bool) {
            Some(false) => Some(Vec::new()),
            _ => info.get("reasoning_efforts").and_then(Value::as_array).map(|levels| {
                let mut out: Vec<String> = Vec::new();
                for level in levels {
                    let name = level.get("id").and_then(Value::as_str).or_else(|| level.as_str());
                    if let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) {
                        if !out.iter().any(|e| e == name) {
                            out.push(name.to_string());
                        }
                    }
                }
                out
            }),
        };
        found.push(ModelChoice { id: id.to_string(), label, efforts });
    }
    found.sort_by(|a, b| newest_first(&a.id, &b.id));
    found
}

/// Higher version numbers first, and a name before its longer variants.
fn newest_first(a: &str, b: &str) -> std::cmp::Ordering {
    match a.chars().zip(b.chars()).find(|(x, y)| x != y) {
        Some((x, y)) => y.cmp(&x),
        None => a.len().cmp(&b.len()),
    }
}

/// Read the model list Codex saves after it asks the server what the
/// signed-in account may use.
///
/// The file is Codex's own and its layout is not a promise, so this takes
/// only what it recognises: a `models` list whose entries have a `slug`,
/// and optionally a display name, a priority, a visibility, and the effort
/// levels the model accepts. Entries Codex hides from its own picker are
/// left out.
pub fn codex_models_from_cache(json: &str) -> Vec<ModelChoice> {
    let Ok(root) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let Some(models) = root.get("models").and_then(Value::as_array) else { return Vec::new() };

    let mut found: Vec<(i64, ModelChoice)> = Vec::new();
    for model in models {
        let Some(id) = model.get("slug").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let visible = model.get("visibility").and_then(Value::as_str).is_none_or(|v| v == "list");
        if !visible || found.iter().any(|(_, m)| m.id == id) {
            continue;
        }
        let label = model
            .get("display_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != id)
            .map(str::to_string);
        // Each level is `{ "effort": "low", ... }`; a bare string is accepted too.
        let efforts = model.get("supported_reasoning_levels").and_then(Value::as_array).map(|levels| {
            let mut out: Vec<String> = Vec::new();
            for level in levels {
                let name = level.get("effort").and_then(Value::as_str).or_else(|| level.as_str());
                if let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) {
                    if !out.iter().any(|e| e == name) {
                        out.push(name.to_string());
                    }
                }
            }
            out
        });
        let priority = model.get("priority").and_then(Value::as_i64).unwrap_or(i64::MAX);
        found.push((priority, ModelChoice { id: id.to_string(), label, efforts }));
    }
    // Codex shows lower priority numbers first. The sort is stable, so
    // entries without one keep the order of the file.
    found.sort_by_key(|(priority, _)| *priority);
    found.into_iter().map(|(_, model)| model).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_login_file_is_read_again_only_when_it_changed() {
        let path = std::env::temp_dir().join(format!("apex-last-read-{}", std::process::id()));
        let write = |text: &str, age: u64| {
            std::fs::write(&path, text).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(age)).unwrap();
        };
        let reads = std::cell::Cell::new(0);
        let parse = |text: &str| { reads.set(reads.get() + 1); Some(text.to_string()) };
        let last = LastRead::new();

        write("first", 60);
        for _ in 0..3 { assert_eq!(last.read(&path, parse).await.unwrap().as_deref(), Some("first")); }
        assert_eq!(reads.get(), 1, "an unchanged file is read once");

        // Just written: it could change again within the same tick, so it is not kept yet.
        write("other", 0);
        for _ in 0..2 { assert_eq!(last.read(&path, parse).await.unwrap().as_deref(), Some("other")); }
        assert_eq!(reads.get(), 3);

        std::fs::remove_file(&path).unwrap();
        assert!(last.read(&path, parse).await.is_err(), "a file that is gone is not answered from the last read");
    }

    #[test]
    fn a_codex_login_names_its_account() {
        assert_eq!(codex_account_in(r#"{"auth_mode":"chatgpt","tokens":{"account_id":"one"}}"#).as_deref(), Some("one"));
        assert_eq!(codex_account_in(r#"{"OPENAI_API_KEY":"k","tokens":null}"#).as_deref(), Some(""));
        assert_eq!(codex_account_in("{\"tokens\":"), None, "still being written");
    }

    #[test]
    fn listed_models_are_read_with_their_names_and_effort_levels() {
        let json = r#"{
            "fetched_at": "2026-10-01T00:00:00Z",
            "models": [
                { "slug": "model-b", "display_name": "Model B", "visibility": "list", "priority": 2,
                  "supported_reasoning_levels": [ { "effort": "low", "description": "Fast" }, { "effort": "high" } ] },
                { "slug": "model-a", "display_name": "model-a", "visibility": "list", "priority": 1,
                  "supported_reasoning_levels": [] },
                { "slug": "internal", "visibility": "hide", "priority": 0 },
                { "slug": "model-b", "visibility": "list" },
                { "display_name": "No slug" }
            ]
        }"#;
        assert_eq!(
            codex_models_from_cache(json),
            vec![
                ModelChoice { id: "model-a".into(), label: None, efforts: Some(vec![]) },
                ModelChoice {
                    id: "model-b".into(),
                    label: Some("Model B".into()),
                    efforts: Some(vec!["low".into(), "high".into()])
                },
            ]
        );
    }

    #[test]
    fn a_minimal_entry_is_kept_and_its_effort_levels_are_unknown() {
        assert_eq!(
            codex_models_from_cache(r#"{"models":[{"slug":"m"}]}"#),
            vec![ModelChoice { id: "m".into(), label: None, efforts: None }]
        );
    }

    #[test]
    fn anything_unreadable_means_no_models() {
        assert!(codex_models_from_cache("").is_empty());
        assert!(codex_models_from_cache("not json").is_empty());
        assert!(codex_models_from_cache(r#"{"models":"nope"}"#).is_empty());
        assert!(codex_models_from_cache(r#"[1,2,3]"#).is_empty());
    }

    #[test]
    fn grok_models_are_read_newest_first_without_hidden_ones() {
        let json = r#"{
            "fetched_at": "2026-10-05T00:00:00Z",
            "models": {
                "grok-4.6": { "info": { "id": "grok-4.6", "name": "Grok 4.6", "hidden": false,
                    "supports_reasoning_effort": true,
                    "reasoning_efforts": [ { "id": "high", "label": "High" }, { "id": "low" } ] } },
                "grok-4.7-fast": { "info": { "id": "grok-4.7-fast", "name": "grok-4.7-fast", "supports_reasoning_effort": false } },
                "secret": { "info": { "id": "secret", "hidden": true } },
                "grok-4.7": {}
            }
        }"#;
        assert_eq!(
            grok_models_from_cache(json),
            vec![
                ModelChoice { id: "grok-4.7".into(), label: None, efforts: None },
                ModelChoice { id: "grok-4.7-fast".into(), label: None, efforts: Some(vec![]) },
                ModelChoice { id: "grok-4.6".into(), label: Some("Grok 4.6".into()), efforts: Some(vec!["high".into(), "low".into()]) },
            ]
        );
        assert!(grok_models_from_cache("not json").is_empty());
        assert!(grok_models_from_cache(r#"{"models":[]}"#).is_empty());
    }

    #[test]
    fn the_home_folder_is_found_on_windows_where_home_is_unset_or_empty() {
        let windows = |name: &str| (name == "USERPROFILE").then(|| "/Users/me".into());
        assert_eq!(home_from(windows), Some(PathBuf::from("/Users/me")));
        let empty = |name: &str| Some(if name == "HOME" { "" } else { "/Users/me" }.into());
        assert_eq!(home_from(empty), Some(PathBuf::from("/Users/me")));
        let both = |name: &str| Some(if name == "HOME" { "/home/me" } else { "/Users/me" }.into());
        assert_eq!(home_from(both), Some(PathBuf::from("/home/me")));
        assert_eq!(home_from(|_| None), None);
    }

    #[test]
    fn tools_without_a_list_on_disk_report_nothing() {
        assert!(installed_models(AgentTool::ClaudeCode).is_empty());
        assert!(installed_models(AgentTool::Gemini).is_empty());
    }

    #[test]
    fn claude_extra_options_are_read_from_its_settings() {
        let json = r#"{"additionalModelOptionsCache":[
            {"value":"claude-fable-5-2[1m]","label":"Fable","description":"Fable 5.2 · Most capable"},
            {"value":"claude-fable-5-2[1m]","label":"again"},
            {"value":"  ","label":"blank"},
            {"value":"claude-x","label":"claude-x"}
        ]}"#;
        assert_eq!(
            claude_models_from_config(json),
            vec![
                ModelChoice { id: "claude-fable-5-2[1m]".into(), label: Some("Fable 5.2 · Most capable".into()), efforts: None },
                ModelChoice { id: "claude-x".into(), label: None, efforts: None },
            ]
        );
        assert!(claude_models_from_config("not json").is_empty());
        assert!(claude_models_from_config(r#"{"additionalModelOptionsCache":{}}"#).is_empty());
    }

    #[test]
    fn agy_effort_lines_fold_into_one_model() {
        let text = "Fetching available models...\n\
gemini-4-argon-medium\tGemini 4 Argon (Medium)\n\
gemini-4-argon-high\tGemini 4 Argon (High)\n\
gemini-4-argon-low\tGemini 4 Argon (Low)\n\
gemini-pro-orchestrator-g1-pro\tOrchestrator (Argon)\n\
claude-opus-5-5-xhigh\tClaude Opus 5.5 (XHigh)\n\
claude-opus-5-5-high\tClaude Opus 5.5 (High)\n\
\tno id\n";
        assert_eq!(
            agy_models_from_list(text),
            vec![
                ModelChoice { id: "gemini-4-argon".into(), label: Some("Gemini 4 Argon".into()), efforts: Some(vec!["low".into(), "medium".into(), "high".into()]) },
                ModelChoice { id: "gemini-pro-orchestrator-g1-pro".into(), label: Some("Orchestrator (Argon)".into()), efforts: None },
                ModelChoice { id: "claude-opus-5-5".into(), label: Some("Claude Opus 5.5".into()), efforts: Some(vec!["high".into(), "xhigh".into()]) },
            ]
        );
        assert!(agy_models_from_list("Error: not signed in").is_empty());
    }

    #[test]
    fn anthropic_model_list_keeps_order_and_names() {
        let body = serde_json::json!({"data":[
            {"id":"claude-mythos-5-2","display_name":"Claude Mythos 5.2"},
            {"id":"claude-opus-5-5","display_name":"claude-opus-5-5"},
            {"id":"claude-mythos-5-2","display_name":"dup"},
            {"display_name":"no id"}
        ]});
        assert_eq!(
            crate::claude_usage::models_from_list(&body),
            vec![
                ModelChoice { id: "claude-mythos-5-2".into(), label: Some("Claude Mythos 5.2".into()), efforts: None },
                ModelChoice { id: "claude-opus-5-5".into(), label: None, efforts: None },
            ]
        );
        assert!(crate::claude_usage::models_from_list(&serde_json::json!({"error":{}})).is_empty());
    }

    #[test]
    fn muse_lists_visible_models_default_first_then_newest() {
        let json = r#"{"schema_version":2,"rows":[
            {"model_id":"muse-spark-1.2","visibility":"visible","is_default":false,"release_date":"2026-08-05","reasoning_effort_variants":[{"tier":"low"},{"tier":"xhigh"}]},
            {"model_id":"muse-wonder-1.0-contributor","visibility":"hidden","is_default":false,"release_date":"2026-10-12"},
            {"model_id":"muse-spark-1.3","display_label":"muse-spark-1.3","visibility":"visible","is_default":false,"release_date":"2026-09-02"},
            {"model_id":"muse-wonder-1.0","visibility":"visible","is_default":true,"release_date":"2026-10-12","reasoning_effort_variants":[{"tier":"minimal"},{"tier":"max"}]}
        ]}"#;
        let models = muse_models_from_catalog(json);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["muse-wonder-1.0", "muse-spark-1.3", "muse-spark-1.2"]);
        assert_eq!(models[0].efforts.as_deref(), Some(&["minimal".to_string(), "max".to_string()][..]));
        assert_eq!(models[1].label, None, "a label that only repeats the id is dropped");
        assert!(muse_models_from_catalog("not json").is_empty());
    }
}
