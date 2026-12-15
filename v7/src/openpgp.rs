//! Checks an OpenPGP signature made by Media Downloader's release key (ed25519), so an update
//! is installed only when the release's SHA256SUMS.txt was signed by us.

use sha2::{Digest, Sha256, Sha512};

/// The release key's public half (fingerprint 28EC 5915 1B7A 9884 DF95  C96F E108 FF61 0FF8 77D5).
pub const RELEASE_KEY: &[u8] = include_bytes!("../assets/mdm-release.asc");

const ED25519_OID: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0xda, 0x47, 0x0f, 0x01];

/// True when `sig` (armored or binary) is a good signature over `data` by a key in `key`.
pub fn verify(key: &[u8], data: &[u8], sig: &[u8]) -> bool {
    let key = unarmor(key).unwrap_or_else(|| key.to_vec());
    let sig = unarmor(sig).unwrap_or_else(|| sig.to_vec());
    let keys = public_keys(&key);
    let Some(packets) = packets(&sig) else { return false };
    for (tag, body) in packets {
        if tag != 2 {
            continue;
        }
        if keys.iter().any(|k| check(k, data, body)) {
            return true;
        }
    }
    false
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

fn unarmor(bytes: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(bytes).ok()?;
    if !text.contains("-----BEGIN PGP") {
        return None;
    }
    let mut body = String::new();
    let mut inside = false;
    let mut headers = true;
    for line in text.lines() {
        let line = line.trim_end();
        if line.starts_with("-----BEGIN PGP") {
            inside = true;
            headers = true;
            continue;
        }
        if line.starts_with("-----END PGP") {
            break;
        }
        if !inside {
            continue;
        }
        if headers {
            if line.is_empty() {
                headers = false;
            } else if !line.contains(": ") {
                // No headers at all: this is already the body.
                headers = false;
                body.push_str(line);
            }
            continue;
        }
        if line.starts_with('=') {
            break; // the checksum
        }
        body.push_str(line);
    }
    base64(&body)
}

/// The packets (tag, body) of a binary OpenPGP message.
fn packets(b: &[u8]) -> Option<Vec<(u8, &[u8])>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let head = b[i];
        if head & 0x80 == 0 {
            return None;
        }
        i += 1;
        let (tag, len) = if head & 0x40 != 0 {
            let tag = head & 0x3f;
            let first = *b.get(i)? as usize;
            i += 1;
            let len = if first < 192 {
                first
            } else if first < 224 {
                let second = *b.get(i)? as usize;
                i += 1;
                ((first - 192) << 8) + second + 192
            } else if first == 255 {
                let l = u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize;
                i += 4;
                l
            } else {
                return None; // partial lengths: not in keys or signatures
            };
            (tag, len)
        } else {
            let tag = (head >> 2) & 0x0f;
            let len = match head & 3 {
                0 => {
                    let l = *b.get(i)? as usize;
                    i += 1;
                    l
                }
                1 => {
                    let l = u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize;
                    i += 2;
                    l
                }
                2 => {
                    let l = u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize;
                    i += 4;
                    l
                }
                _ => b.len() - i,
            };
            (tag, len)
        };
        out.push((tag, b.get(i..i + len)?));
        i += len;
    }
    Some(out)
}

/// The ed25519 keys (primary and subkeys) of a key block.
fn public_keys(b: &[u8]) -> Vec<[u8; 32]> {
    let mut keys = Vec::new();
    for (tag, body) in packets(b).unwrap_or_default() {
        if tag != 6 && tag != 14 {
            continue;
        }
        // v4: version, created (4), algorithm, OID length, OID, MPI of the point (0x40 || 32 bytes).
        if body.len() < 7 || body[0] != 4 || body[5] != 22 {
            continue;
        }
        let oid_len = body[6] as usize;
        let Some(oid) = body.get(7..7 + oid_len) else { continue };
        if oid != ED25519_OID {
            continue;
        }
        let rest = &body[7 + oid_len..];
        if rest.len() >= 2 + 33 && rest[2] == 0x40 {
            if let Ok(k) = rest[3..35].try_into() {
                keys.push(k);
            }
        }
    }
    keys
}

