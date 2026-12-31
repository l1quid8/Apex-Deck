use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const RANDOM_BYTES: usize = 32;
const CODE_SPACE: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum Side {
    Phone = 1,
    Computer = 2,
}

impl Side {
    fn other(self) -> Self {
        match self {
            Self::Phone => Self::Computer,
            Self::Computer => Self::Phone,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commitment {
    pub side: Side,
    pub binding: [u8; 32],
    pub digest: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reveal {
    pub side: Side,
    pub binding: [u8; 32],
    pub random: [u8; RANDOM_BYTES],
}

pub struct PendingMatch {
    side: Side,
    binding: [u8; 32],
    random: [u8; RANDOM_BYTES],
}

pub struct LockedMatch {
    side: Side,
    binding: [u8; 32],
    random: [u8; RANDOM_BYTES],
    peer: Commitment,
}

pub struct MatchedCode {
    choices: Option<[String; 3]>,
    digest: [u8; 32],
    digits: u32,
    binding: [u8; 32],
    side: Side,
}

impl PendingMatch {
    pub fn begin(side: Side, binding: [u8; 32]) -> Result<Self, String> {
        let mut random = [0; RANDOM_BYTES];
        SystemRandom::new()
            .fill(&mut random)
            .map_err(|_| "secure random generation failed".to_string())?;
        Ok(Self {
            side,
            binding,
            random,
        })
    }

    pub fn commitment(&self) -> Commitment {
        Commitment {
            side: self.side,
            binding: self.binding,
            digest: commitment_digest(self.side, &self.binding, &self.random),
        }
    }

    pub fn lock(self, peer: Commitment) -> Result<LockedMatch, String> {
        if peer.side != self.side.other() {
            return Err("peer commitment has the wrong side".into());
        }
        if peer.binding != self.binding {
            return Err("peer commitment has a different binding".into());
        }
        Ok(LockedMatch {
            side: self.side,
            binding: self.binding,
            random: self.random,
            peer,
        })
    }
}

impl LockedMatch {
    pub fn reveal(&self) -> Reveal {
        Reveal {
            side: self.side,
            binding: self.binding,
            random: self.random,
        }
    }

    pub fn finish(self, peer: Reveal) -> Result<MatchedCode, String> {
        if peer.side != self.side.other() {
            return Err("peer reveal has the wrong side".into());
        }
        if peer.binding != self.binding {
            return Err("peer reveal has a different binding".into());
        }
        if commitment_digest(peer.side, &peer.binding, &peer.random) != self.peer.digest {
            return Err("peer reveal does not match its commitment".into());
        }

        let (phone, computer) = match self.side {
            Side::Phone => (&self.random, &peer.random),
            Side::Computer => (&peer.random, &self.random),
        };
        let digest = transcript_digest(&self.binding, phone, computer);
        let digits = code_from_digest(&digest);
        Ok(MatchedCode {
            choices: (self.side == Side::Phone)
                .then(|| phone_choices(digits))
                .transpose()?,
            digest,
            digits,
            binding: self.binding,
            side: self.side,
        })
    }
}

impl MatchedCode {
    pub fn digits(&self) -> String {
        format!("{:06}", self.digits)
    }

    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }

    pub fn binding(&self) -> [u8; 32] {
        self.binding
    }

    pub fn side(&self) -> Side {
        self.side
    }

    /// Return the same decoys when the sheet reopens. Regenerating them
    /// would reveal the common number without looking at the computer.
    pub fn choices(&self) -> Result<[String; 3], String> {
        self.choices
            .clone()
            .ok_or_else(|| "Only the phone has number choices".into())
    }
}

fn phone_choices(digits: u32) -> Result<[String; 3], String> {
    let rng = SystemRandom::new();
    let mut choices = vec![digits];
    while choices.len() < 3 {
        let candidate = random_below(&rng, CODE_SPACE as u32)?;
        if !choices.contains(&candidate) {
            choices.push(candidate);
        }
    }

    // Fisher-Yates with rejection sampling gives the actual code a uniform slot.
    for end in (1..choices.len()).rev() {
        let index = random_below(&rng, end as u32 + 1)? as usize;
        choices.swap(end, index);
    }
    Ok([
        format!("{:06}", choices[0]),
        format!("{:06}", choices[1]),
        format!("{:06}", choices[2]),
    ])
}

fn random_below(rng: &SystemRandom, upper: u32) -> Result<u32, String> {
    let range = u32::MAX as u64 + 1;
    let limit = range / upper as u64 * upper as u64;
    loop {
        let mut bytes = [0; 4];
        rng.fill(&mut bytes)
            .map_err(|_| "secure random generation failed".to_string())?;
        let value = u32::from_be_bytes(bytes) as u64;
        if value < limit {
            return Ok((value % upper as u64) as u32);
        }
    }
}

fn commitment_digest(side: Side, binding: &[u8; 32], random: &[u8; RANDOM_BYTES]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"apex-deck/alfred-membership/commit/v1\0");
    hash.update([side as u8]);
    hash.update(binding);
    hash.update(random);
    hash.finalize().into()
}

fn transcript_digest(
    binding: &[u8; 32],
    phone: &[u8; RANDOM_BYTES],
    computer: &[u8; RANDOM_BYTES],
) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"apex-deck/alfred-membership/match/v1\0");
    hash.update(binding);
    hash.update(phone);
    hash.update(computer);
    hash.finalize().into()
}

