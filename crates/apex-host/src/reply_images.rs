//! The Library: one Deck-owned copy of every picture a model made, kept
//! after its thread is deleted and whatever the tool does with its own.
//!
//! Files are named by their content, so the same picture is stored once.
//! `index.json` records where each came from; asking again for a source
//! already seen returns the same copy even after the original is gone.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Imports from several threads at once must not lose each other's records.
static INDEX: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// The file's name inside the library folder.
    pub file: String,
    /// User-facing name; the physical file and source path remain unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// "image", "video" or "audio"; files later.
    pub kind: String,
    /// Where the picture was first seen.
    pub source: String,
    /// The thread it was made in.
    pub room: String,
    /// The bot that made it, by name; none for `/image`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Milliseconds since 1970.
    pub created: u64,
}

/// Keep `source` in the library and return the library's copy.
pub fn import(dir: &Path, source: &Path, room: &str, by: Option<&str>) -> Result<PathBuf, String> {
    if source.parent() == Some(dir) {
        return Ok(source.to_path_buf());
    }
    let _guard = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    let mut items = read_index(dir);
    let seen = source.to_string_lossy();
    if let Some(item) = items.iter().find(|i| i.source == seen) {
        let saved = dir.join(&item.file);
        if saved.exists() {
            return Ok(saved);
        }
    }
    let bytes = std::fs::read(source).map_err(|e| format!("could not read the picture: {e}"))?;
    let (ext, media) = kind(&bytes).ok_or("that file is not a picture, video or song")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("could not make the library folder: {e}"))?;
    let file = format!("{:016x}.{ext}", fnv(&bytes));
    let saved = dir.join(&file);
    if !saved.exists() {
        // On APFS this is a clone: no extra space until one copy changes.
        std::fs::copy(source, &saved).map_err(|e| format!("could not save the picture: {e}"))?;
    }
    items.retain(|i| i.source != seen);
    items.push(Item { file, name: None, kind: media.into(), source: seen.into_owned(), room: room.into(), by: by.map(str::to_string), created: now() });
    write_index(dir, &items)?;
    Ok(saved)
}

/// Every picture in the library, newest first, each once.
pub fn list(dir: &Path) -> Vec<Item> {
    let mut items = read_index(dir);
    items.sort_by_key(|item| std::cmp::Reverse(item.created));
    let mut shown = std::collections::HashSet::new();
    items.retain(|i| dir.join(&i.file).exists() && shown.insert(i.file.clone()));
    items
}

/// Delete a picture from the library. The tool's original is left alone.
pub fn remove(dir: &Path, file: &str) -> Result<(), String> {
    if file.contains('/') || file.starts_with('.') {
        return Err(format!("{file} is not in the library"));
    }
    let _guard = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    let mut items = read_index(dir);
    items.retain(|i| i.file != file);
    write_index(dir, &items)?;
    match std::fs::remove_file(dir.join(file)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("could not delete the picture: {e}")),
        _ => Ok(()),
    }
}

/// Set an editable display name without changing the stored file or its source.
pub fn rename(dir: &Path, file: &str, name: &str) -> Result<(), String> {
    if file.contains('/') || file.starts_with('.') { return Err(format!("{file} is not in the library")); }
    let name = name.trim();
    if name.is_empty() { return Err("Enter a name for this picture.".into()); }
    if name.chars().count() > 160 { return Err("Names must be 160 characters or fewer.".into()); }
    if name.chars().any(char::is_control) { return Err("Names cannot contain control characters.".into()); }
    let _guard = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    let mut items = read_index(dir);
    let item = items.iter_mut().find(|item| item.file == file && dir.join(&item.file).is_file())
        .ok_or_else(|| "This picture is no longer in the Library.".to_string())?;
    item.name = Some(name.to_string());
    write_index(dir, &items)
}