fn mpi(b: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let bits = u16::from_be_bytes(b.get(0..2)?.try_into().ok()?) as usize;
    let n = bits.div_ceil(8);
    let v = b.get(2..2 + n)?.to_vec();
    Some((v, &b[2 + n..]))
}

fn pad32(v: &[u8]) -> Option<[u8; 32]> {
    if v.len() > 32 {
        return None;
    }
    let mut out = [0u8; 32];
    out[32 - v.len()..].copy_from_slice(v);
    Some(out)
}

fn check(key: &[u8; 32], data: &[u8], sig: &[u8]) -> bool {
    (|| -> Option<bool> {
        // v4: version, type, key algorithm, hash algorithm, hashed area, unhashed area, 2 bytes, r, s.
        if *sig.first()? != 4 || *sig.get(2)? != 22 {
            return Some(false);
        }
        let kind = sig[1];
        let hash = sig[3];
        let hashed_len = u16::from_be_bytes(sig.get(4..6)?.try_into().ok()?) as usize;
        let trailer_end = 6 + hashed_len;
        let unhashed_len = u16::from_be_bytes(sig.get(trailer_end..trailer_end + 2)?.try_into().ok()?) as usize;
        let mut at = trailer_end + 2 + unhashed_len + 2;
        let (r, rest) = mpi(sig.get(at..)?)?;
        let (s, _) = mpi(rest)?;
        at = 0;
        let _ = at;
        // A text signature: lines end in CR LF.
        let text;
        let signed: &[u8] = if kind == 0x01 {
            text = String::from_utf8_lossy(data).replace("\r\n", "\n").replace('\n', "\r\n");
            text.as_bytes()
        } else if kind == 0x00 {
            data
        } else {
            return Some(false);
        };
        let header = sig.get(..trailer_end)?;
        let mut trailer = vec![4u8, 0xff];
        trailer.extend_from_slice(&(trailer_end as u32).to_be_bytes());
        let digest: Vec<u8> = match hash {
            8 => {
                let mut h = Sha256::new();
                h.update(signed);
                h.update(header);
                h.update(&trailer);
                h.finalize().to_vec()
            }
            10 => {
                let mut h = Sha512::new();
                h.update(signed);
                h.update(header);
                h.update(&trailer);
                h.finalize().to_vec()
            }
            _ => return Some(false),
        };
        // The digest's first two bytes are in the signature, a quick check.
        if sig.get(trailer_end + 2 + unhashed_len..trailer_end + 4 + unhashed_len)? != &digest[..2] {
            return Some(false);
        }
        let mut raw = [0u8; 64];
        raw[..32].copy_from_slice(&pad32(&r)?);
        raw[32..].copy_from_slice(&pad32(&s)?);
        let vk = ed25519_dalek::VerifyingKey::from_bytes(key).ok()?;
        let signature = ed25519_dalek::Signature::from_bytes(&raw);
        Some(vk.verify_strict(&digest, &signature).is_ok())
    })()
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_release_key_has_an_ed25519_key() {
        let key = super::unarmor(super::RELEASE_KEY).unwrap();
        assert!(!super::public_keys(&key).is_empty());
    }

    #[test]
    fn the_7_0_1_release_list_is_ours() {
        let data = include_bytes!("../tests/data/SHA256SUMS-7.0.1.txt");
        let sig = include_bytes!("../tests/data/SHA256SUMS-7.0.1.txt.sig");
        assert!(super::verify(super::RELEASE_KEY, data, sig));
        let mut changed = data.to_vec();
        changed[0] ^= 1;
        assert!(!super::verify(super::RELEASE_KEY, &changed, sig));
    }

    #[test]
    fn a_wrong_signature_is_refused() {
        assert!(!super::verify(super::RELEASE_KEY, b"hello", b"not a signature"));
    }
}
