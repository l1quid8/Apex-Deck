//! Grok's subagent tools share the Claude stream envelope. Grok through 1.0.97
//! omitted parents on child events, so only a blocking, unambiguous launch
//! or a provider-reported ID can establish ownership.

use std::collections::HashMap;

use apex_core::work_steps::{StepStatus, STEPS_PER_REPLY_MAX};
use serde_json::Value;

#[derive(Default)]
pub(crate) struct GrokProgress {
    // Active call keys and whether the caller explicitly requested a blocking launch.
    launches: HashMap<String, bool>,
    background: HashMap<String, String>,
    terminal_calls: HashMap<String, Vec<String>>,
    pending_terminal_calls: usize,
    controls: HashMap<String, (Control, bool)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Poll,
    Kill,
}

#[derive(Default)]
pub(crate) struct ToolResult {
    pub handled: bool,
    pub helpers: Vec<HelperUpdate>,
    pub parent: Option<String>,
    pub children: Vec<(String, String)>,
}

pub(crate) struct HelperUpdate {
    pub key: String,
    pub status: StepStatus,
    pub output: String,
    pub duration_ms: Option<u64>,
}

impl GrokProgress {
    pub(crate) fn foreground_parent(&self) -> Option<&str> {
        if self.launches.len() != 1 {
            return None;
        }
        let (key, foreground) = self.launches.iter().next()?;
        foreground.then_some(key)
    }

    // A successful Grok turn closes acknowledged background launches without
    // a poll result. Only an explicit result can supply output or duration.
    pub(crate) fn finish_background(&mut self) -> Vec<String> {
        self.terminal_calls.clear();
        self.pending_terminal_calls = 0;
        self.background
            .values()
            .filter(|key| self.launches.remove(*key).is_some())
            .cloned()
            .collect()
    }

    /// Return true if a helper control should stay inside the helper row.
    pub(crate) fn tool_use(&mut self, key: &str, name: &str, input: &Value) -> bool {
        let (control, hidden) = match name {
            "spawn_subagent" => {
                let background = input["run_in_background"]
                    .as_bool()
                    .or_else(|| input["background"].as_bool());
                self.launches
                    .insert(key.to_string(), background == Some(false));
                return false;
            }
            "get_command_or_subagent_output" | "wait_commands_or_subagents" => {
                let targets_helpers = input["task_ids"].as_array().is_some_and(|ids| {
                    !ids.is_empty() && ids.iter().all(|id| self.helper_key(id).is_some())
                }) || self.helper_key(&input["task_id"]).is_some();
                (Control::Poll, targets_helpers)
            }
            "kill_command_or_subagent" => {
                (Control::Kill, self.helper_key(&input["task_id"]).is_some())
            }
            _ => return false,
        };
        self.controls.insert(key.to_string(), (control, hidden));
        hidden
    }

    fn helper_key(&self, id: &Value) -> Option<&String> {
        self.background.get(id.as_str()?)
    }

    pub(crate) fn tool_result(&mut self, key: &str, text: &str, failed: bool) -> ToolResult {
        let control = self.controls.remove(key);
        let mut result = ToolResult {
            handled: control.is_some_and(|(_, hidden)| hidden),
            ..ToolResult::default()
        };
        // Most ordinary results need no decoding unless there is a known
        // subagent that could own them.
        let launch = self.launches.contains_key(key);
        if self.launches.is_empty() && self.background.is_empty() {
            return result;
        }
        let payload = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);

        if launch {
            result.handled = true;
            if !failed && payload["type"] != "SubagentCompleted" {
                let child = payload["subagent_id"].as_str().or_else(|| {
                    payload["text"]
                        .as_str()?
                        .strip_prefix("Subagent started in background.\n")?
                        .lines()
                        .find_map(|line| line.strip_prefix("subagent_id: ").map(str::trim))
                });
                if let Some(child) = child.filter(|id| !id.is_empty()) {
                    self.background.insert(child.to_string(), key.to_string());
                    self.launches.insert(key.to_string(), false);
                    self.attach_terminal_calls(child, key, &mut result);
                    return result;
                }
            }

            self.launches.remove(key);
            if !failed && payload["type"] == "SubagentCompleted" {
                if let Some(child) = payload["subagent_id"].as_str() {
                    self.attach_terminal_calls(child, key, &mut result);
                }
            }
            result.helpers.push(HelperUpdate {
                key: key.to_string(),
                status: if failed {
                    StepStatus::Failed
                } else {
                    StepStatus::Done
                },
                output: payload["output"]
                    .as_str()
                    .or(payload["text"].as_str())
                    .unwrap_or(text)
                    .to_string(),
                duration_ms: payload["duration_ms"].as_u64(),
            });
            return result;
        }

