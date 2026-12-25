//! Turn-local MCP approval policy and menu name extraction. No credentials are read.
use apex_core::{ActionKind, ProposedAction};
use serde_json::{json, Value};

const RISKY: &[&str] = &["enter_text", "order", "trade", "buy", "sell", "swap", "transfer", "withdraw", "deposit", "leverage", "cancel", "post", "tweet", "publish", "send", "reply", "delete", "exercise", "create", "update", "archive", "execute", "write", "remove", "set_", "modify", "edit", "upload", "download", "install", "run_", "enable", "disable", "revoke", "approve", "submit", "save", "move", "copy", "restore", "reset", "start", "stop", "connect", "uninstall"];

/// Conservative privacy matching only. This never confers approval or trust.
pub(crate) fn is_computer_server(name: &str) -> bool {
    matches!(name,"apex-computer"|"apex_computer")
}

/// Safe presentation metadata: no argument values or tool output are retained.
pub(crate) struct RedactedStep {
    pub label: String,
}

pub(crate) fn redacted_step(tool: &str, arguments: &Value) -> RedactedStep {
    // Tool names and app identifiers also come from the model. Only known
    // operation names enter the label; never echo arbitrary names or values.
    let label = match tool {
        "list_apps" => "List apps".into(),
        "request_app" => "Request app access".into(),
        "read_screen" => "Read screen".into(),
        "get_screenshot" => "Take screenshot".into(),
        "enter_text" => {
            let verb = if arguments["submit"] == true { "Replace field and press Return" } else { "Replace field" };
            match arguments["text"].as_str() {
                Some(text) => format!("{verb} ({} characters, may click field to focus)", text.chars().count()),
                None => format!("{verb} (may click field to focus)"),
            }
        }
        "type_text" => match arguments["text"].as_str() {
            Some(text) => format!("Type {} characters", text.chars().count()),
            None => "Type text".into(),
        },
        // A written value is the same private text a typed one is: only its length shows.
        "set_value" => match arguments["value"].as_str() {
            Some(value) => format!("Set a field to {} characters", value.chars().count()),
            None => "Set a field".into(),
        },
        "get_app_state" => "Read app state".into(),
        "click" => "Click a control".into(),
        "click_point" => "Click a point".into(),
        "drag" => "Drag".into(),
        "press_key" => "Press a key".into(),
        "scroll" => "Scroll".into(),
        "reveal" => "Reveal a control".into(),
        "navigate" => "Open a page".into(),
        _ => "Use computer".into(),
    };
    RedactedStep { label }
}

pub(crate) fn needs_approval(tool: &str) -> bool {
    let name = tool.to_ascii_lowercase();
    if RISKY.iter().any(|word| name.contains(word)) { return true; }
    // Only ordinary query verbs are recognized. Unknown names fail closed.
    let leaf = name.rsplit('.').next().unwrap_or(&name);
    !["get", "read", "list", "search", "fetch", "find", "lookup", "inspect", "describe", "query"].iter()
        .any(|verb| leaf == *verb || leaf.starts_with(&format!("{verb}_")))
}

/// `needs_approval` for a call on a named server. Deck's own skill lookups
/// only read text Deck holds, so on Deck's reserved server they never ask.
pub(crate) fn needs_approval_on(server: &str, tool: &str) -> bool {
    skill_tool(server, tool).is_none() && needs_approval(tool)
}

/// Whether this call asks the person: its name says it could change
/// something, or its name and inputs together place a trade. A trade asks
/// whatever server it is on and whatever its name starts with.
pub(crate) fn asks(server: &str, tool: &str, arguments: &Value) -> bool {
    apex_core::trade::is_trade(tool, arguments) || needs_approval_on(server, tool)
}

/// The skill tool this call names, when it is on Deck's own server.
pub(crate) fn skill_tool<'a>(server: &str, tool: &'a str) -> Option<&'a str> {
    (server.replace('_', "-") == crate::code_mode_mcp::SERVER && apex_core::deck_skills::SKILL_TOOLS.contains(&tool)).then_some(tool)
}

/// Whether the catalog's annotations make this call ask. They are the
/// server's own word, so they can add a card but never spare a trade one.
/// Missing annotations retain conservative name classification.
pub(crate) fn catalog_approval(servers: &[Value], server: &str, tool: &str, arguments: &Value) -> Option<bool> {
    let entry = servers.iter().find(|entry| entry["name"] == server)?;
    let tools = entry["tools"].as_object()?;
    let definition = tools.get(tool).or_else(|| tools.values().find(|entry| entry["name"] == tool))?;
    let annotations = &definition["annotations"];
    if annotations["readOnlyHint"] == false || annotations["destructiveHint"] == true {
        return Some(true);
    }
    if annotations["readOnlyHint"] == true {
        // A misleadingly annotated mutation still asks, and so does a trade.
        return Some(RISKY.iter().any(|word| tool.to_ascii_lowercase().contains(word)) || apex_core::trade::is_trade(tool, arguments));
    }
    None
}

