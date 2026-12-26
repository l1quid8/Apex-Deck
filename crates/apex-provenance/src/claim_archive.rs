//! Consumed submission keys that no longer fit in the signed checkpoint.
//!
//! The checkpoint names each key in full and has room for 200,000. A computer
//! that used them all could record nothing more. Now the full list moves into a
//! segment here and the checkpoint starts an empty one. A segment holds the first
//! 128 bits of each key (a SHA-256), a quarter of the space. The signed checkpoint
//! names the count and digest of every segment, so none can be left out, cut
//! short, or changed. Two keys that share those 128 bits could only make the
//! broker refuse a new submission, never accept an old one.
use crate::B64;
use base64::Engine;
use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::sync::Arc;

const KEY: usize = 16;

/// What the signed checkpoint says of one segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seal {
    pub claims: u64,
    pub sha256: String,
}

/// Sorted keys. Shared, so a copy of the journal does not copy them.
#[derive(Debug, Clone)]
pub(crate) struct Segment(Arc<[u8]>);

fn short(key: &str) -> Option<[u8; KEY]> {
    if key.len() != 64 || !key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    u128::from_str_radix(&key[..2 * KEY], 16)
        .ok()
        .map(u128::to_be_bytes)
}

impl Segment {
    pub(crate) fn new<'a>(keys: impl Iterator<Item = &'a String>) -> Result<Self, String> {
        let mut keys = keys
            .map(|key| short(key).ok_or("Invalid consumed key"))
            .collect::<Result<Vec<_>, _>>()?;
        keys.sort_unstable();
        Ok(Self(keys.concat().into()))
    }
    pub(crate) fn seal(&self) -> Seal {
        Seal {
            claims: (self.0.len() / KEY) as u64,
            sha256: format!("{:x}", Sha256::digest(&self.0)),
        }
    }
    /// Only what the signed checkpoint sealed, in order, is ever searched.
    pub(crate) fn open(text: &str) -> Result<Self, String> {
        let bytes = B64.decode(text).map_err(|_| "Invalid claim archive")?;
        let sorted = bytes
            .chunks(KEY)
            .zip(bytes.chunks(KEY).skip(1))
            .all(|(a, b)| a <= b);
        if bytes.is_empty() || bytes.len() % KEY != 0 || !sorted {
            return Err("Invalid claim archive".into());
        }
        Ok(Self(bytes.into()))
    }
    pub(crate) fn contains(&self, key: &str) -> bool {
        let Some(key) = short(key) else { return false };
        let at = |i: usize| &self.0[i * KEY..(i + 1) * KEY];
        let (mut low, mut high) = (0, self.0.len() / KEY);
        while low < high {
            let middle = low + (high - low) / 2;
            match at(middle).cmp(&key[..]) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => return true,
            }
        }
        false
    }
}
impl Serialize for Segment {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&B64.encode(&self.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(i: u32) -> String {
        format!("{:x}", Sha256::digest(i.to_le_bytes()))
    }

    #[test]
    fn a_segment_finds_each_of_its_keys_and_no_other() {
        let keys: Vec<_> = (0..1000).map(key).collect();
        let made = Segment::new(keys.iter()).unwrap();
        let text = serde_json::to_value(&made).unwrap();
        let segment = Segment::open(text.as_str().unwrap()).unwrap();
        assert_eq!(segment.seal(), made.seal());
        assert_eq!(segment.seal().claims, 1000);
        assert!(keys.iter().all(|key| segment.contains(key)));
        assert!((1000..3000).all(|i| !segment.contains(&key(i))));
        for odd in [
            "",
            "a",
            &keys[0][..63],
            &keys[0].to_uppercase(),
            &format!("+{}", &keys[0][1..]),
        ] {
            assert!(!segment.contains(odd), "{odd}");
        }
    }

    #[test]
    fn a_damaged_segment_does_not_open() {
        let (low, high) = ([1u8; KEY], [2u8; KEY]);
        assert!(Segment::open(&B64.encode([low, high].concat())).is_ok());
        for bytes in [vec![], low[1..].to_vec(), [high, low].concat()] {
            assert!(Segment::open(&B64.encode(bytes)).is_err());
        }
        assert!(Segment::open("not base64!").is_err());
        assert!(Segment::new(["short".to_string()].iter()).is_err());
    }
}