        match (
            payload["type"].as_str(),
            control.map(|(control, _)| control),
        ) {
            (Some("TaskOutput"), Some(Control::Poll)) if !failed => {
                if let Some(items) = payload["MultiResult"]["results"].as_array() {
                    for item in items {
                        self.task_output(item.get("Result").unwrap_or(item), &mut result);
                    }
                } else {
                    self.task_output(&payload["Result"], &mut result);
                }
            }
            (Some("KillTask"), Some(Control::Kill)) if !failed => {
                let killed = &payload["Result"];
                if matches!(
                    killed["outcome"].as_str(),
                    Some("killed" | "terminated" | "stopped")
                ) || killed["message"] == "Task was terminated successfully"
                {
                    if let Some(helper) = self.helper_key(&killed["task_id"]).cloned() {
                        self.launches.remove(&helper);
                        result.helpers.push(HelperUpdate {
                            key: helper,
                            status: StepStatus::Stopped,
                            output: killed["message"].as_str().unwrap_or("").to_string(),
                            duration_ms: None,
                        });
                    }
                }
            }
            (Some("Bash"), _) => {
                // Grok writes command logs under <session id>/terminal/<call>.log.
                let mut path = payload["output_file"]
                    .as_str()
                    .unwrap_or("")
                    .rsplit(['/', '\\']);
                if let (Some(_), Some("terminal"), Some(session)) =
                    (path.next(), path.next(), path.next())
                {
                    if let Some(parent) = self.background.get(session) {
                        result.parent = Some(parent.clone());
                    } else if !self.launches.is_empty()
                        && self.pending_terminal_calls < STEPS_PER_REPLY_MAX
                    {
                        self.terminal_calls
                            .entry(session.to_string())
                            .or_default()
                            .push(key.to_string());
                        self.pending_terminal_calls += 1;
                    }
                }
            }
            _ => {}
        }
        result
    }

    fn attach_terminal_calls(&mut self, session: &str, parent: &str, result: &mut ToolResult) {
        if let Some(calls) = self.terminal_calls.remove(session) {
            self.pending_terminal_calls -= calls.len();
            result
                .children
                .extend(calls.into_iter().map(|key| (key, parent.to_string())));
        }
    }

    fn task_output(&mut self, task: &Value, result: &mut ToolResult) {
        let Some(key) = self.helper_key(&task["task_id"]).cloned() else {
            return;
        };
        let status = match task["status"].as_str() {
            Some("completed") if task["exit_code"].as_i64().is_some_and(|code| code != 0) => {
                StepStatus::Failed
            }
            Some("completed") => StepStatus::Done,
            Some("failed" | "timed_out") => StepStatus::Failed,
            Some("cancelled" | "canceled" | "killed" | "stopped") => StepStatus::Stopped,
            _ => return,
        };
        self.launches.remove(&key);
        let output = task["output"].as_str().unwrap_or("");
        // Grok appends resume instructions after the actual helper reply.
        let output = output
            .split_once("\n\n<subagent_meta>")
            .map_or(output, |(reply, _)| reply);
        result.helpers.push(HelperUpdate {
            key,
            status,
            output: output.to_string(),
            duration_ms: task["duration_secs"]
                .as_f64()
                .filter(|s| *s >= 0.0)
                .map(|s| (s * 1_000.0).round() as u64),
        });
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn background_updates_only_apply_to_matching_reported_ids() {
        let mut progress = GrokProgress::default();
        for (row, child) in [("first", "child-a"), ("second", "child-b")] {
            assert!(!progress.tool_use(row, "spawn_subagent", &json!({"background": true})));
            let launch = json!({"type": "Text", "text": format!("Subagent started in background.\nsubagent_id: {child}")});
            let result = progress.tool_result(row, &launch.to_string(), false);
            assert!(result.handled && result.helpers.is_empty());
        }
        assert!(progress.foreground_parent().is_none());

        assert!(progress.tool_use(
            "poll",
            "get_command_or_subagent_output",
            &json!({"task_ids": ["child-b", "child-a"]})
        ));
        let updates = progress.tool_result("poll", &json!({
            "type": "TaskOutput",
            "MultiResult": {"results": [
                {"Result": {"task_id": "child-b", "status": "running"}},
                {"Result": {"task_id": "child-a", "status": "completed", "exit_code": 2, "duration_secs": 1.25, "output": "helper failed"}},
                {"Result": {"task_id": "unrelated", "status": "completed"}}
            ]}
        }).to_string(), false);
        assert!(updates.handled);
        assert_eq!(updates.helpers.len(), 1);
        let update = &updates.helpers[0];
        assert_eq!(
            (update.key.as_str(), update.status, update.duration_ms),
            ("first", StepStatus::Failed, Some(1250))
        );
        assert_eq!(update.output, "helper failed");

        assert!(progress.tool_use(
            "kill",
            "kill_command_or_subagent",
            &json!({"task_id": "child-b"})
        ));
        let result = progress.tool_result("kill", &json!({
            "type": "KillTask",
            "Result": {"task_id": "child-b", "outcome": "terminated", "message": "Task was terminated successfully"}
        }).to_string(), false);
        assert!(result.handled);
        assert_eq!(result.helpers.len(), 1);
        assert_eq!(
            (result.helpers[0].key.as_str(), result.helpers[0].status),
            ("second", StepStatus::Stopped)
        );
        assert!(progress.launches.is_empty());
    }
}
