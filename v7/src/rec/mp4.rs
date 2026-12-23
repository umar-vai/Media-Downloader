//! Finishing a recording's MP4, in place and at once whatever its size.
//!
//! While it is recorded the file is a *fragmented* MP4: a small index before each stretch of a
//! second or so, so a crash or a power cut loses at most the last stretch. Editors and some
//! players want the ordinary kind with one index for the whole file. [`finish`] writes that index
//! at the end and turns the small ones into free space: the pictures and the sound are not moved
//! or copied. The same call repairs a file whose recording was cut off.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

type Name = [u8; 4];

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// A box in memory: its name and its body.
fn children(b: &[u8]) -> Vec<(Name, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 8 <= b.len() {
        let name: Name = b[at + 4..at + 8].try_into().unwrap();
        let (head, size) = match be32(b, at).unwrap() {
            0 => (8, b.len() - at),
            1 => match be64(b, at + 8) {
                Some(s) => (16, s as usize),
                None => break,
            },
            s => (8, s as usize),
        };
        if size < head || at + size > b.len() {
            break;
        }
        out.push((name, &b[at + head..at + size]));
        at += size;
    }
    out
}

fn child<'a>(b: &'a [u8], name: &Name) -> Option<&'a [u8]> {
    children(b).into_iter().find(|(n, _)| n == name).map(|(_, b)| b)
}

fn make(name: &Name, body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend(name);
    out.extend(body);
    out
}

/// A box at the file's top level.
#[derive(Clone, Copy, Debug)]
struct Top {
    name: Name,
    at: u64,
    head: u64,
    size: u64,
}

