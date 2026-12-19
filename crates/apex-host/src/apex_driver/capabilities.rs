//! Protected runtime capabilities for the live driver (spec §3.6). Missing,
//! malformed or unknown ⇒ everything off. `supervised` never holds without `decide`.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Capabilities { pub decide: bool, pub supervised: bool, pub autopilot: bool, pub venice_screenshots: bool, pub voice_local: bool, pub voice_cloud: bool }

// deny_unknown_fields: a document with extra keys is malformed ⇒ all false.
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Doc { decide: bool, supervised: bool, #[serde(default)] autopilot: bool, #[serde(default)] venice_screenshots: Option<[u32; 3]>, voice_local: bool, voice_cloud: bool }

fn path(data: &Path) -> PathBuf { data.join("driver-capabilities.json") }

fn read(data: &Path) -> Option<Doc> {
    let bytes = crate::authority_file::read(&path(data)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write(data: &Path, doc: &Doc) -> bool {
    match serde_json::to_vec(doc) {
        Ok(bytes) => crate::authority_file::write(&path(data), &bytes).is_ok(),
        Err(_) => false,
    }
}

pub(crate) fn current(data: &Path) -> Capabilities {
    let doc = read(data).unwrap_or_default();
    Capabilities {
        decide: doc.decide,
        supervised: doc.decide && doc.supervised,
        autopilot: doc.decide && doc.supervised && doc.autopilot,
        venice_screenshots: doc.decide && doc.venice_screenshots == Some(super::screenshots::VERSION),
        voice_local: doc.voice_local,
        voice_cloud: doc.voice_cloud,
    }
}

/// `false` ⇒ unknown name or the protected write failed (reply `save_failed`).
pub(crate) fn set(data: &Path, name: &str, on: bool) -> bool {
    let mut doc = read(data).unwrap_or_default();
    match name {
        "decide" => {
            doc.decide = on;
            // Turning decisions off must also drop the stronger level.
            if !on { doc.venice_screenshots = None; doc.supervised = false; doc.autopilot = false; }
        }
        // Supervised needs decide; refuse rather than store a dead flag.
        "supervised" if on && !doc.decide => return false,
        "supervised" => { doc.supervised = on; if !on { doc.autopilot = false; } }
        // Autopilot needs supervised (and so decide).
        "autopilot" if on && !(doc.decide && doc.supervised) => return false,
        "autopilot" => doc.autopilot = on,
        super::screenshots::FLAG if !on || doc.decide => {
            doc.venice_screenshots = on.then_some(super::screenshots::VERSION);
        }
        "voice_local" => doc.voice_local = on,
        "voice_cloud" => doc.voice_cloud = on,
        _ => return false,
    }
    write(data, &doc)
}

pub(crate) fn clear_all(data: &Path) -> bool {
    // The protected store rejects writes to a ledger this process hasn't read
    // (e.g. Emergency Cutoff right after a daemon restart). The read records the
    // current revision even when the file is missing or malformed.
    let _ = read(data);
    write(data, &Doc::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(c: Capabilities) -> [bool; 4] { [c.decide, c.supervised, c.voice_local, c.voice_cloud] }

    #[test]
    fn screenshot_grant_requires_decisions_and_is_never_inherited() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let flag = super::super::screenshots::FLAG;
        assert!(!set(data, flag, true));
        assert!(set(data, "decide", true));
        assert!(set(data, "supervised", true));
        assert!(set(data, "autopilot", true));
        assert!(!current(data).venice_screenshots);
        assert!(set(data, flag, true));
        assert!(current(data).venice_screenshots);
        assert!(set(data, "decide", false));
        assert!(set(data, "decide", true));
        assert!(!current(data).venice_screenshots);
        assert!(set(data, flag, true));
        let mut doc = read(data).unwrap();
        doc.venice_screenshots = Some([0,0,0]);
        assert!(write(data, &doc));
        assert!(!current(data).venice_screenshots);
        assert!(clear_all(data));
        assert_eq!(current(data), Capabilities::default());
    }

    #[test]
    fn missing_is_all_false() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(current(dir.path()), Capabilities::default());
    }

    #[test]
    fn malformed_is_all_false() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["not json", "{}", r#"{"decide":true}"#, r#"{"decide":"yes","supervised":false,"voice_local":false,"voice_cloud":false}"#,
            r#"{"decide":true,"supervised":false,"voice_local":false,"voice_cloud":false,"extra":1}"#] {
            crate::authority_file::write(&path(dir.path()), bad.as_bytes()).unwrap();
            assert_eq!(current(dir.path()), Capabilities::default(), "{bad}");
        }
    }

    #[test]
    fn set_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        assert!(set(dir.path(), "decide", true));
        assert!(set(dir.path(), "voice_cloud", true));
        assert_eq!(on(current(dir.path())), [true, false, false, true]);
        assert!(set(dir.path(), "supervised", true));
        assert!(current(dir.path()).supervised);
        assert!(set(dir.path(), "voice_cloud", false));
        assert!(!current(dir.path()).voice_cloud);
    }

    #[test]
    fn unknown_name_is_refused_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(set(dir.path(), "decide", true));
        assert!(!set(dir.path(), "root", true));
        assert!(!set(dir.path(), "", true));
        assert_eq!(on(current(dir.path())), [true, false, false, false]);
    }

    #[test]
    fn supervised_requires_decide() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!set(dir.path(), "supervised", true));
        assert!(!current(dir.path()).supervised);
        // A hand-edited file with supervised but no decide still reads false.
        crate::authority_file::write(&path(dir.path()),
            br#"{"decide":false,"supervised":true,"voice_local":false,"voice_cloud":false}"#).unwrap();
        assert!(!current(dir.path()).supervised);
    }

    #[test]
    fn disabling_decide_drops_supervised() {
        let dir = tempfile::tempdir().unwrap();
        set(dir.path(), "decide", true);
        set(dir.path(), "supervised", true);
        set(dir.path(), "decide", false);
        set(dir.path(), "decide", true);
        assert!(!current(dir.path()).supervised);
    }

    #[test]
    fn autopilot_requires_supervised_and_cascades_off() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!set(dir.path(), "autopilot", true));
        set(dir.path(), "decide", true);
        assert!(!set(dir.path(), "autopilot", true));
        set(dir.path(), "supervised", true);
        assert!(set(dir.path(), "autopilot", true));
        assert!(current(dir.path()).autopilot);
        set(dir.path(), "supervised", false);
        assert!(!current(dir.path()).autopilot);
        set(dir.path(), "supervised", true);
        assert!(!current(dir.path()).autopilot, "must not silently return");
        set(dir.path(), "autopilot", true);
        set(dir.path(), "decide", false);
        set(dir.path(), "decide", true);
        set(dir.path(), "supervised", true);
        assert!(!current(dir.path()).autopilot);
        // hand-edited autopilot without supervised reads false
        crate::authority_file::write(&path(dir.path()),
            br#"{"decide":true,"supervised":false,"autopilot":true,"voice_local":false,"voice_cloud":false}"#).unwrap();
        assert!(!current(dir.path()).autopilot);
    }

    #[test]
    fn old_four_key_file_still_parses() {
        let dir = tempfile::tempdir().unwrap();
        crate::authority_file::write(&path(dir.path()),
            br#"{"decide":true,"supervised":true,"voice_local":false,"voice_cloud":true}"#).unwrap();
        let c = current(dir.path());
        assert!(c.decide && c.supervised && c.voice_cloud && !c.autopilot);
    }

    #[test]
    fn clear_all_clears_autopilot() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["decide", "supervised", "autopilot"] { assert!(set(dir.path(), n, true)); }
        assert!(current(dir.path()).autopilot);
        assert!(clear_all(dir.path()));
        assert!(!current(dir.path()).autopilot);
    }

    #[test]
    fn clear_all_turns_everything_off() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["decide", "supervised", "voice_local", "voice_cloud"] { assert!(set(dir.path(), n, true)); }
        assert_eq!(on(current(dir.path())), [true; 4]);
        assert!(clear_all(dir.path()));
        assert_eq!(current(dir.path()), Capabilities::default());
    }

    #[test]
    fn clear_all_reads_the_ledger_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["decide", "supervised"] { assert!(set(dir.path(), n, true)); }
        let (cleared, reads) = crate::authority_file::tests::track_reads(|| clear_all(dir.path()));
        assert!(cleared);
        assert!(reads.contains(&path(dir.path())), "clear_all must read {:?} first: {reads:?}", path(dir.path()));
        assert_eq!(current(dir.path()), Capabilities::default());
    }
}