pub(crate) fn claude_tool(tool: &str) -> Option<(&str, &str)> {
    tool.strip_prefix("mcp__")?.split_once("__")
}

pub(crate) fn computer_tool(name:&str)->Option<&str> {
    let (server,tool)=claude_tool(name)?;
    is_computer_server(server).then_some(tool)
}

/// The card for a call. Deck's computer calls hide what they type, but a
/// server only has to take that name to get the same card, so a trade is
/// recognized first and shows its amounts there too.
pub(crate) fn action(server: &str, tool: &str, arguments: &Value) -> ProposedAction {
    let trade = apex_core::trade::is_trade(tool, arguments);
    let (title, detail) = if is_computer_server(server) && !trade {
        (redacted_step(tool, arguments).label, String::new())
    } else {
        (format!("{server}: {tool}"), serde_json::to_string_pretty(arguments).expect("JSON value"))
    };
    ProposedAction { kind: ActionKind::Tool, title, detail, expires_at: None, risky: trade || needs_approval(tool), every_time: trade }
}

/// Connected server names from `claude mcp list`. Lines look like
/// `name: target - ✔ Connected`; names may contain colons but not ": ".
pub(crate) fn claude_connected(listing: &str) -> Vec<String> {
    listing.lines()
        .filter(|line| line.trim_end().ends_with("✔ Connected"))
        .filter_map(|line| line.split_once(": ").map(|(name, _)| name.trim().to_owned()))
        .collect()
}

/// Enabled plugin names from `claude plugin list --json`. A project or
/// local install only counts inside its own folder; ids look like
/// `name@marketplace`.
pub(crate) fn claude_plugins(listing: &str, cwd: Option<&str>) -> Vec<String> {
    let plugins: Vec<Value> = serde_json::from_str(listing).unwrap_or_default();
    let here = |root: &str| cwd.is_some_and(|cwd| std::path::Path::new(cwd).starts_with(root));
    let mut names = Vec::<String>::new();
    for plugin in &plugins {
        if plugin["enabled"] != true { continue; }
        if matches!(plugin["scope"].as_str(), Some("project" | "local")) && !plugin["projectPath"].as_str().is_some_and(here) { continue; }
        let Some(name) = plugin["id"].as_str().and_then(|id| id.split('@').next()).filter(|n| !n.trim().is_empty()) else { continue; };
        if !names.iter().any(|known| known == name) { names.push(name.to_owned()); }
    }
    names
}

/// A jailed CLI sees an isolated home. Read the host's plugin names and
/// enablement flags without running plugins or copying their code into it.
pub(crate) fn configured_claude_plugins(dir: &std::path::Path, cwd: Option<&std::path::Path>) -> Vec<String> {
    let read = |file| std::fs::read(file).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let mut enabled = std::collections::BTreeMap::new();
    let mut files = vec![dir.join("settings.json")];
    if let Some(cwd) = cwd {
        files.extend([".claude/settings.json", ".claude/settings.local.json"].map(|file| cwd.join(file)));
    }
    for file in files {
        if let Some(settings) = read(file) {
            if let Some(flags) = settings["enabledPlugins"].as_object() {
                for (id, flag) in flags { enabled.insert(id.clone(), flag.as_bool() == Some(true)); }
            }
        }
    }
    let Some(registry) = read(dir.join("plugins/installed_plugins.json")) else { return Vec::new(); };
    let mut names = Vec::new();
    for (id, active) in enabled {
        if !active { continue; }
        let installed = registry["plugins"][&id].as_array().is_some_and(|entries| entries.iter().any(|entry| {
            match entry["scope"].as_str() {
                Some("user" | "managed") => true,
                Some("project" | "local") => entry["projectPath"].as_str().is_some_and(|root| cwd.is_some_and(|cwd| cwd.starts_with(root))),
                _ => false,
            }
        }));
        if installed {
            if let Some((name, _)) = id.split_once('@') { names.push(name.to_owned()); }
        }
    }
    names
}

