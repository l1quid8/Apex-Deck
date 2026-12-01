//! The effective, non-serializable authority for one broker-admitted print turn.
use crate::{Access, Backend};
use globset::{GlobBuilder, GlobMatcher};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct PrintScope {
    folder: Option<std::path::PathBuf>,
    full: bool,
    edits: Vec<GlobMatcher>,
    commands: Vec<Vec<String>>,
}

impl PrintScope {
    pub fn parse(rules: &[String]) -> Result<Self, String> {
        if rules.is_empty() || rules.len() > 64 {
            return Err("Choose between 1 and 64 grant rules.".into());
        }
        let mut scope = Self {
            folder: None,
            full: false,
            edits: Vec::new(),
            commands: Vec::new(),
        };
        for rule in rules {
            if rule.len() > 1024 || rule.chars().any(char::is_control) {
                return Err("Invalid grant rule.".into());
            }
            if rule == "full" && rules.len() == 1 {
                scope.full = true;
            } else if let Some(pattern) = rule.strip_prefix("edit:") {
                if pattern.trim() != pattern
                    || pattern == "**"
                    || pattern
                        .split('/')
                        .any(|c| c.is_empty() || c == "." || c == "..")
                    || pattern.contains(['\\', ':', '{', '}'])
                {
                    return Err(
                        "Edit globs must be relative paths without traversal or a bare **.".into(),
                    );
                }
                let glob = GlobBuilder::new(pattern)
                    .literal_separator(true)
                    .build()
                    .map_err(|e| format!("Invalid edit glob: {e}"))?;
                scope.edits.push(glob.compile_matcher());
            } else if let Some(command) = rule.strip_prefix("run:") {
                let argv =
                    shell_words::split(command).map_err(|_| "Invalid quoting in run rule.")?;
                if !Self::literal_argv(&argv)
                    || command.contains(['|', '&', ';', '<', '>', '$', '`', '\\'])
                {
                    return Err("Run rules require a literal executable and arguments, without shell syntax.".into());
                }
                scope.commands.push(argv);
            } else {
                return Err("Use edit:<glob>, run:<argv>, or full on its own.".into());
            }
        }
        Ok(scope)
    }

    fn literal_argv(argv: &[String]) -> bool {
        let Some(program) = argv.first() else {
            return false;
        };
        !program.is_empty()
            && !program.starts_with(['.', '-'])
            && program
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            && !matches!(
                program.to_ascii_lowercase().as_str(),
                "sh" | "bash"
                    | "zsh"
                    | "ksh"
                    | "dash"
                    | "fish"
                    | "csh"
                    | "tcsh"
                    | "cmd"
                    | "cmd.exe"
                    | "powershell"
                    | "powershell.exe"
                    | "pwsh"
                    | "pwsh.exe"
                    | "env"
            )
            && argv.iter().all(|arg| {
                !arg.chars().any(char::is_control)
                    && !arg.contains(['|', '&', ';', '<', '>', '$', '`', '\\'])
            })
    }

    pub fn in_folder(mut self, folder: std::path::PathBuf) -> Self {
        self.folder = Some(folder);
        self
    }
    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }
    pub fn has_edits(&self) -> bool {
        !self.edits.is_empty()
    }
    pub fn has_commands(&self) -> bool {
        !self.commands.is_empty()
    }
    pub fn rules(&self) -> Vec<String> {
        if self.full {
            return vec!["full".into()];
        }
        self.edits
            .iter()
            .map(|g| format!("edit:{}", g.glob()))
            .chain(
                self.commands
                    .iter()
                    .map(|args| format!("run:{}", shell_words::join(args))),
            )
            .collect()
    }
    pub fn is_full(&self) -> bool {
        self.full
    }
    pub fn access(&self) -> Access {
        if self.full {
            Access::Full
        } else {
            Access::Ask
        }
    }
    /// The direct argv runner must also fit the profile's execution boundary.
    /// Linux Ask commands use a provider jail which this runner cannot reproduce.
    pub fn profile_allows_run(ceiling: Access) -> bool {
        ceiling == Access::Full || (ceiling == Access::Ask && !cfg!(target_os = "linux"))
    }

    pub fn within_profile(&self, ceiling: Access) -> bool {
        match ceiling {
            Access::Read => false,
            Access::Ask => !self.full && (!self.has_commands() || Self::profile_allows_run(ceiling)),
            Access::Edits => !self.full && self.commands.is_empty(),
            Access::Full => true,
        }
    }
    pub fn supports_narrow(backend: &Backend) -> bool {
        // Native processes do their own dispatch. A native permission prompt is
        // insufficient evidence that all of the provider's tools are mediated.
        matches!(
            backend,
            Backend::OpenAiCompatible { .. } | Backend::Scripted { .. }
        )
    }
    pub fn supports_run(backend: &Backend) -> bool {
        cfg!(unix) && Self::supports_narrow(backend)
    }
    pub fn supports_full(backend: &Backend) -> bool {
        cfg!(unix)
            && (Self::supports_narrow(backend)
                || matches!(
                    backend,
                    Backend::Agent {
                        tool: crate::AgentTool::ClaudeCode,
                        ..
                    }
                ))
    }
    pub fn supports(&self, backend: &Backend) -> bool {
        if self.full {
            Self::supports_full(backend)
        } else {
            (cfg!(unix) || !self.has_commands()) && Self::supports_narrow(backend)
        }
    }
    pub fn allows_edit(&self, relative: &str) -> bool {
        !relative.contains(['\\', ':', '\0'])
            && relative
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..")
            && self
                .edits
                .iter()
                .any(|glob| glob.is_match(Path::new(relative)))
    }
    pub fn allows_argv(&self, argv: &[String]) -> bool {
        self.commands.iter().any(|approved| approved == argv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_rules_before_any_grant_is_issued() {
        for text in [
            "edit:**",
            "edit:",
            "edit:/tmp/*",
            "edit:src/../*",
            "edit:src/[",
            "edit:C:/x",
            "run:sh -c whoami",
            "run:npm test | head",
            "run:npm test >log",
            "run:",
            "run:./tool",
        ] {
            assert!(PrintScope::parse(&[text.into()]).is_err(), "{text}");
        }
        let scoped = PrintScope::parse(&["edit:src/*.rs".into(), "run:npm test".into()]).unwrap();
        assert!(scoped.allows_edit("src/lib.rs"));
        assert!(!scoped.allows_edit("src/nested/lib.rs"));
        assert!(!scoped.allows_edit("src/../outside.rs"));
        assert!(scoped.allows_argv(&["npm".into(), "test".into()]));
        assert!(!scoped.allows_argv(&["npm".into(), "test".into(), "--extra".into()]));
        assert!(!scoped.within_profile(Access::Edits));
        assert!(scoped.within_profile(Access::Full));
    }
}
