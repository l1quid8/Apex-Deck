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
    let mut items = read_index(dir)?;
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
    // A record about to be replaced may hold its picture's only name, so pass that on first.
    let name = display_name(&items, &file);
    if let Some(old) = items.iter().find(|i| i.source == seen).map(|i| i.file.clone()) {
        let kept = display_name(&items, &old);
        items.iter_mut().filter(|i| i.file == old).for_each(|i| i.name = kept.clone());
    }
    items.retain(|i| i.source != seen);
    items.push(Item { file, name,kind: media.into(), source: seen.into_owned(), room: room.into(), by: by.map(str::to_string), created: now() });
    write_index(dir, &items)?;
    Ok(saved)
}

/// Every picture in the library, newest first, each once.
pub fn list(dir: &Path) -> Result<Vec<Item>, String> {
    let all = read_index(dir)?;
    let mut items = all.clone();
    items.sort_by_key(|item| std::cmp::Reverse(item.created));
    let mut shown = std::collections::HashSet::new();
    items.retain(|i| dir.join(&i.file).exists() && shown.insert(i.file.clone()));
    items.iter_mut().for_each(|i| i.name = display_name(&all, &i.file));
    Ok(items)
}

/// One picture can have several records: its name is the one on the newest record that has one.
fn display_name(items: &[Item], file: &str) -> Option<String> {
    items
        .iter()
        .filter(|i| i.file == file && i.name.as_deref().is_some_and(|name| !name.trim().is_empty()))
        // At equal times this takes the record saved last.
        .max_by_key(|i| i.created)
        .and_then(|i| i.name.clone())
}

/// Delete a picture from the library. The tool's original is left alone.
pub fn remove(dir: &Path, file: &str) -> Result<(), String> {
    check_name(file)?;
    let _guard = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    let mut items = read_index(dir)?;
    if !items.iter().any(|i| i.file == file) {
        return Ok(());
    }
    // The file goes first, so one that can't be deleted stays listed for a retry.
    match std::fs::remove_file(dir.join(file)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("could not delete the picture: {e}")),
        _ => {}
    }
    items.retain(|i| i.file != file);
    write_index(dir, &items)
}

/// Set an editable display name without changing the stored file or its source.
pub fn rename(dir: &Path, file: &str, name: &str) -> Result<(), String> {
    check_name(file)?;
    let name = name.trim();
    if name.is_empty() { return Err("Enter a name for this picture.".into()); }
    if name.chars().count() > 160 { return Err("Names must be 160 characters or fewer.".into()); }
    if name.chars().any(char::is_control) { return Err("Names cannot contain control characters.".into()); }
    let _guard = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    let mut items = read_index(dir)?;
    if !dir.join(file).is_file() || !items.iter().any(|i| i.file == file) {
        return Err("This picture is no longer in the Library.".to_string());
    }
    items.iter_mut().filter(|i| i.file == file).for_each(|i| i.name = Some(name.to_string()));
    write_index(dir, &items)
}

/// One plain file name inside the library folder, never a path or the list itself.
fn check_name(file: &str) -> Result<(), String> {
    if file.is_empty() || file.starts_with('.') || file.contains(['/', '\\', ':']) || file.eq_ignore_ascii_case("index.json") {
        return Err(format!("{file} is not in the library"));
    }
    Ok(())
}

/// A missing list is a new library; one that can't be read is an error, so it is never written over.
fn read_index(dir: &Path) -> Result<Vec<Item>, String> {
    Ok(crate::plain_file::read(&dir.join("index.json"))?.unwrap_or_default())
}

