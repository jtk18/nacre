//! Decoding of the per-run `count` arrays Devel::Cover writes.
//!
//! In a run file, `count.<file>.<criterion>` is a list whose positions line
//! up with the same criterion's list in the file's structure:
//!
//! * `statement`, `subroutine`, `pod`, `time`: one number per location
//! * `branch`, `condition`: one small array per location (2-4 numbers)
//!
//! Perl's JSON encoders will write a scalar as a string if it was ever used in
//! string context, and `undef` as `null`, so every number here is decoded
//! leniently: numbers, numeric strings and `null` (as 0) are all accepted.

use std::fmt;

use serde::de::{self, Deserializer, SeqAccess, Visitor};
use serde::Deserialize;

/// Counts recorded for one criterion of one file in one run.
#[derive(Debug, Clone, PartialEq)]
pub enum CritCounts {
    /// One number per location.
    Scalar(Vec<u64>),
    /// One array of numbers per location.
    Vector(Vec<Vec<u64>>),
}

impl CritCounts {
    pub fn len(&self) -> usize {
        match self {
            CritCounts::Scalar(v) => v.len(),
            CritCounts::Vector(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Add `other` into `self` position by position. Positions present in
    /// either side are kept (Devel::Cover creates a location the first time
    /// any run reports it).
    pub fn add(&mut self, other: &CritCounts) {
        match (self, other) {
            (CritCounts::Scalar(a), CritCounts::Scalar(b)) => add_scalar(a, b),
            (CritCounts::Vector(a), CritCounts::Vector(b)) => add_vector(a, b),
            (a @ CritCounts::Scalar(_), b @ CritCounts::Vector(_)) => {
                // An all-null vector criterion decodes as Scalar; promote.
                let mut v = a.to_vector();
                add_vector(&mut v, b.as_vector());
                *a = CritCounts::Vector(v);
            }
            (CritCounts::Vector(a), b @ CritCounts::Scalar(_)) => {
                add_vector(a, &b.to_vector());
            }
        }
    }

    /// The counts as vectors; scalar entries become empty vectors. Used when
    /// a list that should hold arrays held only `null`s.
    pub fn to_vector(&self) -> Vec<Vec<u64>> {
        match self {
            CritCounts::Scalar(v) => vec![Vec::new(); v.len()],
            CritCounts::Vector(v) => v.clone(),
        }
    }

    fn as_vector(&self) -> &Vec<Vec<u64>> {
        match self {
            CritCounts::Vector(v) => v,
            CritCounts::Scalar(_) => unreachable!("checked by caller"),
        }
    }
}

fn add_scalar(a: &mut Vec<u64>, b: &[u64]) {
    if a.len() < b.len() {
        a.resize(b.len(), 0);
    }
    for (x, y) in a.iter_mut().zip(b) {
        *x = x.saturating_add(*y);
    }
}

fn add_vector(a: &mut Vec<Vec<u64>>, b: &[Vec<u64>]) {
    if a.len() < b.len() {
        a.resize(b.len(), Vec::new());
    }
    for (x, y) in a.iter_mut().zip(b) {
        add_scalar(x, y);
    }
}

/// One element of a count list before we know which kind of list it is.
enum Elem {
    Num(u64),
    Arr(Vec<u64>),
}

impl<'de> Deserialize<'de> for CritCounts {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = CritCounts;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a list of coverage counts")
            }
            fn visit_unit<E>(self) -> Result<CritCounts, E> {
                Ok(CritCounts::Scalar(Vec::new()))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<CritCounts, A::Error> {
                let mut elems: Vec<Elem> = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                let mut any_arr = false;
                while let Some(LenientElem(e)) = seq.next_element()? {
                    any_arr |= matches!(e, Elem::Arr(_));
                    elems.push(e);
                }
                Ok(if any_arr {
                    CritCounts::Vector(
                        elems
                            .into_iter()
                            .map(|e| match e {
                                Elem::Arr(v) => v,
                                Elem::Num(_) => Vec::new(),
                            })
                            .collect(),
                    )
                } else {
                    CritCounts::Scalar(
                        elems
                            .into_iter()
                            .map(|e| match e {
                                Elem::Num(n) => n,
                                Elem::Arr(_) => 0,
                            })
                            .collect(),
                    )
                })
            }
        }
        d.deserialize_any(V)
    }
}

struct LenientElem(Elem);

impl<'de> Deserialize<'de> for LenientElem {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = LenientElem;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a count or a list of counts")
            }
            fn visit_u64<E>(self, v: u64) -> Result<LenientElem, E> {
                Ok(LenientElem(Elem::Num(v)))
            }
            fn visit_i64<E>(self, v: i64) -> Result<LenientElem, E> {
                Ok(LenientElem(Elem::Num(v.max(0) as u64)))
            }
            fn visit_f64<E>(self, v: f64) -> Result<LenientElem, E> {
                Ok(LenientElem(Elem::Num(perl_num_to_u64(v))))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<LenientElem, E> {
                Ok(LenientElem(Elem::Num(perl_num_to_u64(perl_numify(v)))))
            }
            fn visit_bool<E>(self, v: bool) -> Result<LenientElem, E> {
                Ok(LenientElem(Elem::Num(v as u64)))
            }
            fn visit_unit<E>(self) -> Result<LenientElem, E> {
                Ok(LenientElem(Elem::Num(0)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<LenientElem, A::Error> {
                let mut v = Vec::with_capacity(4);
                while let Some(LenientNum(n)) = seq.next_element()? {
                    v.push(n);
                }
                Ok(LenientElem(Elem::Arr(v)))
            }
        }
        d.deserialize_any(V)
    }
}

/// A number decoded the way Perl would numify it; `null` is 0.
pub struct LenientNum(pub u64);

impl<'de> Deserialize<'de> for LenientNum {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = LenientNum;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a count")
            }
            fn visit_u64<E>(self, v: u64) -> Result<LenientNum, E> {
                Ok(LenientNum(v))
            }
            fn visit_i64<E>(self, v: i64) -> Result<LenientNum, E> {
                Ok(LenientNum(v.max(0) as u64))
            }
            fn visit_f64<E>(self, v: f64) -> Result<LenientNum, E> {
                Ok(LenientNum(perl_num_to_u64(v)))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<LenientNum, E> {
                Ok(LenientNum(perl_num_to_u64(perl_numify(v))))
            }
            fn visit_bool<E>(self, v: bool) -> Result<LenientNum, E> {
                Ok(LenientNum(v as u64))
            }
            fn visit_unit<E>(self) -> Result<LenientNum, E> {
                Ok(LenientNum(0))
            }
        }
        d.deserialize_any(V)
    }
}

