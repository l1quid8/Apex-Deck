use super::{sync_directory, Store};
use crate::Host;
use apex_core::work_steps::ReplySteps;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

const UNAVAILABLE: &str = "Steps are no longer available.";

#[derive(Serialize, Deserialize)]
struct PersonalStepsLine<T> {
    #[serde(rename = "eventId")]
    event_id: String,
    #[serde(flatten)]
    steps: T,
}

impl Host {
    pub(crate) fn append_personal_steps(
        &self,
        assistant_id: &str,
        event_id: &str,
        steps: &ReplySteps,
    ) -> Result<(), String> {
        self.store()
            .append_personal_steps(assistant_id, event_id, steps)
    }

    pub(crate) fn personal_steps(
        &self,
        assistant_id: &str,
        event_id: &str,
    ) -> Result<ReplySteps, String> {
        let unavailable = || UNAVAILABLE.to_owned();
        if !valid_id(assistant_id) || !valid_id(event_id) {
            return Err(unavailable());
        }
        let document = self
            .store()
            .personal()
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
        let assistant = document
            .assistants
            .iter()
            .find(|assistant| assistant.id == assistant_id)
            .ok_or_else(unavailable)?;
        // A stopped reply can leave a durable record but never a message that exposes it.
        let count = assistant
            .messages
            .iter()
            .filter(|message| {
                message.role == "assistant" && message.event_id.as_deref() == Some(event_id)
            })
            .find_map(|message| message.step_count)
            .filter(|&count| count > 0)
            .ok_or_else(unavailable)?;
        self.store()
            .personal_steps(assistant_id, event_id)
            .map_err(|_| unavailable())?
            .filter(|record| record.by.as_str() == assistant_id && record.steps.len() == count)
            .ok_or_else(unavailable)
    }
}

impl Store {
    fn personal_steps_path(&self, assistant_id: &str, event_id: &str) -> Result<PathBuf, String> {
        if !valid_id(assistant_id) || !valid_id(event_id) {
            return Err("Invalid personal steps identifier.".into());
        }
        Ok(self
            .root
            .join("personal")
            .join(format!("{assistant_id}.steps.jsonl")))
    }

    pub(super) fn append_personal_steps(
        &self,
        assistant_id: &str,
        event_id: &str,
        steps: &ReplySteps,
    ) -> Result<(), String> {
        let path = self.personal_steps_path(assistant_id, event_id)?;
        let mut line = serde_json::to_vec(&PersonalStepsLine {
            event_id: event_id.to_owned(),
            steps,
        })
        .map_err(|e| e.to_string())?;
        line.push(b'\n');
        let _held = self.writes.lock().map_err(|e| e.to_string())?;
        (|| -> io::Result<()> {
            let parent = path.parent().unwrap();
            fs::create_dir_all(parent)?;
            let mut options = OpenOptions::new();
            options.read(true).write(true).create(true).truncate(false);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&path)?;
            repair_torn_tail(&mut file)?;
            file.seek(SeekFrom::End(0))?;
            file.write_all(&line)?;
            file.sync_all()?;
            sync_directory(parent)?;
            sync_directory(&self.root)
        })()
        .map_err(|e| format!("Could not save personal steps: {e}"))
    }

    pub(super) fn personal_steps(
        &self,
        assistant_id: &str,
        event_id: &str,
    ) -> Result<Option<ReplySteps>, String> {
        let path = self.personal_steps_path(assistant_id, event_id)?;
        let _held = self.writes.lock().map_err(|e| e.to_string())?;
        (|| -> io::Result<Option<ReplySteps>> {
            let file = match File::open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            };
            let mut reader = BufReader::new(file);
            let mut line = Vec::new();
            let mut found = None;
            while reader.read_until(b'\n', &mut line)? != 0 {
                if line.last() != Some(&b'\n') {
                    break;
                }
                if let Ok(record) = serde_json::from_slice::<PersonalStepsLine<ReplySteps>>(&line) {
                    if record.event_id == event_id {
                        found = Some(record.steps);
                    }
                }
                line.clear();
            }
            Ok(found)
        })()
        .map_err(|e| format!("Could not read personal steps: {e}"))
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn repair_torn_tail(file: &mut File) -> io::Result<()> {
    let length = file.seek(SeekFrom::End(0))?;
    if length == 0 {
        return Ok(());
    }
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0];
    file.read_exact(&mut last)?;
    if last[0] == b'\n' {
        return Ok(());
    }

    let mut chunk = [0; 8192];
    let mut end = length - 1;
    while end != 0 {
        let start = end.saturating_sub(chunk.len() as u64);
        let bytes = &mut chunk[..(end - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(bytes)?;
        if let Some(newline) = bytes.iter().rposition(|&byte| byte == b'\n') {
            end = start + newline as u64 + 1;
            break;
        }
        end = start;
    }
    file.set_len(end)?;
    file.sync_all()
}
