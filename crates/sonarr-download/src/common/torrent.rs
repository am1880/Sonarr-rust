//! Torrent helpers: magnet-link parsing, info-hash normalisation and
//! `.torrent` file inspection.
//!
//! Upstream uses MonoTorrent's `MagnetLink.Parse(...).InfoHashes.V1OrV2.ToHex()`,
//! which yields an upper-case hex string; [`parse_magnet`] matches that for
//! v1 (`urn:btih:`) hashes in either hex or base32 form.
//! [`info_hash_from_torrent_file`] is upstream
//! `TorrentFileInfoReader.GetHashFromTorrentFile` (SHA-1 of the bencoded
//! `info` dictionary) and [`file_names_from_torrent_file`] is
//! `GetFileNamesFromTorrentFile`.

use sha1::{Digest, Sha1};
use url::Url;

use crate::DownloadClientError;

/// Maximum bencode nesting depth accepted when reading a `.torrent`.
const MAX_BENCODE_DEPTH: usize = 256;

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

/// A decoded bencode value, borrowing from the input.
#[derive(Debug, Clone, PartialEq)]
enum Bencode<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    List(Vec<Bencode<'a>>),
    /// Entries in file order, each with the raw byte range of its value.
    Dict(Vec<(&'a [u8], Bencode<'a>, (usize, usize))>),
}

