//! `NzbDrone.Common/Crypto/HashConverter.cs`.

use sha1::{Digest, Sha1};

/// `HashConverter.GetHashInt31`: the first four bytes of the SHA-1 of the
/// UTF-8 text as a little-endian `int`, masked to 31 bits.
pub fn hash_int31(target: &str) -> i32 {
    let digest = Sha1::digest(target.as_bytes());
    let bytes = [digest[0], digest[1], digest[2], digest[3]];
    i32::from_le_bytes(bytes) & 0x7fff_ffff
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_non_negative_and_stable() {
        let a = hash_int31("trackedDownload-1-abc-ep2");
        assert!(a >= 0);
        assert_eq!(a, hash_int31("trackedDownload-1-abc-ep2"));
        assert_ne!(a, hash_int31("trackedDownload-1-abc-ep3"));
    }

    #[test]
    fn matches_sha1_prefix() {
        // SHA-1("abc") = a9993e36...; bytes a9 99 3e 36 little-endian.
        assert_eq!(hash_int31("abc"), 0x363e_99a9 & 0x7fff_ffff);
    }
}
