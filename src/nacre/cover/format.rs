//! The formats Devel::Cover stores its files in: JSON, Sereal and Storable.
//!
//! Sereal and Storable files are decoded into the [`Value`] that the JSON
//! backend would have written for the same data, so everything else reads
//! one shape. References are followed and blessings dropped. A string that
//! Perl holds as bytes becomes one character per byte, which is what it is
//! to Perl.

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde::de::DeserializeOwned;
use serde_json::{Map, Number, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Json,
    Sereal,
    Storable,
}

impl Format {
    /// A database without runs: `{runs => {}}`.
    pub fn empty_db(self) -> &'static [u8] {
        match self {
            Format::Json => br#"{"runs":{}}"#,
            // version 3, which every Sereal decoder since 2015 reads
            Format::Sereal => b"=\xF3rl\x03\0\x51\x64runs\x50",
            // as nstore writes it
            Format::Storable => b"pst0\x05\x0b\x03\0\0\0\x01\x04\x03\0\0\0\0\0\0\0\x04runs",
        }
    }
}

/// Which format `bytes` are in, or None if it is none of them. An empty
/// file counts as JSON, whose parser then reports it.
pub fn detect(bytes: &[u8]) -> Option<Format> {
    if bytes.starts_with(b"=srl") || bytes.starts_with(b"=\xF3rl") {
        return Some(Format::Sereal);
    }
    if bytes.starts_with(b"pst0") {
        return Some(Format::Storable);
    }
    match bytes.iter().find(|b| !b.is_ascii_whitespace()) {
        Some(b'{') | Some(b'[') | None => Some(Format::Json),
        _ => None,
    }
}

/// Decode a database or structure file of any format.
pub fn parse<T: DeserializeOwned>(bytes: &[u8], path: &Path) -> Result<T> {
    let value = match detect(bytes) {
        Some(Format::Json) => {
            return serde_json::from_slice(bytes)
                .with_context(|| format!("parsing {}", path.display()))
        }
        Some(Format::Sereal) => sereal(bytes),
        Some(Format::Storable) => storable(bytes),
        None => bail!("{} is not a Devel::Cover database file", path.display()),
    };
    value
        .and_then(|v| Ok(serde_json::from_value(v)?))
        .with_context(|| format!("parsing {}", path.display()))
}

/// Deeper than any Devel::Cover file; stops a cyclic reference.
const MAX_DEPTH: usize = 200;

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|e| *e <= self.b.len());
        let end = end.ok_or_else(|| anyhow!("file ends early, at byte {}", self.b.len()))?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into()?))
    }

    fn varint(&mut self) -> Result<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        bail!("number too long at byte {}", self.pos)
    }

    fn len(&mut self) -> Result<usize> {
        Ok(usize::try_from(self.varint()?)?)
    }
}

