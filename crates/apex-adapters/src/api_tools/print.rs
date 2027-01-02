//! The positive tool allowlist for a narrow signed grant. No other dispatcher
//! (MCP, Code Mode, the shell, etc.) is consulted for such a turn.
use super::*;
use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path};

pub(super) fn definitions(scope: &apex_core::PrintScope, mut defs: Vec<Value>) -> Vec<Value> {
    defs.retain(|t| match t["function"]["name"].as_str() {
        Some("read_file" | "list_dir") => true,
        Some("write_file" | "edit_file") => scope.has_edits(),
        _ => false,
    });
    for def in &mut defs {
        if def["function"]["name"] == "write_file" {
            def["function"]["description"] = json!("Create or replace a text file in an existing directory.");
        }
        def["function"]["parameters"]["properties"]["path"]["description"] = json!("A path relative to the signed folder.");
    }
    if scope.has_commands() {
        defs.push(tool("run_command", "Run an exact approved argv in the folder.", object(json!({
            "argv":{"type":"array","items":{"type":"string"}}, "timeout_seconds":{"type":"integer"}
        }), &["argv"])));
    }
    defs
}

/// Open each component relative to its already-open parent. A changed link
/// never redirects a subsequent read, write or command into another folder.
pub(crate) fn folder(path: &Path) -> io::Result<Dir> {
    if !path.is_absolute() {
        return Err(io::Error::other("Missing absolute grant folder."));
    }
    let mut base = std::path::PathBuf::new();
    let mut components = path.components().peekable();
    while matches!(
        components.peek(),
        Some(Component::Prefix(_) | Component::RootDir)
    ) {
        base.push(components.next().unwrap().as_os_str());
    }
    let mut dir = Dir::open_ambient_dir(base, cap_std::ambient_authority())?;
    for c in components {
        match c {
            Component::Normal(name) => dir = dir.open_dir_nofollow(name)?,
            _ => return Err(io::Error::other("Invalid grant folder.")),
        }
    }
    Ok(dir)
}

fn relative(path: &str) -> bool {
    !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.ends_with([' ', '.']) && part != "..")
}

/// Prevent short names, case-folding and Unicode normalization from selecting
/// a different directory entry than the one matched by the signed glob.
fn named_entry(parent: &Dir, name: &str) -> io::Result<()> {
    for entry in parent.entries()? {
        if entry?.file_name() == std::ffi::OsStr::new(name) { return Ok(()); }
    }
    // A missing name has no alias to reject. Preserve the lookup error so the
    // agent can recover from a missing directory inside its granted path.
    parent.symlink_metadata(name)?;
    Err(io::Error::other("The path is an alias for a different file name."))
}

fn open_text(dir: &Dir, name: &str) -> io::Result<(String, cap_std::fs::Permissions)> {
    let mut opts = OpenOptions::new();
    opts.read(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK);
    }
    let file = dir.open_with(name, &opts)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(io::Error::other("Expected a regular file without additional hard links."));
    }
    const MAX: u64 = 10 * 1024 * 1024;
    if meta.len() > MAX {
        return Err(io::Error::other("File exceeds 10 MB."));
    }
    let mut text = String::new();
    file.take(MAX + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX {
        return Err(io::Error::other("File exceeds 10 MB."));
    }
    Ok((text, meta.permissions()))
}

