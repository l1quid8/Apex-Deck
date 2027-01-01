use super::{Result, INVALID};
use crate::{
    host::MAX_ATTACHMENT,
    personal::{EventSource, PersonalAssistant},
    Host,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::{ErrorKind, Read, Write},
    path::Path,
};

pub(super) const KEPT: &str = "[Attachment kept on its original machine]";
const UNAVAILABLE: &str =
    "An attachment is unavailable or changed. Review the file selection again.";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "AlfredTransferAsset")]
pub struct Asset {
    pub message_id: String,
    pub line: usize,
    pub name: String,
    pub bytes: usize,
    pub sha256: String,
    pub image: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Blob {
    pub asset: Asset,
    data: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Receipt {
    attempt: String,
    message_id: String,
    line: usize,
    hash: String,
    bytes: usize,
}

fn directory(host: &Host, id: &str, create: bool) -> Result<Dir> {
    if crate::export::safe_file_name(id)? != id || id.contains(':') {
        return Err(UNAVAILABLE.into());
    }
    let mut dir = Dir::open_ambient_dir(host.data_dir(), cap_std::ambient_authority())
        .map_err(|_| UNAVAILABLE)?;
    for part in ["attachments", id] {
        if create {
            match dir.create_dir(part) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(_) => return Err(UNAVAILABLE.into()),
            }
        }
        dir = dir.open_dir_nofollow(part).map_err(|_| UNAVAILABLE)?;
    }
    Ok(dir)
}

fn read(dir: &Dir, name: &str) -> Result<Vec<u8>> {
    if crate::export::safe_file_name(name)? != name
        || name.contains(':')
        || name.chars().any(char::is_control)
    {
        return Err(UNAVAILABLE.into());
    }
    let metadata = dir.symlink_metadata(name).map_err(|_| UNAVAILABLE)?;
    if !metadata.is_file() || metadata.len() > MAX_ATTACHMENT as u64 {
        return Err(UNAVAILABLE.into());
    }
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = dir.open_with(name, &options).map_err(|_| UNAVAILABLE)?;
    let metadata = file.metadata().map_err(|_| UNAVAILABLE)?;
    if !metadata.is_file() || metadata.len() > MAX_ATTACHMENT as u64 {
        return Err(UNAVAILABLE.into());
    }
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(UNAVAILABLE.into());
        }
    }
    let mut bytes = vec![];
    file.take(MAX_ATTACHMENT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    if bytes.is_empty() || bytes.len() > MAX_ATTACHMENT || bytes.len() as u64 != metadata.len() {
        return Err(UNAVAILABLE.into());
    }
    Ok(bytes)
}

fn kind(name: &str, bytes: &[u8], image: bool) -> Result<&'static str> {
    let ext = name
        .rsplit_once('.')
        .ok_or(UNAVAILABLE)?
        .1
        .to_ascii_lowercase();
    if image {
        let format = image::guess_format(bytes).map_err(|_| UNAVAILABLE)?;
        let ext = match (ext.as_str(), format) {
            ("png", image::ImageFormat::Png) => "png",
            ("jpg" | "jpeg", image::ImageFormat::Jpeg) => "jpg",
            ("webp", image::ImageFormat::WebP) => "webp",
            _ => return Err(UNAVAILABLE.into()),
        };
        let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
            .into_dimensions()
            .map_err(|_| UNAVAILABLE)?;
        if w > 0 && h > 0 {
            return Ok(ext);
        }
    } else if ext == "txt"
        && std::str::from_utf8(bytes).is_ok_and(|text| {
            !text
                .chars()
                .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
        })
    {
        return Ok("txt");
    } else if ext == "pdf"
        && (bytes.starts_with(b"%PDF-1.") || bytes.starts_with(b"%PDF-2."))
        && bytes.trim_ascii_end().ends_with(b"%%EOF")
    {
        return Ok("pdf");
    }
    Err(UNAVAILABLE.into())
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn managed(
    host: &Host,
    a: &PersonalAssistant,
    dir: &Dir,
    message_id: &str,
    line: usize,
) -> Result<(Asset, Vec<u8>)> {
    let message = a
        .messages
        .iter()
        .find(|m| m.id == message_id && m.role == "human")
        .ok_or(UNAVAILABLE)?;
    let marker = message.text.lines().nth(line).ok_or(UNAVAILABLE)?;
    let (image, raw) = if let Some(file) = marker.strip_prefix("Attached image: ") {
        (true, file)
    } else if let Some(file) = marker.strip_prefix("Attached file: ") {
        (false, file)
    } else {
        return Err(UNAVAILABLE.into());
    };
    let path = Path::new(raw);
    let root = host.data_dir().join("attachments").join(&a.id);
    if path.parent() != Some(root.as_path()) {
        return Err(UNAVAILABLE.into());
    }
    let name = path
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or(UNAVAILABLE)?;
    let bytes = read(dir, name)?;
    kind(name, &bytes, image)?;
    Ok((
        Asset {
            message_id: message_id.into(),
            line,
            name: name.into(),
            bytes: bytes.len(),
            sha256: hash(&bytes),
            image,
        },
        bytes,
    ))
}

pub(super) fn list(
    host: &Host,
    a: &PersonalAssistant,
    history: &[Receipt],
    returning: Option<&str>,
) -> Vec<Asset> {
    let Ok(dir) = directory(host, &a.id, false) else {
        return vec![];
    };
    let mut assets = Vec::new();
    for message in a.messages.iter().filter(|m| m.role == "human") {
        for (line, marker) in message.text.lines().enumerate() {
            if !marker.starts_with("Attached ")
                || history.iter().any(|r| {
                    Some(r.attempt.as_str()) == returning
                        && r.message_id == message.id
                        && r.line == line
                })
            {
                continue;
            }
            if let Ok((asset, _)) = managed(host, a, &dir, &message.id, line) {
                assets.push(asset);
            }
        }
    }
    assets
}

