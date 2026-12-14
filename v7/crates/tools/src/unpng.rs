//! Media Downloader (from version 6's `media_core/png_disguise.py`): some streaming sites send
//! every HLS piece as a tiny PNG image followed by the real MPEG-TS data, so that a browser's
//! cache or a scraper sees a picture. Joined as they are, the stream starts with a PNG and ffmpeg
//! reads the whole file as one picture ("png_pipe"), with no sound: the merge then fails every
//! time. Taking the image off each piece leaves the plain MPEG-TS stream.
//!
//! Only a piece that *starts* with a whole, well-formed PNG is changed; real media is never
//! touched, and a gallery's files (real pictures) are never passed here.

use std::path::Path;

const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
/// A disguise image is a few dozen bytes; anything this large is not one.
const MAX_IMAGE: usize = 1 << 20;

/// The length of the PNG image at the start of `bytes` (signature to the end of IEND), or
/// `None` when `bytes` doesn't start with a whole, well-formed one.
pub fn image_len(bytes: &[u8]) -> Option<usize> {
    if !bytes.starts_with(SIGNATURE) {
        return None;
    }
    let mut pos = SIGNATURE.len();
    let mut first = true;
    while pos + 8 <= bytes.len() {
        let length = u32::from_be_bytes(bytes[pos..pos + 4].try_into().ok()?) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        if first && kind != b"IHDR" {
            return None;
        }
        first = false;
        if !kind.iter().all(u8::is_ascii_alphabetic) || length > MAX_IMAGE {
            return None;
        }
        pos = pos.checked_add(12 + length)?;
        if pos > MAX_IMAGE || pos > bytes.len() {
            return None;
        }
        if kind == b"IEND" {
            return Some(pos);
        }
    }
    None
}

/// What is left of a piece once its disguise image is taken off: `None` when it has none.
pub fn strip(bytes: &[u8]) -> Option<&[u8]> {
    let len = image_len(bytes)?;
    let rest = &bytes[len..];
    // An image with nothing after it is a picture, not a disguised piece.
    (!rest.is_empty()).then_some(rest)
}

/// Take the disguise image off the piece in the file at `path`, in place. `Ok(true)` when it
/// had one.
pub fn strip_file(path: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let mut head = [0u8; 16];
    let n = std::fs::File::open(path)?.read(&mut head)?;
    if n < 16 || !head.starts_with(SIGNATURE) || &head[12..16] != b"IHDR" {
        return Ok(false);
    }
    let bytes = std::fs::read(path)?;
    let Some(rest) = strip(&bytes) else {
        return Ok(false);
    };
    let temp = path.with_extension("unpng");
    std::fs::write(&temp, rest)?;
    std::fs::rename(&temp, path)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut c = (data.len() as u32).to_be_bytes().to_vec();
        c.extend_from_slice(kind);
        c.extend_from_slice(data);
        c.extend_from_slice(&[0, 0, 0, 0]); // CRC: not checked
        c
    }

    fn png() -> Vec<u8> {
        let mut p = SIGNATURE.to_vec();
        p.extend(chunk(b"IHDR", &[0; 13]));
        p.extend(chunk(b"IDAT", &[1, 2, 3]));
        p.extend(chunk(b"IEND", &[]));
        p
    }

    #[test]
    fn a_disguised_piece_loses_its_image() {
        let ts = [0x47u8, 1, 2, 3, 0x47, 4];
        let mut piece = png();
        piece.extend_from_slice(&ts);
        assert_eq!(strip(&piece), Some(&ts[..]));
    }

    #[test]
    fn real_media_and_real_pictures_are_left_alone() {
        let ts = [0x47u8, 1, 2, 3];
        assert_eq!(strip(&ts), None);
        assert_eq!(strip(&png()), None, "a whole picture with nothing after it");
        let mut broken = png();
        broken.truncate(20);
        broken.extend_from_slice(&ts);
        assert_eq!(strip(&broken), None, "not a well-formed image");
    }

    #[test]
    fn strip_file_rewrites_only_disguised_pieces() {
        let dir = tempfile::tempdir().unwrap();
        let disguised = dir.path().join("1.ts");
        let mut piece = png();
        piece.extend_from_slice(b"\x47data");
        std::fs::write(&disguised, &piece).unwrap();
        assert!(strip_file(&disguised).unwrap());
        assert_eq!(std::fs::read(&disguised).unwrap(), b"\x47data");
        assert!(!strip_file(&disguised).unwrap());
    }
}
