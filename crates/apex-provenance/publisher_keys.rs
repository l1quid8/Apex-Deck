// The rules for linux-publisher-keys.json, checked by every build. A build
// with a wrong list would refuse every update, or take one channel's
// releases for the other's.

/// Every channel has a list, each key in it can be a real Ed25519 key, and
/// no key is listed twice, above all not for both channels.
pub fn check(keys: &serde_json::Value) -> Result<(), String> {
    let mut seen: Vec<(&str, &str)> = Vec::new();
    for channel in ["stable", "nightly"] {
        let list = keys[channel].as_array().ok_or(format!("{channel} needs a list"))?;
        for key in list {
            let key = key.as_str().ok_or(format!("a {channel} key is not text"))?;
            if !is_public_key(key) {
                return Err(format!("the {channel} key {key} is not an Ed25519 public key"));
            }
            if let Some((_, other)) = seen.iter().find(|(known, _)| *known == key) {
                return Err(format!("the key {key} is listed for {other} and for {channel}: each channel needs its own"));
            }
            seen.push((key, channel));
        }
    }
    Ok(())
}

/// Whether this is base64 for 32 bytes that name a usable point on the
/// curve. About half of all wrong keys name none.
pub fn is_public_key(text: &str) -> bool {
    let Some(mut bytes) = decode(text) else { return false };
    bytes[31] &= 0x7f;
    let y = Number(std::array::from_fn(|i| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap())));
    if y.0 != y.reduced().0 {
        return false;
    }
    // x^2 = (y^2 - 1) / (d y^2 + 1) needs a root, and u/v has one exactly
    // when u*v does.
    let square = y.times(&y);
    let u = square.plus(&minus(1));
    let v = square.times(&d()).plus(&number(1));
    let product = u.times(&v);
    // The points that everyone could sign for: y is 0, 1, -1, or one of the
    // two of order eight.
    let small = [number(0), number(1), minus(1)].iter().any(|bad| bad.0 == y.0) || {
        // y^4 d + 2 y^2 - 1 = 0 marks those of order eight.
        let doubled = square.times(&square).times(&d()).plus(&square).plus(&square).plus(&minus(1));
        doubled.reduced().0 == [0; 8]
    };
    !small && product.power_half().0 == number(1).0
}

/// 43 characters and one `=`, with nothing left over in the last one.
fn decode(text: &str) -> Option<[u8; 32]> {
    let data = text.strip_suffix('=').filter(|data| data.len() == 43)?;
    let mut out = Vec::new();
    let (mut held, mut bits) = (0u32, 0);
    for c in data.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    (held == 0).then(|| out.try_into().ok()).flatten()
}

/// A number modulo 2^255 - 19, lowest 32 bits first.
#[derive(Clone, Copy)]
struct Number([u32; 8]);

const PRIME: [u32; 8] = [0xffff_ffed, 0xffff_ffff, 0xffff_ffff, 0xffff_ffff, 0xffff_ffff, 0xffff_ffff, 0xffff_ffff, 0x7fff_ffff];

fn number(value: u32) -> Number {
    Number([value, 0, 0, 0, 0, 0, 0, 0])
}

fn minus(value: u32) -> Number {
    let mut out = PRIME;
    out[0] -= value;
    Number(out)
}

/// -121665 / 121666.
fn d() -> Number {
    Number([0x135978a3, 0x75eb4dca, 0x4141d8ab, 0x00700a4d, 0x7779e898, 0x8cc74079, 0x2b6ffe73, 0x52036cee])
}

impl Number {
    fn reduced(mut self) -> Self {
        while self.0.iter().rev().ge(PRIME.iter().rev()) {
            let mut borrow = 0i64;
            for (digit, prime) in self.0.iter_mut().zip(PRIME) {
                let value = i64::from(*digit) - i64::from(prime) + borrow;
                *digit = value as u32;
                borrow = value >> 32;
            }
        }
        self
    }

    fn plus(&self, other: &Self) -> Self {
        let mut wide = [0u64; 16];
        for i in 0..8 {
            wide[i] = u64::from(self.0[i]) + u64::from(other.0[i]);
        }
        fold(wide)
    }

    fn times(&self, other: &Self) -> Self {
        let mut wide = [0u64; 16];
        for i in 0..8 {
            let mut carry = 0u64;
            for j in 0..8 {
                let value = u64::from(self.0[i]) * u64::from(other.0[j]) + wide[i + j] + carry;
                wide[i + j] = value & 0xffff_ffff;
                carry = value >> 32;
            }
            wide[i + 8] = carry;
        }
        fold(wide)
    }

    /// To the power (p - 1) / 2, which is 2^254 - 10: 1 for a square.
    fn power_half(&self) -> Self {
        let mut out = number(1);
        for bit in (0..254).rev() {
            out = out.times(&out);
            // 2^254 - 10 is all ones down to its last four bits, 0110.
            if bit > 3 || bit == 2 || bit == 1 {
                out = out.times(self);
            }
        }
        out
    }
}

/// 2^256 is 38 here, so the upper half comes back in 38 times.
fn fold(mut wide: [u64; 16]) -> Number {
    loop {
        let mut carry = 0u64;
        for i in 0..8 {
            let value = wide[i] + wide[i + 8] * 38 + carry;
            wide[i] = value & 0xffff_ffff;
            carry = value >> 32;
            wide[i + 8] = 0;
        }
        wide[8] = carry;
        if carry == 0 {
            return Number(std::array::from_fn(|i| wide[i] as u32)).reduced();
        }
    }
}
