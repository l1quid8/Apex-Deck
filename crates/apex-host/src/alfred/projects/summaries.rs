//! What listing threads needs from a saved thread file, kept in memory until the
//! file changes. Folders, agents and permissions still come from a fresh read of
//! the protected record every time.

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::SystemTime,
};

use crate::storage::{RoomReader, SavedRoom};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    len: u64,
    node: u64,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = path.metadata().ok()?;
    #[cfg(unix)]
    let node = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let node = 0;
    Some(Stamp { modified: meta.modified().ok()?, len: meta.len(), node })
}

pub(crate) struct RoomSummary {
    /// The saved thread without its history.
    shell: SavedRoom,
    pub(crate) messages: usize,
    pub(crate) last_at: Option<u64>,
    /// Each word said, with the newest two messages that hold it.
    words: HashMap<Box<str>, [u32; 2]>,
}

const NONE: u32 = u32::MAX;

impl RoomSummary {
    fn new(mut saved: SavedRoom) -> Self {
        let transcript = std::mem::take(&mut saved.snapshot.transcript);
        let mut words: HashMap<Box<str>, [u32; 2]> = HashMap::new();
        for (index, message) in transcript.iter().enumerate() {
            let index = index as u32;
            for word in message.text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
                match words.get_mut(word) {
                    Some(seen) if seen[0] != index => *seen = [index, seen[0]],
                    Some(_) => {}
                    None => { words.insert(word.into(), [index, NONE]); }
                }
            }
        }
        let snapshot = &mut saved.snapshot;
        snapshot.client_messages = Default::default();
        snapshot.changes = Default::default();
        snapshot.compaction = None;
        snapshot.curations = Default::default();
        snapshot.checklists = Default::default();
        snapshot.plan_runs = Default::default();
        Self { shell: saved, messages: transcript.len(), last_at: transcript.last().and_then(|m| m.at), words }
    }

    /// The newest two messages holding any of `terms`, newest first.
    pub(crate) fn matching(&self, terms: &[String]) -> Vec<usize> {
        if terms.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<u32> = self.words.iter()
            .filter(|(word, _)| terms.iter().any(|term| word.contains(term.as_str())))
            .flat_map(|(_, seen)| *seen)
            .filter(|index| *index != NONE)
            .collect();
        found.sort_unstable_by(|a, b| b.cmp(a));
        found.dedup();
        found.into_iter().take(2).map(|index| index as usize).collect()
    }
}

#[derive(Default)]
pub(super) struct Cache {
    rooms: Mutex<HashMap<String, (Stamp, Arc<RoomSummary>)>>,
    #[cfg(test)]
    pub(super) reads: std::sync::atomic::AtomicUsize,
}

impl crate::Host {
    /// `RoomReader::room` without rereading an unchanged thread file. The saved
    /// room it returns has no history; the summary speaks for that.
    pub(crate) fn alfred_room(&self, reader: &RoomReader<'_>, id: &str) -> Result<Option<(SavedRoom, Arc<RoomSummary>)>, String> {
        let cache = &self.alfred_projects.rooms;
        // Stamped before reading, so a save made meanwhile is read next time.
        let now = stamp(&reader.file(id));
        let kept = cache.rooms.lock().unwrap().get(id).filter(|(at, _)| Some(*at) == now).map(|(_, summary)| summary.clone());
        let summary = match kept {
            Some(summary) => summary,
            None => {
                #[cfg(test)]
                cache.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(saved) = reader.file_room(id)? else {
                    cache.rooms.lock().unwrap().remove(id);
                    return Ok(None);
                };
                let summary = Arc::new(RoomSummary::new(saved));
                if let Some(now) = now {
                    cache.rooms.lock().unwrap().insert(id.to_owned(), (now, summary.clone()));
                }
                summary
            }
        };
        Ok(reader.settled(id, summary.shell.clone())?.map(|saved| (saved, summary)))
    }
}