fn code_from_digest(digest: &[u8; 32]) -> u32 {
    // Rehash with a counter if necessary to avoid modulo bias in six digits.
    let limit = u64::MAX - (u64::MAX % CODE_SPACE);
    let mut candidate = *digest;
    let mut counter = 0u32;
    loop {
        let value = u64::from_be_bytes(candidate[..8].try_into().expect("fixed slice length"));
        if value < limit {
            return (value % CODE_SPACE) as u32;
        }
        let mut hash = Sha256::new();
        hash.update(b"apex-deck/alfred-membership/code/v1\0");
        hash.update(digest);
        hash.update(counter.to_be_bytes());
        candidate = hash.finalize().into();
        counter = counter.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(binding: [u8; 32]) -> (LockedMatch, LockedMatch) {
        let phone = PendingMatch::begin(Side::Phone, binding).unwrap();
        let computer = PendingMatch::begin(Side::Computer, binding).unwrap();
        let phone_commitment = phone.commitment();
        let computer_commitment = computer.commitment();
        let phone_lock = phone.lock(computer_commitment).unwrap();
        let computer_lock = computer.lock(phone_commitment).unwrap();
        (phone_lock, computer_lock)
    }

    #[test]
    fn both_sides_derive_the_same_six_digit_code_and_digest() {
        let (phone, computer) = pair([7; 32]);
        let phone_reveal = phone.reveal();
        let phone_code = phone.finish(computer.reveal()).unwrap();
        let computer_code = computer.finish(phone_reveal).unwrap();
        assert_eq!(phone_code.digits(), computer_code.digits());
        assert_eq!(phone_code.digits().len(), 6);
        assert!(phone_code
            .digits()
            .bytes()
            .all(|byte| byte.is_ascii_digit()));
        assert_eq!(phone_code.digest(), computer_code.digest());
        assert_eq!(phone_code.side(), Side::Phone);
        assert_eq!(computer_code.side(), Side::Computer);
        assert_eq!(phone_code.binding(), [7; 32]);
        assert_eq!(computer_code.binding(), [7; 32]);
        let choices = phone_code.choices().unwrap();
        assert_eq!(choices, phone_code.choices().unwrap());
        assert!(choices.contains(&phone_code.digits()));
        assert_eq!(
            choices
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            3
        );
        assert!(computer_code.choices().is_err());
    }

    #[test]
    fn lock_rejects_wrong_side_and_binding() {
        let phone = PendingMatch::begin(Side::Phone, [1; 32]).unwrap();
        let wrong_side = PendingMatch::begin(Side::Phone, [1; 32]).unwrap();
        assert!(phone.lock(wrong_side.commitment()).is_err());

        let phone = PendingMatch::begin(Side::Phone, [1; 32]).unwrap();
        let wrong_binding = PendingMatch::begin(Side::Computer, [2; 32]).unwrap();
        assert!(phone.lock(wrong_binding.commitment()).is_err());
    }

    #[test]
    fn finish_rejects_wrong_side_binding_and_random() {
        let (phone, computer) = pair([3; 32]);
        let mut wrong_side = computer.reveal();
        wrong_side.side = Side::Phone;
        assert!(phone.finish(wrong_side).is_err());

        let (phone, computer) = pair([3; 32]);
        let mut wrong_binding = computer.reveal();
        wrong_binding.binding = [4; 32];
        assert!(phone.finish(wrong_binding).is_err());

        let (phone, computer) = pair([3; 32]);
        let mut wrong_random = computer.reveal();
        wrong_random.random[0] ^= 1;
        assert!(phone.finish(wrong_random).is_err());
    }

    #[test]
    fn matched_code_is_bound_to_enrollment_record() {
        let (phone_a, computer_a) = pair([5; 32]);
        let code_a = phone_a.finish(computer_a.reveal()).unwrap();
        let (phone_b, computer_b) = pair([6; 32]);
        let code_b = phone_b.finish(computer_b.reveal()).unwrap();
        assert_ne!(code_a.digest(), code_b.digest());
    }
}