/// A Perl byte string: one character per byte.
fn bytes_str(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

fn utf8_str(b: &[u8]) -> Result<String> {
    Ok(std::str::from_utf8(b)?.to_string())
}

fn float(f: f64) -> Value {
    Number::from_f64(f).map_or(Value::Null, Value::Number)
}

fn key(v: Value) -> Result<String> {
    match v {
        Value::String(s) => Ok(s),
        other => bail!("hash key is not a string: {other}"),
    }
}

/// A Sereal document (https://github.com/Sereal/Sereal, sereal_spec.pod).
fn sereal(bytes: &[u8]) -> Result<Value> {
    let mut r = Reader { b: bytes, pos: 4 };
    let vt = r.byte()?;
    let (version, encoding) = (vt & 0x0f, vt >> 4);
    if encoding != 0 {
        bail!(
            "compressed Sereal is not supported (Devel::Cover does not compress); \
             collect with DEVEL_COVER_DB_FORMAT=JSON"
        );
    }
    let header = r.len()?;
    r.take(header)?;
    // Offsets count from 1 at the start of the body; in version 1, from 0
    // at the start of the document.
    let base = if version == 1 { 0 } else { r.pos - 1 };
    sereal_item(&mut r, base, 0)
}

fn sereal_at(r: &Reader, base: usize, offset: usize, depth: usize) -> Result<Value> {
    let pos = base
        .checked_add(offset)
        .ok_or_else(|| anyhow!("bad offset"))?;
    sereal_item(&mut Reader { b: r.b, pos }, base, depth)
}

fn sereal_hash(r: &mut Reader, base: usize, n: usize, depth: usize) -> Result<Value> {
    let mut m = Map::new();
    for _ in 0..n {
        let k = key(sereal_item(r, base, depth)?)?;
        m.insert(k, sereal_item(r, base, depth)?);
    }
    Ok(Value::Object(m))
}

fn sereal_array(r: &mut Reader, base: usize, n: usize, depth: usize) -> Result<Value> {
    (0..n)
        .map(|_| sereal_item(r, base, depth))
        .collect::<Result<Vec<_>>>()
        .map(Value::Array)
}

fn sereal_item(r: &mut Reader, base: usize, depth: usize) -> Result<Value> {
    if depth > MAX_DEPTH {
        bail!("nested too deeply, or refers to itself");
    }
    let d = depth + 1;
    let at = r.pos;
    // the high bit only marks items referred to later
    let tag = r.byte()? & 0x7f;
    Ok(match tag {
        0..=15 => Value::from(tag),
        16..=31 => Value::from(i64::from(tag) - 32),
        32 => Value::from(r.varint()?),
        33 => {
            let z = r.varint()?;
            Value::from((z >> 1) as i64 ^ -((z & 1) as i64))
        }
        34 => float(f64::from(f32::from_le_bytes(r.take(4)?.try_into()?))),
        35 => float(f64::from_le_bytes(r.take(8)?.try_into()?)),
        37 | 57 => Value::Null,
        38 => {
            let n = r.len()?;
            Value::String(bytes_str(r.take(n)?))
        }
        39 => {
            let n = r.len()?;
            Value::String(utf8_str(r.take(n)?)?)
        }
        40 | 48 | 63 => sereal_item(r, base, d)?, // REFN, WEAKEN, PAD
        41 | 46 | 47 => {
            let o = r.len()?;
            sereal_at(r, base, o, d)? // REFP, ALIAS, COPY
        }
        42 => {
            let n = r.len()?;
            sereal_hash(r, base, n, d)?
        }
        43 => {
            let n = r.len()?;
            sereal_array(r, base, n, d)?
        }
        44 => {
            sereal_item(r, base, d)?; // class name
            sereal_item(r, base, d)?
        }
        45 => {
            r.varint()?;
            sereal_item(r, base, d)?
        }
        52 | 58 => Value::String(String::new()),
        53 | 59 => Value::from(1),
        60 => Value::from(-i64::try_from(r.varint()?)?),
        64..=79 => sereal_array(r, base, usize::from(tag & 15), d)?,
        80..=95 => sereal_hash(r, base, usize::from(tag & 15), d)?,
        96..=127 => Value::String(bytes_str(r.take(usize::from(tag & 31))?)),
        _ => bail!("unexpected Sereal tag {tag} at byte {at}"),
    })
}

/// A file written by Storable's `nstore` (network byte order), which is what
/// Devel::Cover calls.
fn storable(bytes: &[u8]) -> Result<Value> {
    let mut r = Reader { b: bytes, pos: 4 };
    let major = r.byte()?;
    if major & 1 == 0 {
        bail!("Storable file in native byte order; Devel::Cover writes network order");
    }
    if major >> 1 != 2 {
        bail!("Storable format {} is not supported", major >> 1);
    }
    r.byte()?; // minor version
    let mut seen = Vec::new();
    storable_item(&mut r, &mut seen, 0)
}

fn storable_item(r: &mut Reader, seen: &mut Vec<Value>, depth: usize) -> Result<Value> {
    if depth > MAX_DEPTH {
        bail!("nested too deeply");
    }
    let d = depth + 1;
    let at = r.pos;
    let tag = r.byte()?;
    match tag {
        0 => {
            let i = r.u32()? as usize;
            return seen
                .get(i)
                .cloned()
                .ok_or_else(|| anyhow!("bad reference at byte {at}"));
        }
        // the class name, then the object, which is what gets numbered
        17 => {
            let n = r.byte()?;
            let n = if n & 0x80 != 0 {
                r.u32()? as usize
            } else {
                usize::from(n)
            };
            r.take(n)?;
            return storable_item(r, seen, d);
        }
        18 => {
            if r.byte()? & 0x80 != 0 {
                r.u32()?;
            }
            return storable_item(r, seen, d);
        }
        _ => {}
    }
    // Items are numbered when they start, before anything inside them.
    let slot = seen.len();
    seen.push(Value::Null);
    let v = match tag {
        1 | 10 | 23 | 24 => {
            let n = if tag == 1 || tag == 24 {
                r.u32()? as usize
            } else {
                usize::from(r.byte()?)
            };
            let b = r.take(n)?;
            Value::String(if tag >= 23 {
                utf8_str(b)?
            } else {
                bytes_str(b)
            })
        }
        2 => {
            let n = r.u32()?;
            let mut a = Vec::new();
            for _ in 0..n {
                a.push(storable_item(r, seen, d)?);
            }
            Value::Array(a)
        }
        3 | 25 => {
            if tag == 25 {
                r.byte()?; // hash flags
            }
            let n = r.u32()?;
            let mut m = Map::new();
            for _ in 0..n {
                let v = storable_item(r, seen, d)?;
                let flags = if tag == 25 { r.byte()? } else { 0 };
                let len = r.u32()? as usize;
                let k = r.take(len)?;
                let k = if flags & 1 != 0 {
                    utf8_str(k)?
                } else {
                    bytes_str(k)
                };
                m.insert(k, v);
            }
            Value::Object(m)
        }
        4 | 20 | 27 | 28 => storable_item(r, seen, d)?, // references
        5 | 14 | 31 => Value::Null,
        8 => Value::from(i64::from(r.byte()?) - 128),
        9 => Value::from(r.u32()? as i32),
        15 | 34 => Value::from(1),
        16 | 35 => Value::String(String::new()),
        _ => bail!("unexpected Storable tag {tag} at byte {at}"),
    };
    seen[slot] = v.clone();
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_databases() {
        for f in [Format::Json, Format::Sereal, Format::Storable] {
            assert_eq!(detect(f.empty_db()), Some(f));
            let v: Value = parse(f.empty_db(), Path::new("x")).unwrap();
            assert_eq!(v, serde_json::json!({"runs": {}}));
        }
    }
    use serde_json::json;

    fn p(b: &[u8]) -> Result<Value> {
        parse(b, Path::new("x"))
    }

    // Written out by hand from the format descriptions; scripts/fixtures.sh
    // with DB_FORMAT set checks real files.
    #[test]
    fn sereal_document() {
        let mut b = b"=\xF3rl\x05\x00".to_vec();
        b.extend(b"\x28\x2a\x03"); // REFN HASH 3
        b.extend(b"\x61n\x45\x01\x1d\x20\xac\x02\x25\x23");
        b.extend(1.5f64.to_le_bytes());
        b.extend(b"\x61\xe9\x27\x03\xe2\x98\xba");
        b.extend(b"\x61s\x62ab");
        assert_eq!(
            p(&b).unwrap(),
            json!({"n": [1, -3, 300, null, 1.5], "\u{e9}": "\u{263a}", "s": "ab"})
        );
    }

    #[test]
    fn sereal_copies_by_offset() {
        // [ "ab", COPY 2 ]: offset 1 is the first byte of the body
        assert_eq!(
            p(b"=\xF3rl\x05\x00\x42\x62ab\x2f\x02").unwrap(),
            json!(["ab", "ab"])
        );
        // an array holding itself
        assert!(p(b"=\xF3rl\x05\x00\x28\xab\x01\x29\x02").is_err());
    }

    #[test]
    fn storable_file() {
        let mut b = b"pst0\x05\x0b".to_vec();
        b.extend(b"\x19\x00\x00\x00\x00\x03"); // FLAG_HASH 3
        b.extend(b"\x04\x02\x00\x00\x00\x04\x08\x81\x08\x7d\x09\x00\x00\x01\x2c\x05");
        b.extend(b"\x00\x00\x00\x00\x01n");
        b.extend(b"\x17\x03\xe2\x98\xba\x00\x00\x00\x00\x01\xe9");
        b.extend(b"\x0a\x02ab\x01\x00\x00\x00\x03\xe2\x98\xba"); // UTF-8 key
        assert_eq!(
            p(&b).unwrap(),
            json!({"n": [1, -3, 300, null], "\u{e9}": "\u{263a}", "\u{263a}": "ab"})
        );
    }

    #[test]
    fn rejects_what_it_cannot_read() {
        assert!(p(b"hello").is_err());
        assert!(p(b"=\xF3rl\x15\x00").is_err(), "snappy");
        assert!(p(b"=\xF3rl\x05\x00\x2a\x7f").is_err(), "truncated");
        assert!(p(b"pst0\x04\x0b\x04").is_err(), "native order");
        assert!(p(b"").is_err());
    }
}
