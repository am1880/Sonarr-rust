//! Password hashing exactly as upstream stores it in `Users`
//! (`NzbDrone.Core/Authentication/UserService.cs`, v4):
//!
//! - current form: `Password` = base64 of PBKDF2-HMAC-SHA512 (32 bytes) of
//!   the UTF-8 password, `Salt` = base64 of 16 random bytes, `Iterations`
//!   (10 000 when written by v4; any stored count is honoured);
//! - legacy form (before salted hashes): `Password` = lowercase hex SHA256
//!   of the UTF-8 password, `Salt` NULL.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256, Sha512};

/// Upstream v4 `UserService.ITERATIONS`.
pub const ITERATIONS: i32 = 10_000;
/// `SALT_SIZE` (128 bits).
pub const SALT_SIZE: usize = 16;
/// `NUMBER_OF_BYTES` (256 bits).
pub const HASH_SIZE: usize = 32;

/// PBKDF2 (RFC 8018) with HMAC-SHA512, as ASP.NET's
/// `KeyDerivation.Pbkdf2(..., KeyDerivationPrf.HMACSHA512, ...)`.
pub fn pbkdf2_sha512(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
    let Ok(prf) = Hmac::<Sha512>::new_from_slice(password) else {
        // HMAC accepts keys of any length; unreachable.
        return;
    };
    for (block_index, chunk) in out.chunks_mut(64).enumerate() {
        let mut mac = prf.clone();
        mac.update(salt);
        mac.update(&(block_index as u32 + 1).to_be_bytes());
        let mut u = mac.finalize().into_bytes();
        let mut t = u;
        for _ in 1..iterations.max(1) {
            let mut mac = prf.clone();
            mac.update(&u);
            u = mac.finalize().into_bytes();
            for (a, b) in t.iter_mut().zip(u.iter()) {
                *a ^= b;
            }
        }
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
}

/// `GetHashedPassword`: base64 PBKDF2 hash of `password`.
pub fn hash_password(password: &str, salt: &[u8], iterations: i32) -> String {
    let mut out = [0u8; HASH_SIZE];
    pbkdf2_sha512(
        password.as_bytes(),
        salt,
        u32::try_from(iterations).unwrap_or(1),
        &mut out,
    );
    STANDARD.encode(out)
}

/// `Hashing.SHA256Hash`: lowercase hex SHA256 of the UTF-8 string.
pub fn legacy_sha256_hex(password: &str) -> String {
    let digest = Sha256::digest(password.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// `CryptographicOperations.FixedTimeEquals` on the UTF-8 bytes.
pub fn fixed_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let diff = a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

/// Fills `buf` from the OS random source.
pub fn random_bytes(buf: &mut [u8]) -> Result<(), getrandom::Error> {
    getrandom::getrandom(buf)
}

/// A freshly salted hash: `(Password, Salt, Iterations)` column values.
pub fn new_hash(password: &str) -> Result<(String, String, i32), getrandom::Error> {
    let mut salt = [0u8; SALT_SIZE];
    random_bytes(&mut salt)?;
    Ok((
        hash_password(password, &salt, ITERATIONS),
        STANDARD.encode(salt),
        ITERATIONS,
    ))
}

/// How a stored password matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordMatch {
    /// Salted PBKDF2 hash matched.
    Salted,
    /// Legacy unsalted SHA256 matched; upstream re-hashes it on login.
    Legacy,
    NoMatch,
}

/// `VerifyHashedPassword` / the legacy SHA256 check of `FindUser`.
pub fn verify(
    stored_password: &str,
    salt: Option<&str>,
    iterations: Option<i32>,
    password: &str,
) -> PasswordMatch {
    match salt.map(str::trim).filter(|s| !s.is_empty()) {
        None => {
            if fixed_time_eq(stored_password, &legacy_sha256_hex(password)) {
                PasswordMatch::Legacy
            } else {
                PasswordMatch::NoMatch
            }
        }
        Some(salt) => {
            let Ok(salt) = STANDARD.decode(salt) else {
                return PasswordMatch::NoMatch;
            };
            let hashed = hash_password(password, &salt, iterations.unwrap_or(ITERATIONS));
            if fixed_time_eq(stored_password, &hashed) {
                PasswordMatch::Salted
            } else {
                PasswordMatch::NoMatch
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    // RFC 8018 / well-known PBKDF2-HMAC-SHA512 vectors.
    #[test]
    fn pbkdf2_known_answers() {
        let mut out = [0u8; 64];
        pbkdf2_sha512(b"password", b"salt", 1, &mut out);
        assert_eq!(
            hex(&out),
            "867f70cf1ade02cff3752599a3a53dc4af34c7a669815ae5d513554e1c8cf252\
             c02d470a285a0501bad999bfe943c08f050235d7d68b1da55e63f73b60a57fce"
        );
        pbkdf2_sha512(b"password", b"salt", 2, &mut out);
        assert_eq!(
            hex(&out),
            "e1d9c16aa681708a45f5c7c4e215ceb66e011a2e9f0040713f18aefdb866d53c\
             f76cab2868a39b9f7840edce4fef5a82be67335c77a6068e04112754f27ccf4e"
        );
        let mut short = [0u8; 32];
        pbkdf2_sha512(b"password", b"salt", 2, &mut short);
        assert_eq!(hex(&short), hex(&out[..32]));
    }

    #[test]
    fn legacy_hash_is_lower_hex() {
        assert_eq!(
            legacy_sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn round_trip() {
        let (hash, salt, it) = new_hash("secret").unwrap();
        assert_eq!(it, ITERATIONS);
        assert_eq!(STANDARD.decode(&salt).unwrap().len(), SALT_SIZE);
        assert_eq!(STANDARD.decode(&hash).unwrap().len(), HASH_SIZE);
        assert_eq!(
            verify(&hash, Some(&salt), Some(it), "secret"),
            PasswordMatch::Salted
        );
        assert_eq!(
            verify(&hash, Some(&salt), Some(it), "Secret"),
            PasswordMatch::NoMatch
        );
        assert_eq!(
            verify(&legacy_sha256_hex("pw"), None, None, "pw"),
            PasswordMatch::Legacy
        );
        assert_eq!(
            verify(&legacy_sha256_hex("pw"), Some(""), None, "nope"),
            PasswordMatch::NoMatch
        );
    }
}
