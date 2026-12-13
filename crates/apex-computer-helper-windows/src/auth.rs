//! Each endpoint proves knowledge of the turn token over two fresh nonces.
use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

pub const SECRET_LEN: usize = 32;
pub const NONCE_LEN: usize = 32;
pub fn valid_token(token: &str) -> bool {
    token.len() == 2 * SECRET_LEN && token.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A fresh random value from the operating system's generator.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    // getrandom only fails if the OS entropy source is broken, which is not a
    // state to continue in.
    getrandom::fill(&mut bytes).expect("operating system random source");
    bytes
}

pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from_digit((byte >> 4) as u32, 16).unwrap());
        out.push(char::from_digit((byte & 0x0f) as u32, 16).unwrap());
    }
    out
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(text.len() / 2);
    for pair in bytes.chunks(2) {
        let high = (pair[0] as char).to_digit(16)?;
        let low = (pair[1] as char).to_digit(16)?;
        out.push((high * 16 + low) as u8);
    }
    Some(out)
}

fn tag(secret: &[u8], side: &str, client_nonce: &[u8], server_nonce: &[u8]) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC takes any key length");
    mac.update(side.as_bytes());
    mac.update(b"|");
    mac.update(client_nonce);
    mac.update(b"|");
    mac.update(server_nonce);
    mac.finalize().into_bytes().into()
}

/// What the helper sends back so the caller can prove it reached the real one.
pub fn server_proof(secret: &[u8], client_nonce: &[u8], server_nonce: &[u8]) -> String {
    hex(&tag(secret, "server", client_nonce, server_nonce))
}

/// What the caller sends back so the helper can prove it reached a real caller.
pub fn client_proof(secret: &[u8], client_nonce: &[u8], server_nonce: &[u8]) -> String {
    hex(&tag(secret, "client", client_nonce, server_nonce))
}

/// Constant-time comparison, so a wrong proof leaks nothing about the right one.
pub fn proofs_match(expected: &str, offered: &str) -> bool {
    ct_eq(expected.as_bytes(), offered.as_bytes())
}

/// Compares two byte strings without an early exit.
fn ct_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        difference |= a ^ b;
    }
    difference == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        let bytes = [0u8, 1, 15, 16, 255];
        assert_eq!(unhex(&hex(&bytes)).unwrap(), bytes);
    }

    #[test]
    fn unhex_rejects_odd_or_non_hex_input() {
        assert!(unhex("abc").is_none());
        assert!(unhex("zz").is_none());
    }

    #[test]
    fn the_two_sides_sign_different_messages() {
        let secret = b"shared secret";
        let client = [7u8; NONCE_LEN];
        let server = [9u8; NONCE_LEN];
        assert_ne!(
            server_proof(secret, &client, &server),
            client_proof(secret, &client, &server)
        );
    }

    #[test]
    fn a_proof_bound_to_one_nonce_fails_with_another() {
        let secret = b"shared secret";
        let proof = server_proof(secret, &[1u8; NONCE_LEN], &[2u8; NONCE_LEN]);
        let replayed = server_proof(secret, &[1u8; NONCE_LEN], &[3u8; NONCE_LEN]);
        assert!(!proofs_match(&proof, &replayed));
    }

    #[test]
    fn a_different_secret_cannot_prove_itself() {
        let client = [4u8; NONCE_LEN];
        let server = [5u8; NONCE_LEN];
        assert!(!proofs_match(
            &server_proof(b"real", &client, &server),
            &server_proof(b"guessed", &client, &server)
        ));
    }

    #[test]
    fn proofs_compare_in_constant_time_semantics() {
        assert!(proofs_match("abcd", "abcd"));
        assert!(!proofs_match("abcd", "abce"));
        assert!(!proofs_match("abcd", "abc"));
    }
}