/// A line number (or other integer) that may arrive as a number, a string,
/// or `null`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PerlInt(pub Option<i64>);

impl<'de> Deserialize<'de> for PerlInt {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = PerlInt;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an integer")
            }
            fn visit_u64<E>(self, v: u64) -> Result<PerlInt, E> {
                Ok(PerlInt(Some(v as i64)))
            }
            fn visit_i64<E>(self, v: i64) -> Result<PerlInt, E> {
                Ok(PerlInt(Some(v)))
            }
            fn visit_f64<E>(self, v: f64) -> Result<PerlInt, E> {
                Ok(PerlInt(Some(v as i64)))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<PerlInt, E> {
                Ok(PerlInt(Some(perl_numify(v) as i64)))
            }
            fn visit_unit<E>(self) -> Result<PerlInt, E> {
                Ok(PerlInt(None))
            }
        }
        d.deserialize_any(V)
    }
}

fn perl_num_to_u64(v: f64) -> u64 {
    if v.is_finite() && v > 0.0 {
        v as u64
    } else {
        0
    }
}

/// Perl's string-to-number conversion: leading whitespace, then the longest
/// numeric prefix; anything else is 0.
pub fn perl_numify(s: &str) -> f64 {
    let t = s.trim_start();
    let bytes = t.as_bytes();
    let mut end = 0;
    let mut seen_digit = false;
    let mut seen_dot = false;
    let mut seen_exp = false;
    while end < bytes.len() {
        let c = bytes[end];
        match c {
            b'0'..=b'9' => seen_digit = true,
            b'+' | b'-' if end == 0 => {}
            b'+' | b'-' if seen_exp && matches!(bytes[end - 1], b'e' | b'E') => {}
            b'.' if !seen_dot && !seen_exp => seen_dot = true,
            b'e' | b'E' if seen_digit && !seen_exp => seen_exp = true,
            _ => break,
        }
        end += 1;
    }
    // Back off a dangling exponent marker or sign ("1e", "1e+").
    let mut num = &t[..end];
    while let Some(last) = num.as_bytes().last() {
        if matches!(last, b'e' | b'E' | b'+' | b'-') {
            num = &num[..num.len() - 1];
        } else {
            break;
        }
    }
    num.parse().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_scalar_and_vector_lists() {
        let s: CritCounts = serde_json::from_str("[1,null,\"3\",2.0]").unwrap();
        assert_eq!(s, CritCounts::Scalar(vec![1, 0, 3, 2]));
        let v: CritCounts = serde_json::from_str("[[0,1],[2,null,1],null]").unwrap();
        assert_eq!(
            v,
            CritCounts::Vector(vec![vec![0, 1], vec![2, 0, 1], vec![]])
        );
    }

    #[test]
    fn adds_with_union_length() {
        let mut a = CritCounts::Vector(vec![vec![1, 0]]);
        a.add(&CritCounts::Vector(vec![vec![0, 2, 1], vec![3, 0]]));
        assert_eq!(a, CritCounts::Vector(vec![vec![1, 2, 1], vec![3, 0]]));
        let mut s = CritCounts::Scalar(vec![1]);
        s.add(&CritCounts::Scalar(vec![1, 5]));
        assert_eq!(s, CritCounts::Scalar(vec![2, 5]));
    }

    #[test]
    fn numifies_like_perl() {
        assert_eq!(perl_numify("  42abc"), 42.0);
        assert_eq!(perl_numify("1.5e3x"), 1500.0);
        assert_eq!(perl_numify("1e"), 1.0);
        assert_eq!(perl_numify("abc"), 0.0);
        assert_eq!(perl_numify("-7"), -7.0);
    }
}