fn read_index(dir: &Path) -> Vec<Item> {
    std::fs::read(dir.join("index.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_index(dir: &Path, items: &[Item]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("could not make the library folder: {e}"))?;
    let temp = dir.join(".index.json.tmp");
    let body = serde_json::to_vec_pretty(items).map_err(|e| e.to_string())?;
    std::fs::write(&temp, body).and_then(|_| std::fs::rename(&temp, dir.join("index.json")))
        .map_err(|e| format!("could not save the library: {e}"))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The file extension and the Library kind ("image", "video" or "audio") of a picture, video or song, by its first bytes.
fn kind(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(("png", "image")),
        [0xFF, 0xD8, 0xFF, ..] => Some(("jpg", "image")),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(("webp", "image")),
        [b'G', b'I', b'F', b'8', ..] => Some(("gif", "image")),
        // QuickTime files say "qt  " as their brand; MP4 files name their own.
        [_, _, _, _, b'f', b't', b'y', b'p', b'q', b't', b' ', b' ', ..] => Some(("mov", "video")),
        // Songs: an MPEG-4 audio brand, then the other containers by their signatures.
        [_, _, _, _, b'f', b't', b'y', b'p', b'M', b'4', b'A' | b'B', b' ', ..] => Some(("m4a", "audio")),
        [b'I', b'D', b'3', ..] => Some(("mp3", "audio")),
        // A bare MPEG frame starts with eleven set bits; the layer bits tell MP3 (01) from ADTS AAC (00).
        [0xFF, second, ..] if second & 0xE0 == 0xE0 && second & 0x06 == 0x02 => Some(("mp3", "audio")),
        [0xFF, second, ..] if second & 0xF6 == 0xF0 => Some(("aac", "audio")),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'A', b'V', b'E', ..] => Some(("wav", "audio")),
        [b'O', b'g', b'g', b'S', ..] => Some(("ogg", "audio")),
        [b'f', b'L', b'a', b'C', ..] => Some(("flac", "audio")),
        // HEIC and AVIF photos share the box; their brands say so.
        [_, _, _, _, b'f', b't', b'y', b'p', b'h', b'e', b'i', _, ..] | [_, _, _, _, b'f', b't', b'y', b'p', b'm', b'i', b'f', b'1', ..] | [_, _, _, _, b'f', b't', b'y', b'p', b'a', b'v', b'i', b'f', ..] => None,
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => Some(("mp4", "video")),
        [0x1A, 0x45, 0xDF, 0xA3, ..] => Some(("webm", "video")),
        _ => None,
    }
}

// Stable across Rust versions, unlike `DefaultHasher`.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("apex-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn imported_picture_survives_removing_the_source_and_reopening() {
        let root = scratch("survives");
        let dir = root.join("library");
        let source = root.join("apple (2).png");
        let bytes = b"\x89PNG\r\n\x1a\nexample";
        std::fs::write(&source, bytes).unwrap();
        let saved = import(&dir, &source, "pane-1", Some("Null")).unwrap();
        assert_eq!(std::fs::read(&saved).unwrap(), bytes);
        std::fs::remove_file(&source).unwrap();
        assert_eq!(import(&dir, &source, "pane-1", Some("Null")).unwrap(), saved);
        let items = list(&dir);
        assert_eq!(items.len(), 1);
        assert_eq!((items[0].room.as_str(), items[0].by.as_deref(), items[0].kind.as_str()), ("pane-1", Some("Null"), "image"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_same_picture_from_two_places_is_stored_once() {
        let root = scratch("dedupe");
        let dir = root.join("library");
        let bytes = b"\xFF\xD8\xFFsame";
        std::fs::write(root.join("a.jpg"), bytes).unwrap();
        std::fs::write(root.join("b.jpg"), bytes).unwrap();
        let a = import(&dir, &root.join("a.jpg"), "pane-1", None).unwrap();
        let b = import(&dir, &root.join("b.jpg"), "pane-2", None).unwrap();
        assert_eq!(a, b);
        assert_eq!(list(&dir).len(), 1);
        assert_eq!(import(&dir, &a, "pane-3", None).unwrap(), a);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn removing_deletes_the_copy_but_not_the_original() {
        let root = scratch("remove");
        let dir = root.join("library");
        let source = root.join("pic.gif");
        std::fs::write(&source, b"GIF89a....").unwrap();
        let saved = import(&dir, &source, "pane-1", None).unwrap();
        let file = saved.file_name().unwrap().to_str().unwrap().to_string();
        assert!(remove(&dir, "../pic.gif").is_err());
        remove(&dir, &file).unwrap();
        assert!(!saved.exists() && source.exists());
        assert!(list(&dir).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rename_persists_without_changing_the_file_or_source() {
        let root = scratch("rename");
        let dir = root.join("library");
        let source = root.join("original.png");
        std::fs::write(&source, b"\x89PNG\r\n\x1a\nexample").unwrap();
        let saved = import(&dir, &source, "pane-1", Some("Luna")).unwrap();
        let file = saved.file_name().unwrap().to_string_lossy().to_string();
        rename(&dir, &file, "A better name").unwrap();
        let item = list(&dir).remove(0);
        assert_eq!(item.name.as_deref(), Some("A better name"));
        assert_eq!(item.file, file);
        assert_eq!(item.source, source.to_string_lossy());
        assert_eq!(std::fs::read(&saved).unwrap(), b"\x89PNG\r\n\x1a\nexample");
        assert!(rename(&dir, &file, "  ").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn videos_are_imported_with_the_video_kind() {
        let root = scratch("videos");
        let dir = root.join("library");
        let clips: [(&str, &[u8], &str); 3] = [
            ("clip.mp4", b"\x00\x00\x00\x18ftypmp42example", "mp4"),
            ("clip.mov", b"\x00\x00\x00\x14ftypqt  example", "mov"),
            ("clip.webm", b"\x1a\x45\xdf\xa3example", "webm"),
        ];
        for (name, bytes, ext) in clips {
            let source = root.join(name);
            std::fs::write(&source, bytes).unwrap();
            let saved = import(&dir, &source, "pane-1", Some("Gronk")).unwrap();
            assert_eq!(saved.extension().unwrap(), ext);
            assert_eq!(std::fs::read(&saved).unwrap(), bytes);
        }
        std::fs::write(root.join("photo.heic"), b"\x00\x00\x00\x18ftypheicexample").unwrap();
        assert!(import(&dir, &root.join("photo.heic"), "pane-1", None).is_err(), "a HEIC photo is not a video");
        let items = list(&dir);
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(|i| i.kind == "video"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn songs_are_imported_with_the_audio_kind() {
        let root = scratch("songs");
        let dir = root.join("library");
        let songs: [(&str, &[u8], &str); 7] = [
            ("a.mp3", b"ID3\x04\x00example", "mp3"),
            ("b.mp3", b"\xFF\xFB\x90\x00example", "mp3"),
            ("c.m4a", b"\x00\x00\x00\x20ftypM4A \x00\x00example", "m4a"),
            ("d.wav", b"RIFF\x24\x00\x00\x00WAVEfmt example", "wav"),
            ("e.ogg", b"OggS\x00\x02example", "ogg"),
            ("f.flac", b"fLaC\x00\x00example", "flac"),
            ("g.aac", b"\xFF\xF1\x50\x80example", "aac"),
        ];
        for (name, bytes, ext) in songs {
            let source = root.join(name);
            std::fs::write(&source, bytes).unwrap();
            let saved = import(&dir, &source, "pane-1", Some("Luna")).unwrap();
            assert_eq!(saved.extension().unwrap(), ext, "{name}");
            assert_eq!(std::fs::read(&saved).unwrap(), bytes);
        }
        let items = list(&dir);
        assert_eq!(items.len(), 7);
        assert!(items.iter().all(|i| i.kind == "audio"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_picture_or_video_is_not_mistaken_for_a_song() {
        assert_eq!(kind(b"\xFF\xD8\xFF\xE0jpeg"), Some(("jpg", "image")));
        assert_eq!(kind(b"RIFF\x00\x00\x00\x00WEBPVP8 "), Some(("webp", "image")));
        assert_eq!(kind(b"\x00\x00\x00\x18ftypmp42x"), Some(("mp4", "video")));
        assert_eq!(kind(b"\xFF\xE0\x00\x00"), None, "a frame with no layer is not audio");
        assert_eq!(kind(b"plain text"), None);
    }

    #[test]
    fn nonpictures_are_not_imported_even_with_a_picture_extension() {
        let root = scratch("invalid");
        let source = root.join("secret.png");
        std::fs::write(&source, b"plain text").unwrap();
        assert!(import(&root.join("library"), &source, "pane-1", None).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