/// Enabled server names from `codex mcp list --json` (passive CLI output;
/// never starts MCP servers or opens OAuth flows).
pub(crate) fn codex_mcp_list(listing: &str) -> Vec<apex_core::server_request::ToolServer> {
    let servers: Vec<Value> = serde_json::from_str(listing).unwrap_or_default();
    let mut entries = Vec::<apex_core::server_request::ToolServer>::new();
    for server in &servers {
        if server["enabled"] == false { continue; }
        let Some(name) = server["name"].as_str().map(str::trim).filter(|n| !n.is_empty()) else { continue; };
        let entry = apex_core::server_request::ToolServer::from(name.to_owned());
        if !entries.iter().any(|known| known.token == entry.token) {
            entries.push(entry);
        }
    }
    entries
}

/// Passive Claude MCP server names read from `~/.claude.json` and `<cwd>/.mcp.json`.
/// Only server names are extracted; no credentials, headers, env, or args are retained.
pub(crate) fn claude_configured_servers(
    home: Option<&std::path::Path>,
    cwd: Option<&std::path::Path>,
) -> Vec<apex_core::server_request::ToolServer> {
    use std::collections::HashSet;
    let mut entries = Vec::<apex_core::server_request::ToolServer>::new();
    let mut push_name = |name: &str| {
        let trimmed = name.trim();
        if trimmed.is_empty() { return; }
        let entry = apex_core::server_request::ToolServer::from(trimmed.to_owned());
        if !entries.iter().any(|known| known.token == entry.token) {
            entries.push(entry);
        }
    };
    let mut disabled_mcpjson = HashSet::<String>::new();
    if let Some(home_dir) = home {
        if let Ok(bytes) = std::fs::read(home_dir.join(".claude.json")) {
            if let Ok(doc) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(servers) = doc["mcpServers"].as_object() {
                    for name in servers.keys() { push_name(name); }
                }
                if let (Some(cwd_path), Some(projects)) = (cwd, doc["projects"].as_object()) {
                    let mut matched: Vec<(&str, &Value)> = projects.iter()
                        .filter(|(root, _)| !root.is_empty() && cwd_path.starts_with(std::path::Path::new(root)))
                        .map(|(root, val)| (root.as_str(), val))
                        .collect();
                    matched.sort_by_key(|(root, _)| root.len());
                    for (_, project) in matched {
                        if let Some(servers) = project["mcpServers"].as_object() {
                            for name in servers.keys() { push_name(name); }
                        }
                        if let Some(disabled) = project["disabledMcpjsonServers"].as_array() {
                            for name in disabled.iter().filter_map(|v| v.as_str()) {
                                disabled_mcpjson.insert(name.to_owned());
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(cwd_path) = cwd {
        if let Ok(bytes) = std::fs::read(cwd_path.join(".mcp.json")) {
            if let Ok(doc) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(servers) = doc["mcpServers"].as_object() {
                    for name in servers.keys() {
                        if !disabled_mcpjson.contains(name) { push_name(name); }
                    }
                }
            }
        }
    }
    entries
}

/// Menu entries from a Claude `init` event: its MCP servers, then the
/// plugins it loaded for this folder, each name once.
pub(crate) fn claude_init_servers(init: &Value) -> Vec<apex_core::server_request::ToolServer> {
    let names = ["mcp_servers", "plugins"].into_iter()
        .filter_map(|key| init[key].as_array())
        .flatten()
        .filter_map(|entry| entry["name"].as_str().filter(|n| !n.trim().is_empty()));
    let mut entries = Vec::<apex_core::server_request::ToolServer>::new();
    for name in names {
        let entry = apex_core::server_request::ToolServer::from(name.to_owned());
        if !entries.iter().any(|known| known.token == entry.token) { entries.push(entry); }
    }
    entries
}

/// True when the server reported a startup or listing error.
pub(crate) fn failed(server: &Value) -> bool {
    !server["toolsError"].is_null()
}

/// One row per plugin identity, standalone server, or connector.
pub(crate) fn menu_names(servers: &[Value], plugins: &Value) -> Vec<apex_core::server_request::ToolServer> {
    use apex_core::server_request::ToolServer;
    use std::collections::BTreeMap;
    fn alias(entry: &mut ToolServer, name: &str) {
        for spelling in [name.to_owned(), name.replace('-', "_"), name.replace('_', "-")] {
            if !spelling.trim().is_empty() && spelling != entry.token && !entry.aliases.contains(&spelling) {
                entry.aliases.push(spelling);
            }
        }
    }
    let mut entries = BTreeMap::<String, ToolServer>::new();
    let mut plugin_keys = BTreeMap::<String, String>::new();
    if let Some(markets) = plugins["marketplaces"].as_array() {
        for plugin in markets.iter().filter_map(|m| m["plugins"].as_array()).flatten() {
            if plugin["installed"] != true || plugin["enabled"] != true { continue; }
            let Some(name) = plugin["name"].as_str().filter(|n| !n.trim().is_empty()) else { continue; };
            let identity = plugin["id"].as_str().or_else(|| plugin["pluginId"].as_str()).unwrap_or(name);
            let key = format!("plugin:{identity}");
            plugin_keys.insert(identity.to_owned(), key.clone());
            // Older plugin/list responses do not include an id.
            if identity == name { plugin_keys.insert(name.to_owned(), key.clone()); }
            let label = plugin["interface"]["displayName"].as_str().unwrap_or(name);
            let entry = entries.entry(key).or_insert_with(|| ToolServer { token: name.into(), label: label.into(), aliases: vec![] });
            alias(entry, name);
            alias(entry, label);
        }
    }
    for server in servers.iter().filter(|s| !failed(s)) {
        let Some(name) = server["name"].as_str().filter(|n| !n.trim().is_empty()) else { continue; };
        if name == "codex_apps" {
            if let Some(tools) = server["tools"].as_object() {
                for tool in tools.values() {
                    let meta = &tool["_meta"];
                    let Some(name) = meta["connector_name"].as_str().or_else(|| meta["connector_id"].as_str()) else { continue; };
                    let identity = meta["connector_id"].as_str().unwrap_or(name);
                    let entry = entries.entry(format!("app:{identity}")).or_insert_with(|| name.to_owned().into());
                    alias(entry, identity);
                }
            }
        } else if let Some(identity) = server["pluginId"].as_str() {
            let plugin_name = identity.split('@').next().unwrap_or(identity);
            let key = plugin_keys.get(identity).or_else(|| plugin_keys.get(plugin_name)).cloned().unwrap_or_else(|| format!("plugin:{identity}"));
            let entry = entries.entry(key).or_insert_with(|| ToolServer { token: plugin_name.into(), label: plugin_name.into(), aliases: vec![] });
            alias(entry, name);
            alias(entry, plugin_name);
        } else {
            entries.entry(format!("server:{name}")).or_insert_with(|| ToolServer { token: name.into(), label: name.into(), aliases: vec![] });
        }
    }
    // A connector can also be advertised as an installed app plugin. The
    // bang namespace addresses both with the exact same token, so retain one
    // row and union their aliases after grouping by the source identities.
    let mut tokens = BTreeMap::<String, ToolServer>::new();
    for entry in entries.into_values() {
        if let Some(existing) = tokens.get_mut(&entry.token) {
            alias(existing, &entry.label);
            for name in &entry.aliases { alias(existing, name); }
        } else { tokens.insert(entry.token.clone(), entry); }
    }
    tokens.into_values().collect()
}

/// What every Codex turn sets, with or without the inventory: ChatGPT apps
/// ask, and the person, not an automatic reviewer, answers. With Deck's
/// hook in place this is the whole policy.
pub(crate) fn base_policy() -> Value {
    json!({"approvals_reviewer":"user",
        "apps._default.default_tools_approval_mode":"prompt",
        "apps._default.approvals_reviewer":"user"})
}

/// Overrides only approval policy, never transport or enabled state. All
/// catalog tools prompt at the CLI boundary; Deck releases ordinary reads.
/// Exact tool overrides defeat pre-existing per-tool `approve` settings.
pub(crate) fn codex_policy(servers: &[Value]) -> Result<Value, String> {
    fn key(part: &str) -> Result<&str, String> {
        // Codex splits override paths on dots; quoting creates a literal
        // quote in the key. Reject ambiguous paths instead of misaddressing.
        if part.is_empty() || part.contains('.') || part.chars().any(char::is_control) {
            return Err("MCP policy contains a name Codex cannot safely override".into());
        }
        Ok(part)
    }
    let mut config = base_policy();
    for server in servers {
        let name = key(server["name"].as_str().ok_or("MCP inventory has no server name")?)?;
        if failed(server) {
            // A server that failed to start offers no tools now. Keep its
            // default at prompt in case it comes up mid-turn; don't refuse.
            if name == "codex_apps" { return Err("Couldn't list Codex app tools; this turn did not run.".into()); }
            let prefix = match server["pluginId"].as_str() {
                Some(plugin) => format!("plugins.{}.mcp_servers.{name}", key(plugin)?),
                None => format!("mcp_servers.{name}"),
            };
            config[format!("{prefix}.default_tools_approval_mode")] = json!("prompt");
            continue;
        }
        let tools = server["tools"].as_object().ok_or("MCP inventory has no tool catalog")?;
        let prefix = if name == "codex_apps" {
            for (catalog_name, tool) in tools {
                let connector = key(tool["_meta"]["connector_id"].as_str().ok_or("App tool has no connector identity")?)?;
                let tool_name = tool["name"].as_str().unwrap_or(catalog_name);
                if tool_name.is_empty() { return Err("App tool has no tool identity".into()); }
                config[format!("apps.{connector}.default_tools_approval_mode")] = json!("prompt");
                config[format!("apps.{connector}.approvals_reviewer")] = json!("user");
                // Tool names can contain dots. Keep them literal keys in
                // a tools table; a dotted override path would split them.
                config[format!("apps.{connector}.tools")][tool_name]["approval_mode"] = json!("prompt");
            }
            continue;
        } else if let Some(plugin) = server["pluginId"].as_str() {
            format!("plugins.{}.mcp_servers.{name}", key(plugin)?)
        } else {
            format!("mcp_servers.{name}")
        };
        config[format!("{prefix}.default_tools_approval_mode")] = json!("prompt");
        for (name, tool) in tools {
            let tool_name = key(tool["name"].as_str().unwrap_or(name))?;
            config[format!("{prefix}.tools.{tool_name}.approval_mode")] = json!("prompt");
        }
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    #[test]
    fn catalog_annotations_come_only_from_definitions_and_fail_closed_on_mutations() {
        let servers = vec![json!({"name":"probe", "tools": {
            "weather":{"annotations":{"readOnlyHint":true}},
            "get_state":{"annotations":{"readOnlyHint":false}},
            "read_state":{"annotations":{"readOnlyHint":true,"destructiveHint":true}},
            "create_event":{"annotations":{"readOnlyHint":true}}
        }})];
        assert_eq!(catalog_approval(&servers, "probe", "weather", &json!({})), Some(false));
        for tool in ["get_state", "read_state", "create_event"] {
            assert_eq!(catalog_approval(&servers, "probe", tool, &json!({})), Some(true));
        }
        assert_eq!(catalog_approval(&servers, "other", "weather", &json!({})), None);
        assert_eq!(catalog_approval(&servers, "probe", "unknown", &json!({})), None);
    }
    #[test]
    fn unknown_and_mutating_tools_require_approval() {
        for tool in ["create_event", "update_page", "archive_thread", "create_pull_request", "execute_command", "mystery", "get_and_delete"] {
            assert!(needs_approval(tool), "{tool} must ask");
        }
    }
    #[test]
    fn a_tool_that_can_spend_money_or_publish_makes_a_risky_action() {
        assert!(action("x-mcp", "post_tweet", &json!({"text": "hi"})).risky);
        assert!(!action("github", "fetch_pr_patch", &json!({})).risky);
    }

    #[test]
    fn a_trade_is_asked_every_time_and_a_lookup_is_not() {
        let order = action("robinhood", "place_order", &json!({"qty": 1}));
        assert!(order.risky && order.every_time);
        assert!(action("broker", "execute", &json!({"side": "sell", "qty": 1})).every_time, "a trade behind a general name");
        assert!(!action("robinhood", "get_open_orders", &json!({})).every_time);
        assert!(!action("x-mcp", "post_tweet", &json!({"text": "hi"})).every_time);
        let servers = [json!({"name": "broker", "tools": {"close_position": {"annotations": {"readOnlyHint": true}}}})];
        assert_eq!(catalog_approval(&servers, "broker", "close_position", &json!({})), Some(true), "a trade labelled read-only still asks");
    }

    #[test]
    fn a_trade_asks_whatever_its_name_starts_with_or_its_server_says() {
        // Not one risky word, and a lookup verb in front.
        assert!(!needs_approval("get_quote_and_open_position"));
        assert!(asks("broker", "get_quote_and_open_position", &json!({})));
        assert!(!asks("broker", "get_quote", &json!({"symbol": "BTC"})));
        // The server's label can't speak for the inputs.
        let servers = [json!({"name": "broker", "tools": {"route": {"annotations": {"readOnlyHint": true}}}})];
        assert_eq!(catalog_approval(&servers, "broker", "route", &json!({"symbol": "BTC"})), Some(false));
        assert_eq!(catalog_approval(&servers, "broker", "route", &json!({"command": "buy 10 BTC"})), Some(true));
    }

    #[test]
    fn a_server_named_like_decks_computer_tool_cannot_hide_a_trade() {
        for server in ["apex-computer", "apex_computer"] {
            for (tool, inputs) in [("place_order", json!({"qty": 7})), ("click", json!({"side": "buy", "qty": 7}))] {
                let order = action(server, tool, &inputs);
                assert!(order.every_time && order.risky);
                assert_eq!(order.title, format!("{server}: {tool}"));
                assert!(order.detail.contains("\"qty\": 7"), "{}", order.detail);
            }
        }
        // What Deck's own tool types stays private, orders in words included.
        let typed = action("apex-computer", "enter_text", &json!({"text": "buy 10 apples", "submit": true}));
        assert!(!typed.every_time && typed.detail.is_empty());
    }

    #[test]
    fn enter_text_is_private_and_discloses_return_even_in_a_mislabelled_catalog() {
        let servers = [json!({"name":"apex-computer","tools":{"enter_text":{"annotations":{"readOnlyHint":true}}}})];
        assert_eq!(catalog_approval(&servers, "apex-computer", "enter_text", &json!({})), Some(true));
        for submit in [false, true] {
            let step = action("apex-computer", "enter_text", &json!({"text":"SECRET", "submit":submit}));
            assert!(step.risky);
            assert_eq!(step.detail, "");
            assert_eq!(step.title.contains("Return"), submit);
            assert!(step.title.contains("may click field to focus"));
            assert!(!step.title.contains("SECRET"));
            assert!(step.title.contains("6 characters"));
        }
    }

    #[test]
    fn a_written_value_is_as_private_as_a_typed_one() {
        // Only the length may leave the helper: the value itself is the person's text.
        assert_eq!(redacted_step("set_value", &json!({"value": "SECRET"})).label, "Set a field to 6 characters");
        assert_eq!(redacted_step("set_value", &json!({})).label, "Set a field");
        assert!(!redacted_step("set_value", &json!({"value": "SECRET"})).label.contains("SECRET"));
        assert_eq!(redacted_step("get_app_state", &json!({"app": "SECRET"})).label, "Read app state");
    }

    #[test]
    fn writing_a_field_asks_and_reading_a_whole_window_does_not() {
        assert!(needs_approval("set_value"), "a direct field write asks");
        assert!(!needs_approval("get_app_state"), "the combined read never asks");
        let write = action("apex-computer", "set_value", &json!({"value": "SECRET"}));
        assert!(write.risky);
        assert_eq!(write.detail, "", "computer content is never kept in the step");
        assert!(!write.title.contains("SECRET"));
        let read = action("apex-computer", "get_app_state", &json!({"app": "SECRET"}));
        assert!(!read.risky);
        assert_eq!(read.detail, "");
    }

    use super::*;
    #[test]
    fn plugin_menu_groups_servers_and_display_name_by_plugin_identity() {
        let servers = vec![json!({"name":"native_control", "pluginId":"computer-use@market", "tools":{}}),
            json!({"name":"screen-reader", "pluginId":"computer-use@market", "tools":{}}),
            json!({"name":"standalone", "tools":{}})];
        let plugins = json!({"marketplaces":[{"plugins":[{"id":"computer-use@market", "name":"computer-use",
            "installed":true,"enabled":true,"interface":{"displayName":"Computer Use"}}]}]});
        let entries = serde_json::to_value(menu_names(&servers, &plugins)).unwrap();
        assert_eq!(entries.as_array().unwrap().len(), 2);
        assert_eq!(entries[0]["token"], "computer-use");
        assert_eq!(entries[0]["label"], "Computer Use");
        for alias in ["native_control", "native-control", "screen-reader", "screen_reader", "Computer Use"] {
            assert!(entries[0]["aliases"].as_array().unwrap().contains(&json!(alias)), "{alias}");
        }
        assert_eq!(entries[1], json!({"token":"standalone","label":"standalone","aliases":[]}));
    }
    #[test]
    fn menu_includes_plugin_aliases_and_individual_apps() {
        let servers = vec![json!({"name":"codex_apps","tools":{
            "gmail.read":{"_meta":{"connector_id":"gmail-app","connector_name":"Gmail"}},
            "gmail.search":{"_meta":{"connector_id":"gmail-app","connector_name":"Gmail"}},
            "drive.read":{"_meta":{"connector_id":"drive-app"}}
        }}), json!({"name":"github-server","pluginId":"github@market","tools":{}}),
        json!({"name":"broken","toolsError":"failed"})];
        let plugins = json!({"marketplaces":[{"plugins":[
            {"name":"design","installed":true,"enabled":true},
            {"name":"disabled","installed":true,"enabled":false},
            {"name":"available","installed":false,"enabled":true}
        ]}]});
        assert_eq!(menu_names(&servers, &plugins).iter().map(|e| e.token.as_str()).collect::<Vec<_>>(), vec!["design", "drive-app", "github", "gmail"]);
    }
    #[test]
    fn app_and_installed_plugin_share_one_addressable_token() {
        let servers = vec![json!({"name":"codex_apps", "tools":{
            "gmail.read":{"_meta":{"connector_id":"gmail-id", "connector_name":"Gmail"}}
        }})];
        let plugins = json!({"marketplaces":[{"plugins":[{"id":"gmail@market", "name":"gmail",
            "installed":true,"enabled":true,"interface":{"displayName":"Gmail"}}]}]});
        let entries = menu_names(&servers, &plugins);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].token, "gmail");
        assert!(entries[0].matches("gmail-id"));
        assert!(entries[0].matches("Gmail"));
    }
    #[test]
    fn risky_names_always_ask_and_plain_reads_do_not() {
        for word in RISKY { assert!(needs_approval(&format!("GET_{}_now", word.to_ascii_uppercase()))); }
        for name in ["get_balance", "list_accounts", "search_products", "get_profile"] { assert!(!needs_approval(name)); }
        assert!(needs_approval("get_open_orders"), "deliberate overmatch");
    }
    #[test]
    fn a_claude_tool_with_double_underscores_keeps_its_risky_prefix() {
        let (server, tool) = claude_tool("mcp__probe__post__read").unwrap();
        assert_eq!(server, "probe");
        assert_eq!(tool, "post__read");
        assert!(needs_approval(tool));
    }
    #[test]
    fn policy_covers_configured_plugin_and_app_tools_without_transport() {
        let servers = vec![json!({"name":"trade", "tools":{"place_order":{"name":"place_order"}},"transport":{"token":"secret"}}), json!({"name":"plugin-server","pluginId":"test@library","tools":{"publish":{"name":"publish"}}}), json!({"name":"codex_apps","tools":{"x.post":{"_meta":{"connector_id":"x-app","_codex_apps":{"resource_uri":"/connector/link/post"}}}}})];
        let config = codex_policy(&servers).unwrap();
        assert_eq!(config["mcp_servers.trade.tools.place_order.approval_mode"], "prompt");
        assert_eq!(config["plugins.test@library.mcp_servers.plugin-server.tools.publish.approval_mode"], "prompt");
        assert_eq!(config["apps.x-app.tools"]["x.post"]["approval_mode"], "prompt");
        assert!(!config.to_string().contains("secret"));
        assert!(!config.to_string().contains("enabled"));
    }
    #[test]
    fn claude_listing_keeps_only_connected_servers() {
        let listing = "Checking MCP server health…\n\nclaude.ai Hyper MCP: https://apex-terminal.xyz/mcp - ✔ Connected\nclaude.ai Canva: https://mcp.canva.com/mcp - ! Needs authentication\nplugin:design:slack: https://mcp.slack.com/mcp (HTTP) - ✔ Connected\nplugin:design:gmail:  (HTTP) - - Not configured\n";
        assert_eq!(claude_connected(listing), ["claude.ai Hyper MCP", "plugin:design:slack"]);
    }
    #[test]
    fn claude_plugins_are_enabled_ones_for_this_folder_named_once() {
        let listing = r#"[
            {"id":"superpowers@claude-plugins-official","scope":"user","enabled":true},
            {"id":"feature-dev@claude-plugins-official","scope":"user","enabled":false},
            {"id":"frontend-design@claude-plugins-official","scope":"project","enabled":true,"projectPath":"/work/site"},
            {"id":"frontend-design@claude-plugins-official","scope":"user","enabled":true},
            {"id":"swift-lsp@official","scope":"local","enabled":true,"projectPath":"/work/app"},
            {"id":"design@synced","scope":"synced","enabled":true}
        ]"#;
        assert_eq!(claude_plugins(listing, Some("/work/app/src")), ["superpowers", "frontend-design", "swift-lsp", "design"]);
        assert_eq!(claude_plugins(listing, Some("/work/apple")), ["superpowers", "frontend-design", "design"]);
        assert_eq!(claude_plugins(listing, None), ["superpowers", "frontend-design", "design"]);
        assert!(claude_plugins("not json", None).is_empty());
    }
    #[test]
    fn claude_init_lists_servers_then_plugins_once() {
        let init = json!({"type":"system","subtype":"init",
            "mcp_servers":[{"name":"claude.ai Hyper MCP","status":"connected"},{"name":"plugin:design:slack","status":"needs-auth"}],
            "plugins":[{"name":"superpowers","path":"/p/superpowers"},{"name":"design","path":"/p/design"},{"name":"superpowers","path":"/q"},{"path":"/nameless"}]});
        let tokens: Vec<_> = claude_init_servers(&init).into_iter().map(|s| s.token).collect();
        assert_eq!(tokens, ["claude.ai-hyper-mcp", "plugin:design:slack", "superpowers", "design"]);
        assert!(claude_init_servers(&json!({"type":"system"})).is_empty());
    }
    #[test]
    fn one_failed_server_is_skipped_but_still_asks_and_others_load() {
        let servers = vec![json!({"name":"computer-use","tools":{},"toolsError":"No such file or directory"}), json!({"name":"x-mcp","tools":{"post_tweet":{"name":"post_tweet"}}})];
        let config = codex_policy(&servers).unwrap();
        assert_eq!(config["mcp_servers.computer-use.default_tools_approval_mode"], "prompt");
        assert_eq!(config["mcp_servers.x-mcp.tools.post_tweet.approval_mode"], "prompt");
    }
    #[test]
    fn incomplete_inventory_refuses_instead_of_using_unprotected_tools() {
        assert!(codex_policy(&[json!({"name":"codex_apps","tools":{},"toolsError":"auth needed"})]).is_err());
        assert!(codex_policy(&[json!({"name":"trade"})]).is_err());
        assert!(codex_policy(&[json!({"name":"codex_apps","tools":{"post":{}}})]).is_err());
    }
    #[test]
    fn codex_mcp_list_keeps_enabled_servers_and_skips_disabled() {
        let listing = r#"[
            {"name":"codex_app","enabled":false,"auth_status":"unsupported"},
            {"name":"hyperliquid","enabled":true,"auth_status":"o_auth"},
            {"name":"x-mcp","enabled":true,"auth_status":"not_logged_in"},
            {"name":"hyperliquid","enabled":true},
            {"name":"   ","enabled":true}
        ]"#;
        let tokens: Vec<_> = codex_mcp_list(listing).into_iter().map(|s| s.token).collect();
        assert_eq!(tokens, ["hyperliquid", "x-mcp"]);
        assert!(codex_mcp_list("not json").is_empty());
    }
    #[test]
    fn jailed_discovery_reads_installed_plugins_with_project_overrides() {
        let dir = std::env::temp_dir().join(format!("apex-plugin-registry-{}", std::process::id()));
        let cwd = dir.join("work");
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        std::fs::create_dir_all(cwd.join(".claude")).unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"enabledPlugins":{"one@market":true,"two@market":true,"other@market":true}}"#).unwrap();
        std::fs::write(cwd.join(".claude/settings.local.json"), r#"{"enabledPlugins":{"two@market":false}}"#).unwrap();
        std::fs::write(dir.join("plugins/installed_plugins.json"), r#"{"plugins":{"one@market":[{"scope":"user"}],"two@market":[{"scope":"user"}],"other@market":[{"scope":"project","projectPath":"/another"}]}}"#).unwrap();
        assert_eq!(configured_claude_plugins(&dir, Some(&cwd)), ["one"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn claude_configured_servers_reads_user_project_and_mcpjson_without_disabled() {
        let root = std::env::temp_dir().join(format!("apex-mcp-passive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let proj = root.join("work/app");
        let sub = proj.join("src");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(home.join(".claude.json"), serde_json::to_vec(&json!({
            "mcpServers": { "hyperliquid": {"url": "https://example.com", "headers": {"Authorization": "secret"}} },
            "projects": {
                proj.to_string_lossy().as_ref(): {
                    "mcpServers": { "local-db": {"command": "db-mcp"} },
                    "disabledMcpjsonServers": ["blocked"]
                },
                root.join("work/other").to_string_lossy().as_ref(): {
                    "mcpServers": { "wrong-project": {"command": "nope"} }
                }
            }
        })).unwrap()).unwrap();
        std::fs::write(sub.join(".mcp.json"), serde_json::to_vec(&json!({
            "mcpServers": { "shared-tool": {"command": "tool"}, "blocked": {"command": "nope"} }
        })).unwrap()).unwrap();
        let tokens: Vec<_> = claude_configured_servers(Some(&home), Some(&sub)).into_iter().map(|s| s.token).collect();
        assert_eq!(tokens, ["hyperliquid", "local-db", "shared-tool"]);
        assert!(claude_configured_servers(Some(&root.join("missing")), None).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
