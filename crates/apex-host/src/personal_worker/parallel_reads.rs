use super::*;
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use std::io::Read;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadProposal {
    goal: String,
    argv: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkedRead {
    goal: String,
    machine: String,
    tool: String,
    argv: [String; 1],
}

pub(super) fn normalize_group(task: &mut ProposedTask) {
    if !(2..=3).contains(&task.parallel_reads.len())
        || task.tool.is_some()
        || !task.argv.is_empty()
        || task.machine.is_some()
        || task.after.is_some()
        || task.start_in_minutes.is_some()
        || task.every_minutes.is_some()
        || task.max_runs.is_some()
        || task.until.is_some()
        || task.timeout_seconds.is_some()
        || task.deadline_minutes.is_some()
    {
        return;
    }
    let mut linked = None;
    for (index, value) in task.parallel_reads.iter().enumerate() {
        if let Ok(read) = ReadProposal::deserialize(value) {
            if path(&read.argv).is_none() {
                return;
            }
            continue;
        }
        let Ok(read) = LinkedRead::deserialize(value) else { return };
        if linked.is_some() || !matches!(read.tool.as_str(), "machine.read" | "machine.search") || read.machine.trim().is_empty() {
            return;
        }
        linked = Some((index, read));
    }
    let Some((index, read)) = linked else { return };
    task.parallel_reads.remove(index);
    if task.goal.trim().is_empty() {
        task.goal = read.goal;
    }
    task.machine = Some(read.machine);
    task.tool = Some(read.tool);
    task.argv = Vec::from(read.argv);
}

fn path(argv: &[String]) -> Option<&str> {
    let [program, path] = argv else { return None };
    if program != "cat"
        || path.starts_with(['-', '~'])
        || path.contains(['\\', ':', '\0'])
        || path.split('/').any(|p| p.is_empty() || p.starts_with('.') || p.ends_with(['.', ' ']))
    {
        return None;
    }
    Some(path)
}

pub(super) fn allowed(a: &PersonalAssistant, operation: &OperationSpec) -> bool {
    operation.tool == COMMAND_TOOL
        && operation.host == a.host_id
        && operation.plan.is_none()
        && path(&operation.argv).is_some()
        && a.allowed_folders.contains(&operation.cwd)
        && gateway::classify(operation, std::slice::from_ref(&operation.cwd)) == (ToolClass::Read, false)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn propose(
    a: &mut PersonalAssistant,
    tools: &WorkerTools,
    local: &str,
    source: &str,
    asked: &str,
    reads: Vec<serde_json::Value>,
    needs_review: bool,
    at: u64,
) {
    let Some(cwd) = a.allowed_folders.first().cloned() else {
        a.post(
            "system",
            "update",
            "I couldn't check the other files. Choose a folder on this host first.".into(),
            None,
            Some(source.into()),
            at,
        );
        return;
    };
    let mut refused = reads.len() > 2;
    for value in reads.into_iter().take(2) {
        let Ok(proposal) = serde_json::from_value::<ReadProposal>(value) else {
            refused = true;
            continue;
        };
        let operation = OperationSpec {
            tool: COMMAND_TOOL.into(),
            host: a.host_id.clone(),
            cwd: cwd.clone(),
            argv: proposal.argv,
            plan: None,
        };
        if local != a.host_id || !allowed(a, &operation) {
            refused = true;
            continue;
        }
        let before = a.tasks.len();
        propose_task(
            a,
            tools,
            local,
            source,
            asked,
            ProposedTask { goal: proposal.goal, argv: operation.argv, ..Default::default() },
            None,
            None,
            None,
            needs_review,
            needs_review,
            at,
        );
        if let Some(task) = a.tasks.get_mut(before) {
            task.kind = TaskKind::ParallelRead;
        }
    }
    if refused {
        a.post(
            "system",
            "update",
            "I skipped an extra read. I can check up to two individual text files in the approved folder.".into(),
            None,
            Some(source.into()),
            at,
        );
    }
}

pub(super) fn read(operation: &OperationSpec) -> Result<ToolRun, String> {
    let path = path(&operation.argv).ok_or("Choose one file in the approved folder.")?;
    let cwd = std::path::Path::new(&operation.cwd);
    let root = cwd.ancestors().last().filter(|p| p.is_absolute()).ok_or("Choose an absolute folder.")?;
    let mut parent = Dir::open_ambient_dir(root, cap_std::ambient_authority()).map_err(|e| e.to_string())?;
    for component in cwd.strip_prefix(root).map_err(|e| e.to_string())?.components() {
        let std::path::Component::Normal(part) = component else { return Err("Review the approved folder.".into()) };
        parent = parent.open_dir_nofollow(part).map_err(|_| "The approved folder changed or is unavailable.")?;
    }
    let mut parts = path.split('/');
    let name = parts.next_back().ok_or("Choose a file.")?;
    for part in parts {
        parent = parent.open_dir_nofollow(part).map_err(|e| e.to_string())?;
    }
    let meta = parent.symlink_metadata(name).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_OUTPUT_BYTES as u64 {
        return Err("Only regular text files up to 64 KiB can be read alongside another task.".into());
    }
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = parent.open_with(name, &options).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Choose a regular file.".into());
    }
    let mut output = String::new();
    file.take(MAX_OUTPUT_BYTES as u64 + 1).read_to_string(&mut output).map_err(|e| e.to_string())?;
    if output.len() > MAX_OUTPUT_BYTES || output.contains('\0') {
        return Err("Choose a text file no larger than 64 KiB.".into());
    }
    Ok(ToolRun { exit_code: 0, output })
}