impl Turn<'_> {
    fn print_path_error(
        &self,
        call: &ToolCall,
        kind: ActionKind,
        title: &str,
        path: &str,
        error: io::Error,
    ) -> (WorkStep, Result<Done, String>) {
        if error.kind() == io::ErrorKind::NotFound {
            let step_kind = if kind == ActionKind::Edit {
                StepKind::Edit
            } else {
                StepKind::Read
            };
            return (self.step(call, step_kind, title, path), Err(error.to_string()));
        }
        self.print_refusal(call, kind, title, &error.to_string())
    }

    pub(super) fn print_refusal(
        &self,
        call: &ToolCall,
        kind: ActionKind,
        title: &str,
        detail: &str,
    ) -> (WorkStep, Result<Done, String>) {
        self.approver.access_denied(ProposedAction {
            kind,
            title: title.into(),
            detail: detail.into(),
            expires_at: None,
            risky: false,
            every_time: false,
        });
        (
            self.step(call, StepKind::Other, title, detail),
            Err("The signed print grant does not cover this operation.".into()),
        )
    }

    pub(super) async fn print_tool(
        &self,
        scope: &apex_core::PrintScope,
        call: &ToolCall,
        args: &Value,
    ) -> (WorkStep, Result<Done, String>) {
        let raw = args["path"].as_str().unwrap_or("");
        let scope_root = scope
            .folder()
            .ok_or_else(|| io::Error::other("Missing grant folder."))
            .and_then(folder);
        let root = match scope_root {
            Ok(root) => root,
            Err(e) => {
                return self.print_refusal(
                    call,
                    ActionKind::Other,
                    "Open grant folder",
                    &e.to_string(),
                )
            }
        };
        if call.name == "run_command" {
            let argv = serde_json::from_value::<Vec<String>>(args["argv"].clone()).ok();
            let detail = argv
                .as_ref()
                .and_then(|argv| serde_json::to_string(argv).ok())
                .unwrap_or_else(|| call.arguments.clone());
            let Some(argv) = argv.filter(|argv| {
                scope.allows_argv(argv)
                    && args.as_object().is_some_and(|args| {
                        args.keys()
                            .all(|k| matches!(k.as_str(), "argv" | "timeout_seconds"))
                    })
            }) else {
                return self.print_refusal(call, ActionKind::Command, "Run a command", &detail);
            };
            let label = crate::step_labels::plain_command_summary(&argv.join(" "));
            let step = self.step(call, StepKind::Command, &label, &detail);
            (self.progress)(Progress::Work(&step));
            let timeout = args["timeout_seconds"]
                .as_u64()
                .map(Duration::from_secs)
                .unwrap_or(COMMAND_DEFAULT)
                .clamp(Duration::from_secs(1), COMMAND_MAX);
            let result = shell::run_argv(
                &self.tools.env,
                &self.tools.processes,
                scope.folder().unwrap(),
                root,
                &argv,
                timeout,
            )
            .await
            .map(|r| {
                let text = format!(
                    "{}\n[{}]",
                    r.output,
                    if r.timed_out {
                        "timed out".into()
                    } else {
                        format!("exit {:?}", r.code)
                    }
                );
                Done {
                    failed: r.timed_out || r.code != Some(0),
                    code: r.code,
                    ..Done::text(text)
                }
            });
            return (step, result);
        }
        let edit = matches!(call.name.as_str(), "write_file" | "edit_file");
        let title = if edit {
            format!("Edit {raw}")
        } else {
            format!("{} {raw}", call.name)
        };
        let kind = if edit {
            ActionKind::Edit
        } else {
            ActionKind::Other
        };
        match call.name.as_str() {
            "list_dir" if raw == "." || raw.is_empty() || relative(raw) => {
                let result = (|| -> io::Result<String> {
                    let mut dir = root;
                    if raw != "." && !raw.is_empty() {
                        for part in raw.split('/') {
                            dir = dir.open_dir_nofollow(part)?;
                        }
                    }
                    let mut names: Vec<String> = dir
                        .entries()?
                        .take(500)
                        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
                        .collect::<io::Result<_>>()?;
                    names.sort();
                    Ok(names.join("\n"))
                })();
                return match result {
                    Ok(names) => (
                        self.step(call, StepKind::Read, &title, raw),
                        Ok(Done::text(names)),
                    ),
                    Err(e) => self.print_path_error(call, kind, &title, raw, e),
                };
            }
            "read_file" if relative(raw) => {}
            "write_file" | "edit_file"
                if scope.allows_edit(raw)
                    && relative(raw)
                    && !starts_programs(Path::new(&raw.to_lowercase())) => {}
            _ => return self.print_refusal(call, kind, &title, raw),
        }
        let mut parent = root;
        let mut parts = raw.split('/').peekable();
        let leaf = loop {
            let part = parts.next().unwrap();
            if parts.peek().is_none() {
                break part;
            }
            if edit {
                if let Err(e) = named_entry(&parent, part) {
                    return self.print_path_error(call, kind, &title, raw, e);
                }
            }
            match parent.open_dir_nofollow(part) {
                Ok(dir) => parent = dir,
                Err(e) => return self.print_path_error(call, kind, &title, raw, e),
            }
        };
        let previous = match open_text(&parent, leaf) {
            Ok(opened) => Some(opened),
            Err(e) if e.kind() == io::ErrorKind::NotFound && call.name == "write_file" => None,
            Err(e) => return self.print_path_error(call, kind, &title, raw, e),
        };
        if edit && previous.is_some() {
            if let Err(e) = named_entry(&parent, leaf) {
                return self.print_path_error(call, kind, &title, raw, e);
            }
        }
        if !edit {
            let text = previous.unwrap().0;
            let offset = args["offset"].as_u64().unwrap_or(1).saturating_sub(1) as usize;
            let limit = args["limit"].as_u64().unwrap_or(2000).clamp(1, 20000) as usize;
            let lines = text
                .lines()
                .enumerate()
                .skip(offset)
                .take(limit)
                .map(|(i, l)| format!("{:>6}\t{l}", i + 1))
                .collect::<Vec<_>>()
                .join("\n");
            return (
                self.step(call, StepKind::Read, &title, raw),
                Ok(Done::text(lines)),
            );
        }
        let step = self.step(call, StepKind::Edit, &title, raw);
        let before = previous.as_ref().map_or("", |(text, _)| text.as_str());
        let after = if call.name == "write_file" {
            args["content"]
                .as_str()
                .map(str::to_owned)
                .ok_or("Missing file content.".to_string())
        } else {
            files::replace(
                before,
                args["old_string"].as_str().unwrap_or(""),
                args["new_string"].as_str().unwrap_or(""),
                args["replace_all"] == true,
            )
            .map(|(s, _)| s)
        };
        let result = after.and_then(|after| {
            let mut tmp = cap_tempfile::TempFile::new(&parent).map_err(|e| e.to_string())?;
            if let Some((_, perm)) = previous.as_ref() {
                tmp.as_file()
                    .set_permissions(perm.clone())
                    .map_err(|e| e.to_string())?;
            }
            tmp.write_all(after.as_bytes())
                .and_then(|_| tmp.replace(leaf))
                .map_err(|e| e.to_string())?;
            let change = FileChange::new(raw, files::diff(before, &after));
            (self.progress)(Progress::Change(&change));
            Ok(Done::text(format!("Wrote {raw}.")))
        });
        (step, result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::{Decision, PrintScope};
    use std::sync::Mutex;

    struct Signed {
        scope: PrintScope,
        blocked: Mutex<Option<ProposedAction>>,
    }

    #[async_trait::async_trait]
    impl Approver for Signed {
        fn print_scope(&self) -> Option<&PrintScope> {
            Some(&self.scope)
        }
        fn stopped(&self) -> bool {
            self.blocked.lock().unwrap().is_some()
        }
        fn access_denied(&self, action: ProposedAction) {
            self.blocked.lock().unwrap().get_or_insert(action);
        }
        async fn decide(&self, action: ProposedAction) -> Decision {
            self.access_denied(action);
            Decision::Reject
        }
    }

    fn call(name: &str, args: Value) -> ToolCall {
        ToolCall {
            name: name.into(),
            arguments: args.to_string(),
            id: name.into(),
            extra: None,
        }
    }

    #[tokio::test]
    async fn in_scope_missing_paths_allow_the_next_tool_call() {
        let temp = crate::attachments::Staged::new().unwrap();
        let root = temp.dir.canonicalize().unwrap();
        let tools = ToolBox::new(&crate::BuildContext {
            cwd: Some(root.clone()),
            ..Default::default()
        });
        let signed = Signed {
            scope: PrintScope::parse(&["edit:docs/*.txt".into()])
                .unwrap()
                .in_folder(root.clone()),
            blocked: Default::default(),
        };
        let mut turn = Turn::new(&tools, Access::Ask, false, Access::Full, &signed, &|_| {});
        for missing in [
            call("list_dir", json!({"path":"docs"})),
            call("read_file", json!({"path":"docs/note.txt"})),
            call("write_file", json!({"path":"docs/note.txt","content":"hello"})),
        ] {
            let (_, success) = turn.run_checked(&missing).await;
            assert!(!success);
            assert!(!signed.stopped(), "{}", missing.name);
        }
        std::fs::create_dir(root.join("docs")).unwrap();
        let change = call(
            "edit_file",
            json!({"path":"docs/note.txt","old_string":"a","new_string":"b"}),
        );
        assert!(!turn.run_checked(&change).await.1);
        assert!(!signed.stopped());
        let write = call(
            "write_file",
            json!({"path":"docs/note.txt","content":"hello"}),
        );
        assert!(turn.run_checked(&write).await.1);
        assert_eq!(
            std::fs::read_to_string(root.join("docs/note.txt")).unwrap(),
            "hello"
        );
        let forbidden = call(
            "write_file",
            json!({"path":"outside.txt","content":"denied"}),
        );
        assert!(!turn.run_checked(&forbidden).await.1);
        assert!(signed.stopped());
    }

    #[tokio::test]
    async fn signed_print_dispatch_checks_each_operation_and_stops_the_remaining_batch() {
        let temp = crate::attachments::Staged::new().unwrap();
        let root = temp.dir.canonicalize().unwrap();
        std::fs::create_dir(root.join("docs")).unwrap();
        let tools = ToolBox::new(&crate::BuildContext {
            cwd: Some(root.clone()),
            ..Default::default()
        });
        let s = Signed {
            scope: PrintScope::parse(&["edit:docs/*.txt".into()])
                .unwrap()
                .in_folder(root.clone()),
            blocked: Default::default(),
        };
        let mut turn = Turn::new(&tools, Access::Ask, false, Access::Full, &s, &|_| {});
        let definitions: Vec<_> = turn
            .definitions()
            .into_iter()
            .map(|v| v["function"]["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            definitions,
            ["read_file", "list_dir", "write_file", "edit_file"]
        );
        assert!(turn
            .run(&call(
                "write_file",
                json!({"path":"docs/note.txt","content":"first"})
            ))
            .await
            .text
            .contains("Wrote"));
        assert!(turn
            .run(&call(
                "edit_file",
                json!({"path":"docs/note.txt","old_string":"first","new_string":"second"})
            ))
            .await
            .text
            .contains("Wrote"));
        assert!(turn
            .run(&call("read_file", json!({"path":"docs/note.txt"})))
            .await
            .text
            .contains("second"));
        std::fs::write(root.join("docs/windows.txt"), "one\r\ntwo\r\nthree\r\n").unwrap();
        assert!(turn
            .run(&call(
                "edit_file",
                json!({"path":"docs/windows.txt","old_string":"one\ntwo","new_string":"1\n2\nmore"})
            ))
            .await
            .text
            .contains("Wrote"));
        assert_eq!(
            std::fs::read_to_string(root.join("docs/windows.txt")).unwrap(),
            "1\r\n2\r\nmore\r\nthree\r\n"
        );
        assert!(turn
            .run(&call(
                "write_file",
                json!({"path":"outside.txt","content":"forbidden"})
            ))
            .await
            .text
            .contains("does not cover"));
        assert!(turn
            .run(&call(
                "write_file",
                json!({"path":"docs/note.txt","content":"forbidden"})
            ))
            .await
            .text
            .contains("stopped"));
        assert_eq!(
            std::fs::read_to_string(root.join("docs/note.txt")).unwrap(),
            "second"
        );
        assert!(!root.join("outside.txt").exists());
        assert_eq!(
            s.blocked.lock().unwrap().as_ref().unwrap().title,
            "Edit outside.txt"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn signed_print_grants_reject_links_traversal_opaque_tools_and_shell_strings() {
        let temp = crate::attachments::Staged::new().unwrap();
        let root = temp.dir.canonicalize().unwrap();
        let outside = crate::attachments::Staged::new().unwrap();
        let protected = outside.dir.join("protected");
        std::fs::write(&protected, "preserved").unwrap();
        std::os::unix::fs::symlink(&outside.dir, root.join("redirect")).unwrap();
        std::os::unix::fs::symlink(&protected, root.join("file.txt")).unwrap();
        std::fs::hard_link(&protected, root.join("hard.txt")).unwrap();
        let tools = ToolBox::new(&crate::BuildContext {
            cwd: Some(root.clone()),
            ..Default::default()
        });
        for denied in [
            call("write_file", json!({"path":"file.txt","content":"x"})),
            call("write_file", json!({"path":"hard.txt","content":"x"})),
            call(
                "write_file",
                json!({"path":"redirect/protected","content":"x"}),
            ),
            call("read_file", json!({"path":"../protected"})),
            call("mcp_call", json!({})),
            call("deck_code_mode", json!({})),
            call("run_command", json!({"command":"pwd"})),
            call("run_command", json!({"argv":["pwd","-P"]})),
        ] {
            let scope = PrintScope::parse(&[
                "edit:*.txt".into(),
                "edit:redirect/**".into(),
                "run:pwd".into(),
            ])
            .unwrap()
            .in_folder(root.clone());
            let s = Signed {
                scope,
                blocked: Default::default(),
            };
            let mut turn = Turn::new(&tools, Access::Ask, false, Access::Full, &s, &|_| {});
            assert!(
                turn.run(&denied).await.text.contains("does not cover"),
                "{:?}",
                denied.name
            );
            assert!(s.stopped());
        }
        assert_eq!(std::fs::read_to_string(protected).unwrap(), "preserved");
        let s = Signed {
            scope: PrintScope::parse(&["run:pwd".into()])
                .unwrap()
                .in_folder(root.clone()),
            blocked: Default::default(),
        };
        let mut turn = Turn::new(&tools, Access::Ask, false, Access::Full, &s, &|_| {});
        assert!(turn
            .run(&call("run_command", json!({"argv":["pwd"]})))
            .await
            .text
            .contains(root.to_str().unwrap()));
        assert!(!s.stopped());
    }
}