pub(super) fn capture(
    host: &Host,
    a: &PersonalAssistant,
    selected: &[Asset],
    available: &[Asset],
) -> Result<Vec<Blob>> {
    if selected.is_empty() {
        return Ok(vec![]);
    }
    let dir = directory(host, &a.id, false)?;
    let mut total = 0usize;
    let mut files = vec![];
    for selection in selected {
        if !available.contains(selection) {
            return Err(UNAVAILABLE.into());
        }
        let (asset, bytes) = managed(host, a, &dir, &selection.message_id, selection.line)?;
        total = total.saturating_add(bytes.len());
        if total > MAX_ATTACHMENT {
            return Err("Select up to 20 MB of managed files for this move.".into());
        }
        if &asset != selection {
            return Err(UNAVAILABLE.into());
        }
        files.push(Blob {
            asset,
            data: STANDARD.encode(bytes),
        });
    }
    verify(&files)?;
    Ok(files)
}

impl Blob {
    fn decode(&self) -> Result<(Vec<u8>, String)> {
        let bytes = STANDARD.decode(&self.data).map_err(|_| INVALID)?;
        if bytes.is_empty() || bytes.len() != self.asset.bytes || hash(&bytes) != self.asset.sha256
        {
            return Err(INVALID.into());
        }
        let ext = kind(&self.asset.name, &bytes, self.asset.image)?;
        let name = format!("alfred-{}.{}", self.asset.sha256, ext);
        Ok((bytes, name))
    }
}

pub(super) fn verify(files: &[Blob]) -> Result<()> {
    let mut total = 0usize;
    let mut seen = BTreeSet::new();
    for file in files {
        total = total.saturating_add(file.asset.bytes);
        if total > MAX_ATTACHMENT
            || !seen.insert((&file.asset.message_id, file.asset.line))
            || file.data.len() > MAX_ATTACHMENT.div_ceil(3) * 4
        {
            return Err(INVALID.into());
        }
        file.decode()?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Install {
    CheckReturn,
    Publish,
}

fn save(dir: &Dir, name: &str, bytes: &[u8], mode: Install) -> Result<()> {
    match dir.symlink_metadata(name) {
        Ok(_) if read(dir, name)? == bytes => return Ok(()),
        Ok(_) => return Err(
            "A different file already exists at the destination. Resolve the conflict and retry."
                .into(),
        ),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err(UNAVAILABLE.into()),
    }
    let mut random = [0; 16];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut random)
        .map_err(|_| UNAVAILABLE)?;
    let temp = format!(".alfred-{:032x}.part", u128::from_be_bytes(random));
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .follow(FollowSymlinks::No);
    let mut file = dir.open_with(&temp, &options).map_err(|_| UNAVAILABLE)?;
    let result = (|| {
        if mode == Install::CheckReturn {
            let probe = format!("{temp}.probe");
            dir.hard_link(&temp, dir, &probe)?;
            dir.remove_file(&probe)?;
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        if mode == Install::Publish {
            dir.hard_link(&temp, dir, name)?;
        }
        std::io::Result::Ok(())
    })();
    drop(file);
    dir.remove_file(&temp).map_err(|_| UNAVAILABLE)?;
    if result.is_err() || (mode == Install::Publish && read(dir, name)? != bytes) {
        return Err(
            "The imported file could not be verified. The new copy remains inactive.".into(),
        );
    }
    Ok(())
}

fn link(text: &mut String, index: usize, new_line: &str) -> Result<()> {
    let mut lines = text.split('\n').collect::<Vec<_>>();
    if lines.get(index) != Some(&KEPT) {
        return Err(INVALID.into());
    }
    lines[index] = new_line;
    *text = lines.join("\n");
    Ok(())
}

pub(super) fn write(host: &Host, id: &str, files: &[Blob], mode: Install) -> Result<()> {
    for file in files {
        let (bytes, name) = file.decode()?;
        let dir = directory(host, id, true)?;
        save(&dir, &name, &bytes, mode)?;
    }
    Ok(())
}

/// Resolve links and validate receipts in memory, with no filesystem effects.
pub(super) fn prepare(
    host: &Host,
    a: &mut PersonalAssistant,
    attempt: &str,
    files: &[Blob],
) -> Result<Vec<Receipt>> {
    verify(files)?;
    let mut receipts = vec![];
    for file in files {
        let (_, name) = file.decode()?;
        let asset = &file.asset;
        let message = a
            .messages
            .iter_mut()
            .find(|m| m.id == asset.message_id && m.role == "human")
            .ok_or(INVALID)?;
        let path = host.data_dir().join("attachments").join(&a.id).join(&name);
        let path = path.to_str().ok_or(INVALID)?;
        if path.contains(['\n', '\r']) {
            return Err(INVALID.into());
        }
        let marker = format!(
            "Attached {}: {path}",
            if asset.image { "image" } else { "file" }
        );
        link(&mut message.text, asset.line, &marker)?;
        if let Some(event) = a
            .events
            .iter_mut()
            .find(|e| Some(&e.id) == message.event_id.as_ref())
        {
            let EventSource::Human { text, .. } = &mut event.source else {
                return Err(INVALID.into());
            };
            link(text, asset.line, &marker)?;
        }
        receipts.push(Receipt {
            attempt: attempt.into(),
            message_id: asset.message_id.clone(),
            line: asset.line,
            hash: asset.sha256.clone(),
            bytes: asset.bytes,
        });
    }
    Ok(receipts)
}
