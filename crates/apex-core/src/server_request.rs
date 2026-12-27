//! Explicit server requests; never changes which servers are enabled.
/// One addressable server, plugin, or app. Aliases are shared by the menu and validation.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ToolServer {
 pub token: String,
 pub label: String,
 pub aliases: Vec<String>,
}
impl From<String> for ToolServer {
 fn from(name: String) -> Self {
  Self { token: name.to_lowercase().split_whitespace().collect::<Vec<_>>().join("-"), label: name.clone(), aliases: vec![name] }
 }
}
impl ToolServer {
 pub fn matches(&self, name: &str) -> bool {
  let key = normalize(name);
  std::iter::once(&self.token).chain(self.aliases.iter()).any(|alias| normalize(alias) == key)
 }
}
pub fn normalize(name: &str) -> String {
 name.to_lowercase().chars().filter(|c| !matches!(c, '-' | '_' | '.') && !c.is_whitespace()).collect()
}
pub fn parse_server_requests(text: &str) -> Vec<String> {
 let chars: Vec<char> = text.chars().collect();
 let mut found = Vec::new(); let mut seen = std::collections::HashSet::new();
 let mut i = 0; let mut delimiter = 0;
 while i < chars.len() {
  // Keep quoted replies informational, including their code delimiters:
  // selected code may contain an unmatched backtick or a logical negation.
  if i == 0 || chars[i - 1] == '\n' {
   let mut start = i;
   while start < chars.len() && matches!(chars[start], ' ' | '\t') { start += 1; }
   if chars.get(start) == Some(&'>') {
    while i < chars.len() && chars[i] != '\n' { i += 1; }
    continue;
   }
  }
  if delimiter == 0 && chars[i] == '\\' { i += 2; continue; }
  if chars[i] == '`' {
   let start = i; while i < chars.len() && chars[i] == '`' { i += 1; }
   let count = i - start;
   if delimiter == 0 { delimiter = count; } else if delimiter == count { delimiter = 0; }
   continue;
  }
  if delimiter == 0 && chars[i] == '!' && (i == 0 || chars[i-1].is_whitespace()) {
   let start = i + 1; let mut end = start;
   while end < chars.len() && (chars[end].is_ascii_alphanumeric() || matches!(chars[end], '.' | '_' | '-')) { end += 1; }
   let name: String = chars[start..end].iter().collect();
   let key = normalize(&name);
   if !key.is_empty() && seen.insert(key) { found.push(name); }
   i = end.max(i+1);
  } else { i += 1; }
 }
 found
}
#[derive(Debug, PartialEq, Eq)]
pub struct Resolved { pub matched: Vec<String>, pub unknown: Vec<String> }
pub fn resolve(names: &[String], known: &[ToolServer]) -> Resolved {
 let mut result = Resolved { matched: vec![], unknown: vec![] };
 for name in names {
  if let Some(server) = known.iter().find(|s| s.matches(name)) {
   if !result.matched.contains(&server.token) { result.matched.push(server.token.clone()); }
  } else { result.unknown.push(name.clone()); }
 }
 result
}

/// Product-facing name for the bundled, host-authorized desktop tools.
pub fn unified_computer_use_server() -> ToolServer {
 ToolServer { token: "unified-computer-use".into(), label: "Unified Computer Use".into(), aliases: vec!["apex-computer".into(), "apex_computer".into()] }
}

pub fn prompt_section(text: &str) -> String {
 let names = parse_server_requests(text);
 if names.is_empty() { return String::new(); }
 let mut section = format!("\nThe user asked you to use these MCP servers, apps, or installed plugins: {}.\n", names.join(", "));
 section.push_str("Resolve each name against your available servers, app connector identities, and installed plugins. For an app, use its tools within codex_apps; for a plugin, follow its available skills and use its associated tools. Do not assume an app or plugin name is a literal MCP server name. If the requested capability is unavailable, tell the user. This request does not enable servers or bypass approvals.\n");
 if names.iter().any(|name| unified_computer_use_server().matches(name)) {
  section.push_str("Unified Computer Use means Deck's bundled native desktop tools under apex-computer. Use those tools for the requested desktop task. ");
  if cfg!(windows) {
   section.push_str("On Windows, use list_apps, then request_app with the returned app id. Apps need the user's approval unless a Full-access turn has Skip prompts on. Respect refusals. Input uses the user's foreground window, pointer and keyboard. ");
  } else {
   section.push_str("For websites, request dev.apexdeck.assistant-browser and use navigate: it is Deck's own background browser, which leaves the user's windows, pointer and focus alone. ");
  }
  section.push_str("If unavailable, ask the user to enable Settings → Machines → Computer use. Existing app permissions, Plan mode and Stop still apply.\n");
 }
 section
}

#[cfg(test)]
mod computer_request_tests {
    use super::*;
    #[test]
    fn explicit_computer_request_resolves_and_names_the_native_tools() {
        let menu = vec![unified_computer_use_server()];
        let names = parse_server_requests("!unified-computer-use open TextEdit");
        assert!(resolve(&names, &menu).unknown.is_empty());
        assert_eq!(resolve(&["apex-computer".into()], &menu).matched, vec!["unified-computer-use"]);
        let prompt = prompt_section("!unified-computer-use open TextEdit");
        assert!(prompt.contains("apex-computer"));
        assert!(prompt.contains("Plan mode and Stop"));
        assert_eq!(prompt.contains("assistant-browser"), !cfg!(windows));
        if cfg!(windows) {
            assert!(prompt.contains("list_apps") && prompt.contains("request_app"));
            assert!(prompt.contains("unless a Full-access turn has Skip prompts on"));
            assert!(prompt.contains("foreground window"));
        }
        assert!(!prompt_section("> !unified-computer-use").contains("apex-computer"));
    }
}