impl<'a> Bencode<'a> {
    fn get(&self, key: &[u8]) -> Option<&Bencode<'a>> {
        match self {
            Bencode::Dict(entries) => entries
                .iter()
                .find(|(k, _, _)| *k == key)
                .map(|(_, v, _)| v),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<String> {
        match self {
            Bencode::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
            _ => None,
        }
    }
}

/// Parses one bencode value at `pos`; returns it and the position after it.
fn parse_bencode(data: &[u8], pos: usize, depth: usize) -> Option<(Bencode<'_>, usize)> {
    if depth > MAX_BENCODE_DEPTH {
        return None;
    }
    match *data.get(pos)? {
        b'i' => {
            let end = pos + data.get(pos..)?.iter().position(|&b| b == b'e')?;
            let value = std::str::from_utf8(data.get(pos + 1..end)?)
                .ok()?
                .parse()
                .ok()?;
            Some((Bencode::Int(value), end + 1))
        }
        b'l' => {
            let mut items = Vec::new();
            let mut p = pos + 1;
            while *data.get(p)? != b'e' {
                let (item, next) = parse_bencode(data, p, depth + 1)?;
                items.push(item);
                p = next;
            }
            Some((Bencode::List(items), p + 1))
        }
        b'd' => {
            let mut entries = Vec::new();
            let mut p = pos + 1;
            while *data.get(p)? != b'e' {
                let (key, value_start) = parse_bytes(data, p)?;
                let (value, value_end) = parse_bencode(data, value_start, depth + 1)?;
                entries.push((key, value, (value_start, value_end)));
                p = value_end;
            }
            Some((Bencode::Dict(entries), p + 1))
        }
        b'0'..=b'9' => {
            let (bytes, end) = parse_bytes(data, pos)?;
            Some((Bencode::Bytes(bytes), end))
        }
        _ => None,
    }
}

/// Parses a bencoded byte string at `pos`; returns it and the next position.
fn parse_bytes(data: &[u8], pos: usize) -> Option<(&[u8], usize)> {
    let colon = pos + data.get(pos..)?.iter().position(|&b| b == b':')?;
    let len: usize = std::str::from_utf8(data.get(pos..colon)?)
        .ok()?
        .parse()
        .ok()?;
    let start = colon + 1;
    let end = start.checked_add(len)?;
    Some((data.get(start..end)?, end))
}

fn invalid_torrent() -> DownloadClientError {
    DownloadClientError::Rejected("Invalid torrent file".to_string())
}

/// Parses a `.torrent` file and returns its root dictionary plus the byte
/// range of the `info` value.
fn parse_torrent(data: &[u8]) -> Result<(Bencode<'_>, (usize, usize)), DownloadClientError> {
    if data.first() != Some(&b'd') {
        return Err(invalid_torrent());
    }
    let (root, _) = parse_bencode(data, 0, 0).ok_or_else(invalid_torrent)?;
    let span = match &root {
        Bencode::Dict(entries) => entries
            .iter()
            .find(|(k, v, _)| *k == b"info" && matches!(v, Bencode::Dict(_)))
            .map(|(_, _, span)| *span),
        _ => None,
    }
    .ok_or_else(invalid_torrent)?;
    Ok((root, span))
}

/// Computes the upper-case hex v1 info hash (SHA-1 of the bencoded `info`
/// dictionary) of a `.torrent` file.
pub fn info_hash_from_torrent_file(data: &[u8]) -> Result<String, DownloadClientError> {
    let (_, (start, end)) = parse_torrent(data)?;
    let digest = Sha1::digest(&data[start..end]);
    Ok(digest.iter().map(|b| format!("{b:02X}")).collect())
}

/// The file paths in a `.torrent` (`/`-joined, relative to the torrent's
/// root), for core's rejected-file-extension check (upstream
/// `TorrentClientBase.EnsureTorrentDoesNotContainRejectedFiles`).
pub fn file_names_from_torrent_file(data: &[u8]) -> Result<Vec<String>, DownloadClientError> {
    let (root, _) = parse_torrent(data)?;
    let info = root.get(b"info").ok_or_else(invalid_torrent)?;
    let name = info
        .get(b"name")
        .and_then(Bencode::as_str)
        .unwrap_or_default();

    match info.get(b"files") {
        Some(Bencode::List(files)) => Ok(files
            .iter()
            .filter_map(|file| match file.get(b"path") {
                Some(Bencode::List(parts)) => {
                    let parts: Vec<String> = parts.iter().filter_map(Bencode::as_str).collect();
                    Some(parts.join("/"))
                }
                _ => None,
            })
            .collect()),
        _ => Ok(vec![name]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha1_hex(data: &[u8]) -> String {
        Sha1::digest(data)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect()
    }

    #[test]
    fn hashes_info_dictionary() {
        let info = b"d6:lengthi1e4:name1:a12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaae";
        let mut torrent = b"d8:announce3:foo4:info".to_vec();
        torrent.extend_from_slice(info);
        torrent.push(b'e');
        assert_eq!(
            info_hash_from_torrent_file(&torrent).unwrap(),
            sha1_hex(info)
        );

        let data = b"d8:announce3:foo4:infod4:name1:aee";
        assert_eq!(
            info_hash_from_torrent_file(data).unwrap(),
            sha1_hex(b"d4:name1:ae")
        );
    }

    #[test]
    fn rejects_invalid_torrent() {
        assert!(info_hash_from_torrent_file(b"").is_err());
        assert!(info_hash_from_torrent_file(b"not a torrent").is_err());
        assert!(info_hash_from_torrent_file(&[0u8; 1000]).is_err());
        assert!(info_hash_from_torrent_file(b"d8:announce3:fooe").is_err());
        assert!(info_hash_from_torrent_file(b"d4:infod").is_err());
        assert!(info_hash_from_torrent_file(b"d4:infoi1ee").is_err());
        let deep = format!("d4:info{}e", "l".repeat(1000));
        assert!(info_hash_from_torrent_file(deep.as_bytes()).is_err());
    }

    #[test]
    fn lists_file_names() {
        let single = b"d4:infod6:lengthi1e4:name5:a.mkvee";
        assert_eq!(file_names_from_torrent_file(single).unwrap(), vec!["a.mkv"]);
        let multi = b"d4:infod5:filesld6:lengthi1e4:pathl3:sub5:a.mkveed6:lengthi1e4:pathl5:b.exeeee4:name4:showee";
        assert_eq!(
            file_names_from_torrent_file(multi).unwrap(),
            vec!["sub/a.mkv", "b.exe"]
        );
    }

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