fn top_level(f: &mut File, len: u64) -> std::io::Result<Vec<Top>> {
    let mut out = Vec::new();
    let mut at = 0u64;
    while at + 8 <= len {
        f.seek(SeekFrom::Start(at))?;
        let mut h = [0u8; 16];
        let got = if at + 16 <= len { 16 } else { 8 };
        f.read_exact(&mut h[..got])?;
        let name: Name = h[4..8].try_into().unwrap();
        let (head, size) = match be32(&h, 0).unwrap() {
            0 => (8, len - at),
            1 => (16, be64(&h, 8).unwrap()),
            s => (8, s as u64),
        };
        // Cut off in the middle of a box (or its size was never written): the rest is lost.
        if size < head || at + size > len || !name.iter().all(|c| (0x20..0x7f).contains(c)) {
            break;
        }
        out.push(Top { name, at, head, size });
        at += size;
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sample {
    at: u64,
    size: u32,
    duration: u32,
    shift: i32,
    key: bool,
}

struct Track {
    id: u32,
    scale: u32,
    video: bool,
    /// The `trak` box as it was, to copy what stays.
    old: Vec<u8>,
    /// (duration, size, flags) when a fragment doesn't say.
    default: (u32, u32, u32),
    /// When its first sample is, in its own units.
    start: Option<u64>,
    end: u64,
    samples: Vec<Sample>,
}

fn tracks(moov: &[u8]) -> Option<Vec<Track>> {
    let mut out = Vec::new();
    for (name, body) in children(moov) {
        if &name != b"trak" {
            continue;
        }
        let tkhd = child(body, b"tkhd")?;
        let id = be32(tkhd, if tkhd.first()? == &1 { 20 } else { 12 })?;
        let mdia = child(body, b"mdia")?;
        let mdhd = child(mdia, b"mdhd")?;
        let scale = be32(mdhd, if mdhd.first()? == &1 { 20 } else { 12 })?;
        let video = child(mdia, b"hdlr")?.get(8..12)? == b"vide";
        out.push(Track { id, scale: scale.max(1), video, old: body.to_vec(), default: (0, 0, 0), start: None, end: 0, samples: Vec::new() });
    }
    for (name, trex) in children(child(moov, b"mvex").unwrap_or(&[])) {
        if &name == b"trex"
            && let Some(t) = out.iter_mut().find(|t| be32(trex, 4) == Some(t.id))
        {
            t.default = (be32(trex, 12)?, be32(trex, 16)?, be32(trex, 20)?);
        }
    }
    Some(out)
}

const NOT_KEY: u32 = 0x0001_0000;

/// One fragment's samples, added to the tracks. `at`: where the `moof` is in the file; `whole`:
/// how much of the file there is.
fn fragment(moof: &[u8], at: u64, whole: u64, tracks: &mut [Track]) -> Option<()> {
    for (name, traf) in children(moof) {
        if &name != b"traf" {
            continue;
        }
        let tfhd = child(traf, b"tfhd")?;
        let flags = be32(tfhd, 0)? & 0xff_ffff;
        let t = tracks.iter_mut().find(|t| Some(t.id) == be32(tfhd, 4))?;
        let mut p = 8;
        let mut base = at;
        if flags & 0x1 != 0 {
            base = be64(tfhd, p)?;
            p += 8;
        }
        if flags & 0x2 != 0 {
            p += 4;
        }
        let mut default = t.default;
        for (bit, slot) in [(0x8, &mut default.0), (0x10, &mut default.1), (0x20, &mut default.2)] {
            if flags & bit != 0 {
                *slot = be32(tfhd, p)?;
                p += 4;
            }
        }
        let start = match child(traf, b"tfdt") {
            Some(b) if b.first()? == &1 => be64(b, 4)?,
            Some(b) => be32(b, 4)? as u64,
            None => t.end,
        };
        if t.start.is_none() {
            t.start = Some(start);
            t.end = start;
        }
        // A gap (or a small overlap) between fragments: the sample before it lasts longer.
        if start != t.end
            && let Some(last) = t.samples.last_mut()
        {
            let d = last.duration as i64 + start as i64 - t.end as i64;
            last.duration = d.clamp(0, u32::MAX as i64) as u32;
        }
        t.end = start;
        let mut next = base;
        for (name, trun) in children(traf) {
            if &name != b"trun" {
                continue;
            }
            let head = be32(trun, 0)?;
            let (flags, count) = (head & 0xff_ffff, be32(trun, 4)?);
            let mut p = 8;
            if flags & 0x1 != 0 {
                next = base.checked_add_signed(be32(trun, p)? as i32 as i64)?;
                p += 4;
            }
            let mut first = None;
            if flags & 0x4 != 0 {
                first = Some(be32(trun, p)?);
                p += 4;
            }
            for i in 0..count {
                let mut take = |bit: u32, other: u32| -> Option<u32> {
                    if flags & bit == 0 {
                        return Some(other);
                    }
                    p += 4;
                    be32(trun, p - 4)
                };
                let duration = take(0x100, default.0)?;
                let size = take(0x200, default.1)?;
                let sf = take(0x400, if i == 0 { first.unwrap_or(default.2) } else { default.2 })?;
                let shift = take(0x800, 0)? as i32;
                if next + size as u64 > whole {
                    return None;
                }
                t.samples.push(Sample { at: next, size, duration, shift, key: sf & NOT_KEY == 0 });
                next += size as u64;
                t.end += duration as u64;
            }
        }
    }
    Some(())
}

/// Runs of the same value: (how many, the value).
fn runs<T: PartialEq + Copy>(it: impl Iterator<Item = T>) -> Vec<(u32, T)> {
    let mut out: Vec<(u32, T)> = Vec::new();
    for v in it {
        match out.last_mut() {
            Some((n, last)) if *last == v => *n += 1,
            _ => out.push((1, v)),
        }
    }
    out
}

fn table(name: &Name, version: u32, rows: &[u32], per_row: usize) -> Vec<u8> {
    let mut b = version.to_be_bytes().to_vec();
    b.extend(((rows.len() / per_row) as u32).to_be_bytes());
    for r in rows {
        b.extend(r.to_be_bytes());
    }
    make(name, &b)
}

fn sample_table(t: &Track) -> Option<Vec<u8>> {
    let mdia = child(&t.old, b"mdia")?;
    let stbl = child(child(mdia, b"minf")?, b"stbl")?;
    let mut out = make(b"stsd", child(stbl, b"stsd")?);
    let stts: Vec<u32> = runs(t.samples.iter().map(|s| s.duration)).into_iter().flat_map(|(n, d)| [n, d]).collect();
    out.extend(table(b"stts", 0, &stts, 2));
    if t.samples.iter().any(|s| s.shift != 0) {
        let ctts: Vec<u32> = runs(t.samples.iter().map(|s| s.shift)).into_iter().flat_map(|(n, d)| [n, d as u32]).collect();
        out.extend(table(b"ctts", 1 << 24, &ctts, 2));
    }
    if t.video && t.samples.iter().any(|s| !s.key) {
        let keys: Vec<u32> = t.samples.iter().enumerate().filter(|(_, s)| s.key).map(|(i, _)| i as u32 + 1).collect();
        out.extend(table(b"stss", 0, &keys, 1));
    }
    // Chunks: samples that lie one after the other.
    let mut chunks: Vec<(u64, u32)> = Vec::new();
    let mut end = 0;
    for s in &t.samples {
        match chunks.last_mut() {
            Some((_, n)) if s.at == end => *n += 1,
            _ => chunks.push((s.at, 1)),
        }
        end = s.at + s.size as u64;
    }
    let mut first = 1;
    let mut stsc = Vec::new();
    for (n, per) in runs(chunks.iter().map(|c| c.1)) {
        stsc.extend([first, per, 1]);
        first += n;
    }
    out.extend(table(b"stsc", 0, &stsc, 3));
    let mut stsz = vec![0u8; 8];
    stsz.extend((t.samples.len() as u32).to_be_bytes());
    for s in &t.samples {
        stsz.extend(s.size.to_be_bytes());
    }
    out.extend(make(b"stsz", &stsz));
    if chunks.iter().all(|c| c.0 <= u32::MAX as u64) {
        let rows: Vec<u32> = chunks.iter().map(|c| c.0 as u32).collect();
        out.extend(table(b"stco", 0, &rows, 1));
    } else {
        let mut b = vec![0u8; 4];
        b.extend((chunks.len() as u32).to_be_bytes());
        for c in &chunks {
            b.extend(c.0.to_be_bytes());
        }
        out.extend(make(b"co64", &b));
    }
    Some(make(b"stbl", &out))
}

/// A header box (`mvhd`, `mdhd`: `gap` 4 bytes between the dates and the length; `tkhd`: 8) with
/// its length set; in its longer form when the length needs it.
fn with_duration(name: &Name, b: &[u8], gap: usize, duration: u64) -> Option<Vec<u8>> {
    let long = *b.first()? == 1;
    let (dates, len) = if long { (16, 8) } else { (8, 4) };
    let flags = b.get(1..4)?;
    let created = if long { be64(b, 4)? } else { be32(b, 4)? as u64 };
    let changed = if long { be64(b, 12)? } else { be32(b, 8)? as u64 };
    let middle = b.get(4 + dates..4 + dates + gap)?;
    let rest = b.get(4 + dates + gap + len..)?;
    let mut out = Vec::with_capacity(b.len() + 12);
    if duration > u32::MAX as u64 || created > u32::MAX as u64 {
        out.push(1);
        out.extend(flags);
        out.extend(created.to_be_bytes());
        out.extend(changed.to_be_bytes());
        out.extend(middle);
        out.extend(duration.to_be_bytes());
    } else {
        out.push(0);
        out.extend(flags);
        out.extend((created as u32).to_be_bytes());
        out.extend((changed as u32).to_be_bytes());
        out.extend(middle);
        out.extend((duration as u32).to_be_bytes());
    }
    out.extend(rest);
    Some(make(name, &out))
}

/// The index of the whole file.
fn index(moov: &[u8], tracks: &[Track]) -> Option<Vec<u8>> {
    let mvhd = child(moov, b"mvhd")?;
    let scale = be32(mvhd, if mvhd.first()? == &1 { 20 } else { 12 })?.max(1) as u64;
    let origin = tracks.iter().filter_map(|t| Some(t.start? as f64 / t.scale as f64)).fold(f64::MAX, f64::min);
    let mut whole = 0;
    let mut traks = Vec::new();
    for t in tracks.iter().filter(|t| !t.samples.is_empty()) {
        let length = t.samples.iter().map(|s| s.duration as u64).sum::<u64>();
        let late = t.start.unwrap_or(0) as f64 / t.scale as f64 - origin;
        let late = (late * scale as f64).round() as u64;
        let shown = length * scale / t.scale as u64;
        whole = whole.max(late + shown);
        let mut trak = with_duration(b"tkhd", child(&t.old, b"tkhd")?, 8, late + shown)?;
        // A track that begins later than the other: nothing until then. Pictures that are stored
        // in another order than shown begin at the first one's shift.
        let shift = t.samples.first().map_or(0, |s| s.shift.max(0));
        if late > 0 || shift > 0 {
            let mut e = Vec::new();
            let mut n = 1u32;
            if late > 0 {
                n = 2;
                e.extend(late.to_be_bytes());
                e.extend((-1i64).to_be_bytes());
                e.extend(0x0001_0000u32.to_be_bytes());
            }
            e.extend(shown.to_be_bytes());
            e.extend((shift as i64).to_be_bytes());
            e.extend(0x0001_0000u32.to_be_bytes());
            let mut b = (1u32 << 24).to_be_bytes().to_vec();
            b.extend(n.to_be_bytes());
            b.extend(e);
            trak.extend(make(b"edts", &make(b"elst", &b)));
        }
        let mdia = child(&t.old, b"mdia")?;
        let mut media = with_duration(b"mdhd", child(mdia, b"mdhd")?, 4, length)?;
        media.extend(make(b"hdlr", child(mdia, b"hdlr")?));
        let mut minf = Vec::new();
        for (name, body) in children(child(mdia, b"minf")?) {
            if &name != b"stbl" {
                minf.extend(make(&name, body));
            }
        }
        minf.extend(sample_table(t)?);
        media.extend(make(b"minf", &minf));
        trak.extend(make(b"mdia", &media));
        traks.extend(make(b"trak", &trak));
    }
    let mut out = with_duration(b"mvhd", mvhd, 4, whole)?;
    out.extend(traks);
    Some(make(b"moov", &out))
}

fn read_box(f: &mut File, t: &Top) -> std::io::Result<Vec<u8>> {
    let mut b = vec![0u8; (t.size - t.head) as usize];
    f.seek(SeekFrom::Start(t.at + t.head))?;
    f.read_exact(&mut b)?;
    Ok(b)
}

fn rename(f: &mut File, t: &Top, name: &Name) -> std::io::Result<()> {
    f.seek(SeekFrom::Start(t.at + 4))?;
    f.write_all(name)
}

/// A video's width, height and length in seconds (0×0: only sound).
pub fn about(path: &Path) -> Option<(u32, u32, f64)> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let moov = top_level(&mut f, len).ok()?.into_iter().rev().find(|t| &t.name == b"moov" && t.size < 64 << 20)?;
    let body = read_box(&mut f, &moov).ok()?;
    let h = child(&body, b"mvhd")?;
    let (scale, long) = if h.first() == Some(&1) { (be32(h, 20)?, be64(h, 24)?) } else { (be32(h, 12)?, be32(h, 16)? as u64) };
    let size = children(&body).into_iter().filter(|c| &c.0 == b"trak").filter_map(|c| child(c.1, b"tkhd")).filter_map(|t| {
        let at = if t.first() == Some(&1) { 88 } else { 76 };
        Some((be32(t, at)? >> 16, be32(t, at + 4)? >> 16))
    });
    let (w, h) = size.max().unwrap_or((0, 0));
    Some((w, h, long as f64 / scale.max(1) as f64))
}

/// Make the recording at `path` an ordinary MP4: `Ok(false)` if nothing was recorded in it.
/// Calling it on a file already finished changes nothing.
pub fn finish(path: &Path) -> Result<bool, String> {
    let io = |e: std::io::Error| e.to_string();
    let mut f = OpenOptions::new().read(true).write(true).open(path).map_err(io)?;
    let len = f.metadata().map_err(io)?.len();
    let tops = top_level(&mut f, len).map_err(io)?;
    let Some(moov) = tops.iter().find(|t| &t.name == b"moov").copied() else { return Ok(false) };
    let is_index = |t: &&Top| [b"moof", b"sidx", b"mfra", b"styp"].iter().any(|n| t.name == **n);
    let small: Vec<Top> = tops.iter().filter(is_index).copied().collect();
    let last = *tops.last().unwrap();
    if last.at != moov.at && &last.name == b"moov" {
        // Stopped halfway through the last step below: do the rest of it.
        for t in small.iter().chain([&moov]) {
            rename(&mut f, t, b"free").map_err(io)?;
        }
        return Ok(true);
    }
    let body = read_box(&mut f, &moov).map_err(io)?;
    if small.is_empty() {
        // Ordinary already; empty if its own index names no samples.
        return Ok(child(&body, b"mvex").is_none());
    }
    let mut all = tracks(&body).ok_or("The recording's index can't be read")?;
    let mut end = moov.at + moov.size;
    for (i, t) in tops.iter().enumerate() {
        if &t.name != b"moof" {
            continue;
        }
        let kept: Vec<(usize, u64, Option<u64>, Option<u32>)> =
            all.iter().map(|t| (t.samples.len(), t.end, t.start, t.samples.last().map(|s| s.duration))).collect();
        let moof = read_box(&mut f, t).map_err(io)?;
        // Its data has to be there whole.
        let data = tops[i + 1..].iter().take_while(|t| &t.name != b"moof").filter(|t| &t.name == b"mdat").last();
        let Some(data) = data.filter(|d| fragment(&moof, t.at, d.at + d.size, &mut all).is_some()) else {
            for (t, (n, e, s, d)) in all.iter_mut().zip(kept) {
                t.samples.truncate(n);
                (t.end, t.start) = (e, s);
                if let (Some(last), Some(d)) = (t.samples.last_mut(), d) {
                    last.duration = d;
                }
            }
            break;
        };
        end = data.at + data.size;
    }
    if all.iter().all(|t| t.samples.is_empty()) {
        return Ok(false);
    }
    let new = index(&body, &all).ok_or("The recording's index can't be made")?;
    // The new index first, whole and on the disk; only then the small ones go.
    f.set_len(end).map_err(io)?;
    f.seek(SeekFrom::Start(end)).map_err(io)?;
    f.write_all(&new).map_err(io)?;
    f.sync_data().map_err(io)?;
    for t in small.iter().filter(|t| t.at < end).chain([&moov]) {
        rename(&mut f, t, b"free").map_err(io)?;
    }
    Ok(true)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn full(name: &Name, words: &[u32]) -> Vec<u8> {
        make(name, &words.iter().flat_map(|w| w.to_be_bytes()).collect::<Vec<_>>())
    }

    fn trak(id: u32, scale: u32, kind: &Name) -> Vec<u8> {
        let mut hdlr = vec![0u8; 8];
        hdlr.extend(kind);
        hdlr.extend([0; 13]);
        let stbl = make(b"stbl", &full(b"stsd", &[0, 0]));
        let minf = make(b"minf", &[make(b"dinf", &[]), stbl].concat());
        let mdia = make(b"mdia", &[full(b"mdhd", &[0, 0, 0, scale, 0, 0]), make(b"hdlr", &hdlr), minf].concat());
        make(b"trak", &[full(b"tkhd", &[7, 0, 0, id, 0, 0, 0]), mdia].concat())
    }

    /// A fragment: each track's id, start and samples (size, duration, key).
    fn frag(tracks: &[(u32, u32, &[(u32, u32, bool)])]) -> Vec<u8> {
        let build = |skip: u32| {
            let mut data = 8 + skip;
            let mut b = full(b"mfhd", &[0, 1]);
            for (id, start, samples) in tracks {
                let mut run = vec![0x701u32, samples.len() as u32, data];
                for (size, duration, key) in *samples {
                    run.extend([*duration, *size, if *key { 0 } else { NOT_KEY }]);
                    data += size;
                }
                b.extend(make(b"traf", &[full(b"tfhd", &[0x20000, *id]), full(b"tfdt", &[0, *start]), full(b"trun", &run)].concat()));
            }
            make(b"moof", &b)
        };
        let size = build(0).len() as u32;
        let bytes: u32 = tracks.iter().flat_map(|t| t.2).map(|s| s.0).sum();
        [build(size), make(b"mdat", &vec![0xAB; bytes as usize])].concat()
    }

    fn head() -> Vec<u8> {
        let mvex = make(b"mvex", &[full(b"trex", &[0, 1, 1, 0, 0, 0]), full(b"trex", &[0, 2, 1, 0, 0, 0])].concat());
        let moov = make(b"moov", &[full(b"mvhd", &[0, 0, 0, 1000, 0, 0x10000]), trak(1, 30, b"vide"), trak(2, 48000, b"soun"), mvex].concat());
        [make(b"ftyp", b"mp42"), moov].concat()
    }

    fn file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("md-mp4-{name}-{}.mp4", crate::util::random_hex(4)));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn names(b: &[u8]) -> Vec<String> {
        children(b).iter().map(|(n, _)| String::from_utf8_lossy(n).into_owned()).collect()
    }

    fn words(b: &[u8]) -> Vec<u32> {
        b.chunks_exact(4).map(|c| be32(c, 0).unwrap()).collect()
    }

    fn stbl(b: &[u8], nth: usize) -> Vec<u8> {
        let moov = child(b, b"moov").unwrap();
        let t = children(moov).into_iter().filter(|(n, _)| n == b"trak").nth(nth).unwrap().1;
        child(child(child(t, b"mdia").unwrap(), b"minf").unwrap(), b"stbl").unwrap().to_vec()
    }

    #[test]
    fn fragments_become_one_index_and_the_data_stays_where_it_was() {
        let whole = [
            head(),
            frag(&[(1, 0, &[(100, 1, true), (10, 1, false)]), (2, 0, &[(20, 1024, true), (21, 1024, true)])]),
            // The next fragment begins a frame later than the last one ended.
            frag(&[(1, 3, &[(90, 1, true)]), (2, 2048, &[(22, 1024, true)])]),
        ]
        .concat();
        let p = file("whole", &whole);
        assert_eq!(finish(&p), Ok(true));
        let b = std::fs::read(&p).unwrap();
        assert_eq!(names(&b), ["ftyp", "free", "free", "mdat", "free", "mdat", "moov"]);
        let v = stbl(&b, 0);
        assert_eq!(words(child(&v, b"stts").unwrap()), [0, 3, 1, 1, 1, 2, 1, 1]);
        assert_eq!(words(child(&v, b"stss").unwrap()), [0, 2, 1, 3]);
        assert_eq!(words(child(&v, b"stsz").unwrap()), [0, 0, 3, 100, 10, 90]);
        assert_eq!(words(child(&v, b"stsc").unwrap()), [0, 2, 1, 2, 1, 2, 1, 1]);
        let chunks = words(child(&v, b"stco").unwrap());
        assert!(chunks[2..].iter().all(|c| b[*c as usize..*c as usize + 90].iter().all(|x| *x == 0xAB)), "{chunks:?}");
        assert!(child(&stbl(&b, 1), b"stss").is_none());
        // 4 frames of a thirtieth.
        assert_eq!(words(child(child(&b, b"moov").unwrap(), b"mvhd").unwrap())[4], 133);
        // Again: nothing to do.
        assert_eq!(finish(&p), Ok(true));
        assert_eq!(std::fs::read(&p).unwrap(), b);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn a_recording_cut_off_keeps_all_but_its_last_piece() {
        let first = [head(), frag(&[(1, 0, &[(100, 1, true)])])].concat();
        let second = frag(&[(1, 1, &[(80, 1, true)])]);
        for cut in [second.len() - 1, second.len() - 60, 20, 6, 0] {
            let p = file("cut", &[&first[..], &second[..cut]].concat());
            assert_eq!(finish(&p), Ok(true), "cut at {cut}");
            let b = std::fs::read(&p).unwrap();
            assert_eq!(names(&b), ["ftyp", "free", "free", "mdat", "moov"], "cut at {cut}");
            assert_eq!(words(child(&stbl(&b, 0), b"stsz").unwrap()), [0, 0, 1, 100]);
            let _ = std::fs::remove_file(p);
        }
    }

    #[test]
    fn cut_off_while_it_was_being_finished_it_is_finished_the_next_time() {
        let p = file("half", &[head(), frag(&[(1, 0, &[(100, 1, true)])])].concat());
        finish(&p).unwrap();
        let mut b = std::fs::read(&p).unwrap();
        // The old index still has its name, as if the power went before that step.
        let at = make(b"ftyp", b"mp42").len() + 4;
        b[at..at + 4].copy_from_slice(b"moov");
        std::fs::write(&p, &b).unwrap();
        assert_eq!(finish(&p), Ok(true));
        assert_eq!(names(&std::fs::read(&p).unwrap()), ["ftyp", "free", "free", "mdat", "moov"]);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn an_empty_recording_and_a_file_that_is_none_are_told_apart_from_a_good_one() {
        for bytes in [head(), Vec::new(), b"not a video at all".to_vec()] {
            let p = file("none", &bytes);
            assert_eq!(finish(&p), Ok(false));
            let _ = std::fs::remove_file(p);
        }
    }
}
