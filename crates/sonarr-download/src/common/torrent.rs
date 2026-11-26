//! Torrent helpers: magnet-link parsing and info-hash normalisation.
//!
//! Upstream uses MonoTorrent's `MagnetLink.Parse(...).InfoHashes.V1OrV2.ToHex()`,
//! which yields an upper-case hex string; [`parse_magnet`] matches that for
//! v1 (`urn:btih:`) hashes in either hex or base32 form.
//!
//! Computing the info hash of a `.torrent` file (bencode + SHA-1) is not
//! implemented here yet.

use url::Url;

/// Errors from parsing a magnet link.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MagnetError {
    #[error("not a magnet link")]
    NotMagnet,
    #[error("magnet link has no btih info hash")]
    MissingInfoHash,
    #[error("invalid info hash: {0}")]
    InvalidInfoHash(String),
}

/// The parts of a magnet link download clients need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MagnetLink {
    /// Upper-case 40-character hex SHA-1 info hash.
    pub info_hash: String,
    /// `dn` parameter, if present.
    pub display_name: Option<String>,
    /// `tr` parameters, in order.
    pub trackers: Vec<String>,
}

/// Parses a `magnet:?xt=urn:btih:...` link.
pub fn parse_magnet(magnet_url: &str) -> Result<MagnetLink, MagnetError> {
    let url = Url::parse(magnet_url.trim()).map_err(|_| MagnetError::NotMagnet)?;
    if url.scheme() != "magnet" {
        return Err(MagnetError::NotMagnet);
    }

    let mut info_hash = None;
    let mut display_name = None;
    let mut trackers = Vec::new();

    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "xt" => {
                if info_hash.is_none() {
                    let lower = value.to_ascii_lowercase();
                    if let Some(hash) = lower.strip_prefix("urn:btih:") {
                        info_hash = Some(normalize_info_hash(hash)?);
                    }
                }
            }
            "dn" => display_name = Some(value.into_owned()),
            "tr" => trackers.push(value.into_owned()),
            _ => {}
        }
    }

    Ok(MagnetLink {
        info_hash: info_hash.ok_or(MagnetError::MissingInfoHash)?,
        display_name,
        trackers,
    })
}

/// Extracts the upper-case hex info hash from a magnet link.
pub fn info_hash_from_magnet(magnet_url: &str) -> Result<String, MagnetError> {
    parse_magnet(magnet_url).map(|m| m.info_hash)
}

/// Normalises a v1 info hash given as 40 hex characters or 32 base32
/// characters into upper-case hex.
pub fn normalize_info_hash(hash: &str) -> Result<String, MagnetError> {
    let hash = hash.trim();
    match hash.len() {
        40 if hash.chars().all(|c| c.is_ascii_hexdigit()) => Ok(hash.to_ascii_uppercase()),
        32 => base32_to_hex(hash).ok_or_else(|| MagnetError::InvalidInfoHash(hash.to_string())),
        _ => Err(MagnetError::InvalidInfoHash(hash.to_string())),
    }
}

/// Decodes RFC 4648 base32 (no padding) and returns upper-case hex.
fn base32_to_hex(input: &str) -> Option<String> {
    let mut bits: u64 = 0;
    let mut bit_count = 0u32;
    let mut bytes = Vec::with_capacity(input.len() * 5 / 8);

    for c in input.chars() {
        let value = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => c as u64 - 'A' as u64,
            c @ '2'..='7' => c as u64 - '2' as u64 + 26,
            _ => return None,
        };
        bits = (bits << 5) | value;
        bit_count += 5;
        if bit_count >= 8 {
            bit_count -= 8;
            bytes.push(((bits >> bit_count) & 0xff) as u8);
        }
    }

    Some(bytes.iter().map(|b| format!("{b:02X}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_magnet() {
        let m = parse_magnet(
            "magnet:?xt=urn:btih:c9e15763f722f23e98a29decdfae341b98d53056&dn=Some.Show.S01E01&tr=udp%3A%2F%2Ftracker.example%3A80",
        )
        .unwrap();
        assert_eq!(m.info_hash, "C9E15763F722F23E98A29DECDFAE341B98D53056");
        assert_eq!(m.display_name.as_deref(), Some("Some.Show.S01E01"));
        assert_eq!(m.trackers, vec!["udp://tracker.example:80".to_string()]);
    }

    #[test]
    fn parses_base32_magnet() {
        // base32 of 0xC9E15763F722F23E98A29DECDFAE341B98D53056
        let hash =
            info_hash_from_magnet("magnet:?xt=urn:btih:ZHQVOY7XELZD5GFCTXWN7LRUDOMNKMCW").unwrap();
        assert_eq!(hash, "C9E15763F722F23E98A29DECDFAE341B98D53056");
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(
            parse_magnet("http://example.com"),
            Err(MagnetError::NotMagnet)
        );
        assert_eq!(
            parse_magnet("magnet:?dn=foo"),
            Err(MagnetError::MissingInfoHash)
        );
        assert!(matches!(
            parse_magnet("magnet:?xt=urn:btih:xyz"),
            Err(MagnetError::InvalidInfoHash(_))
        ));
    }
}