fn write_index(dir: &Path, items: &[Item]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("could not make the library folder: {e}"))?;
    crate::plain_file::save(&dir.join("index.json"), &items)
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
        let items = list(&dir).unwrap();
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
        assert_eq!(list(&dir).unwrap().len(), 1);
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
        assert!(list(&dir).unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A library holding one picture, and that picture's file name.
    fn one_picture(root: &Path) -> (PathBuf, String) {
        let dir = root.join("library");
        let source = root.join("pic.gif");
        std::fs::write(&source, b"GIF89a....").unwrap();
        let saved = import(&dir, &source, "pane-1", None).unwrap();
        (dir, saved.file_name().unwrap().to_str().unwrap().to_string())
    }

    #[test]
    fn delete_and_rename_refuse_anything_but_a_plain_file_name() {
        let root = scratch("names");
        let (dir, file) = one_picture(&root);
        let outside = root.join("api-keys.json");
        std::fs::write(&outside, b"secret").unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let index = std::fs::read(dir.join("index.json")).unwrap();
        let absolute = outside.to_string_lossy().into_owned();
        let bad = [
            "", ".", "..", ".hidden", "../api-keys.json", "..\\api-keys.json", "sub\\..\\..\\api-keys.json",
            "sub/../../api-keys.json", "C:api-keys.json", "C:\\api-keys.json", "\\api-keys.json", "file:stream",
            "index.json", "INDEX.Json", absolute.as_str(),
        ];
        for name in bad {
            assert!(remove(&dir, name).is_err(), "delete {name:?}");
            assert!(rename(&dir, name, "New").unwrap_err().ends_with("is not in the library"), "rename {name:?}");
        }
        assert_eq!(std::fs::read(&outside).unwrap(), b"secret");
        assert_eq!(std::fs::read(dir.join("index.json")).unwrap(), index);
        assert!(dir.join(&file).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn delete_leaves_unlisted_files_alone() {
        let root = scratch("unlisted");
        let (dir, _) = one_picture(&root);
        std::fs::write(dir.join("stray.txt"), b"keep").unwrap();
        let index = std::fs::read(dir.join("index.json")).unwrap();
        remove(&dir, "stray.txt").unwrap();
        assert!(dir.join("stray.txt").exists());
        assert_eq!(std::fs::read(dir.join("index.json")).unwrap(), index);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_damaged_list_stops_every_action_and_stays_unchanged() {
        let root = scratch("damaged");
        let (dir, file) = one_picture(&root);
        let other = root.join("other.png");
        std::fs::write(&other, b"\x89PNG\r\n\x1a\nother").unwrap();
        std::fs::write(dir.join("index.json"), b"[{ damaged").unwrap();
        assert!(import(&dir, &other, "pane-1", None).is_err());
        assert!(remove(&dir, &file).is_err());
        assert!(rename(&dir, &file, "New").is_err());
        assert!(list(&dir).is_err());
        assert_eq!(std::fs::read(dir.join("index.json")).unwrap(), b"[{ damaged");
        assert!(dir.join(&file).exists());

        // A list that exists but can't be read at all is not a missing one.
        std::fs::remove_file(dir.join("index.json")).unwrap();
        std::fs::create_dir(dir.join("index.json")).unwrap();
        assert!(import(&dir, &other, "pane-1", None).is_err());
        assert!(remove(&dir, &file).is_err());
        assert!(rename(&dir, &file, "New").is_err());
        assert!(list(&dir).is_err());
        assert!(dir.join(&file).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failed_save_keeps_the_old_list_and_delete_can_be_finished() {
        let root = scratch("failed-save");
        let (dir, file) = one_picture(&root);
        let index = std::fs::read(dir.join("index.json")).unwrap();
        // A folder where the temporary file goes makes the save fail.
        let blocker = dir.join(format!("index.json.tmp-{}", std::process::id()));
        std::fs::create_dir(&blocker).unwrap();
        assert!(rename(&dir, &file, "New").is_err());
        assert!(remove(&dir, &file).is_err());
        assert_eq!(std::fs::read(dir.join("index.json")).unwrap(), index);
        assert!(list(&dir).unwrap().is_empty(), "a deleted file is not shown");
        std::fs::remove_dir(&blocker).unwrap();
        remove(&dir, &file).unwrap();
        assert_eq!(read_index(&dir).unwrap(), vec![]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_file_stays_listed_and_can_be_deleted_later() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = scratch("locked");
        let (dir, file) = one_picture(&root);
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join(&file)).unwrap();
        assert!(remove(&dir, &file).is_err());
        assert_eq!(read_index(&dir).unwrap().len(), 1);
        drop(lock);
        assert_eq!(list(&dir).unwrap().len(), 1);
        remove(&dir, &file).unwrap();
        assert!(!dir.join(&file).exists() && list(&dir).unwrap().is_empty());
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
        let item = list(&dir).unwrap().remove(0);
        assert_eq!(item.name.as_deref(), Some("A better name"));
        assert_eq!(item.file, file);
        assert_eq!(item.source, source.to_string_lossy());
        assert_eq!(std::fs::read(&saved).unwrap(), b"\x89PNG\r\n\x1a\nexample");
        assert!(rename(&dir, &file, "  ").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    const PICTURE: &[u8] = b"GIF89a....";

    fn import_bytes(root: &Path, source: &str, bytes: &[u8]) -> PathBuf {
        std::fs::write(root.join(source), bytes).unwrap();
        import(&root.join("library"), &root.join(source), "pane-1", None).unwrap()
    }

    /// Give each record, in file order, a fixed time and name: quick imports can share a time.
    fn set_records(dir: &Path, records: &[(u64, Option<&str>)]) {
        let mut items = read_index(dir).unwrap();
        assert_eq!(items.len(), records.len());
        for (item, (created, name)) in items.iter_mut().zip(records) {
            item.created = *created;
            item.name = name.map(str::to_string);
        }
        write_index(dir, &items).unwrap();
    }

    fn names(items: Vec<Item>) -> Vec<Option<String>> {
        items.into_iter().map(|i| i.name).collect()
    }

    /// One picture imported from `a.gif` and then `b.gif`, with these times and names.
    fn two_records(root: &Path, records: [(u64, Option<&str>); 2]) -> (PathBuf, String) {
        let dir = root.join("library");
        let saved = import_bytes(root, "a.gif", PICTURE);
        import_bytes(root, "b.gif", PICTURE);
        set_records(&dir, &records);
        (dir, saved.file_name().unwrap().to_str().unwrap().to_string())
    }

    #[test]
    fn rename_reaches_every_record_of_the_picture() {
        let root = scratch("rename-all");
        let (dir, file) = two_records(&root, [(1, None), (2, None)]);
        rename(&dir, &file, "Apple").unwrap();
        assert_eq!(names(list(&dir).unwrap()), [Some("Apple".into())]);
        assert_eq!(names(read_index(&dir).unwrap()), [Some("Apple".into()), Some("Apple".into())]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_picture_that_arrives_again_keeps_its_name() {
        let root = scratch("again");
        let (dir, file) = one_picture(&root);
        rename(&dir, &file, "Apple").unwrap();
        set_records(&dir, &[(1, Some("Apple"))]);
        import_bytes(&root, "again.gif", PICTURE);
        assert_eq!(names(list(&dir).unwrap()), [Some("Apple".into())]);
        assert_eq!(names(read_index(&dir).unwrap()), [Some("Apple".into()), Some("Apple".into())]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_hidden_old_name_is_shown_again() {
        for (test, blank) in [("hidden-none", None), ("hidden-blank", Some("  "))] {
            let root = scratch(test);
            let (dir, _) = two_records(&root, [(1, Some("Apple")), (2, blank)]);
            assert_eq!(names(list(&dir).unwrap()), [Some("Apple".into())]);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn the_newest_of_two_names_wins() {
        let root = scratch("two-names");
        // The newer record comes first, so file order alone would pick the wrong one.
        let (dir, _) = two_records(&root, [(2, Some("Newer")), (1, Some("Older"))]);
        assert_eq!(names(list(&dir).unwrap()), [Some("Newer".into())]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn at_equal_times_the_last_saved_record_names_the_picture() {
        let root = scratch("equal-times");
        let (dir, _) = two_records(&root, [(1, Some("First")), (1, Some("Last"))]);
        assert_eq!(names(list(&dir).unwrap()), [Some("Last".into())]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reimporting_a_missing_copy_keeps_its_only_name() {
        let root = scratch("missing-copy");
        let (dir, file) = one_picture(&root);
        set_records(&dir, &[(1, Some("Apple"))]);
        std::fs::remove_file(dir.join(file)).unwrap();
        import(&dir, &root.join("pic.gif"), "pane-1", None).unwrap();
        assert_eq!(names(list(&dir).unwrap()), [Some("Apple".into())]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_changed_source_leaves_the_name_with_the_old_picture() {
        let root = scratch("changed");
        // Only the record about to be replaced has the name.
        let (dir, file) = two_records(&root, [(1, Some("Apple")), (2, None)]);
        std::fs::remove_file(dir.join(&file)).unwrap();
        let changed = import_bytes(&root, "a.gif", b"GIF89a changed");
        assert_ne!(changed, dir.join(&file));
        assert_eq!(names(list(&dir).unwrap()), [None], "the new picture has no name");
        import(&dir, &root.join("b.gif"), "pane-1", None).unwrap();
        assert_eq!(import_bytes(&root, "c.gif", PICTURE), dir.join(&file));
        let old = list(&dir).unwrap().into_iter().find(|i| i.file == file).unwrap();
        assert_eq!(old.name.as_deref(), Some("Apple"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn names_never_move_between_pictures() {
        let root = scratch("separate");
        let (dir, file) = one_picture(&root);
        let other = import_bytes(&root, "other.gif", b"GIF89a other");
        set_records(&dir, &[(1, None), (2, None)]);
        rename(&dir, &file, "Apple").unwrap();
        import_bytes(&root, "other-again.gif", b"GIF89a other");
        for item in list(&dir).unwrap() {
            let expected = (item.file == file).then_some("Apple");
            assert_eq!(item.name.as_deref(), expected);
        }
        assert!(read_index(&dir).unwrap().iter().all(|i| i.name.is_some() == (dir.join(&i.file) != other)));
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
        let items = list(&dir).unwrap();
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
        let items = list(&dir).unwrap();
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
