//! Formatting numbers and JSON exactly the way Perl and JSON::XS do, so
//! nacre's reports can be diffed byte-for-byte against `cover`'s.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde_json::Value;

/// A Perl numeric scalar: an IV prints as an integer, an NV as `%.15g`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    pub fn as_f64(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
        }
    }

    /// `a / b` the way Perl's pp_divide does it: an integer when the
    /// division is exact, a double otherwise.
    pub fn div(a: i64, b: i64) -> Num {
        if b != 0 && a % b == 0 {
            Num::Int(a / b)
        } else {
            Num::Float(a as f64 / b as f64)
        }
    }

    /// `a - b` with Perl's IV/NV rules.
    pub fn sub_from(a: i64, b: Num) -> Num {
        match b {
            Num::Int(i) => Num::Int(a - i),
            Num::Float(f) => Num::Float(a as f64 - f),
        }
    }
}

impl std::fmt::Display for Num {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Num::Int(i) => write!(f, "{i}"),
            Num::Float(x) => f.write_str(&fmt_g(*x, 15)),
        }
    }
}

/// C's `%.{prec}g`.
pub fn fmt_g(v: f64, prec: usize) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Inf".into() } else { "-Inf".into() };
    }
    if v == 0.0 {
        return if v.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    let prec = prec.max(1);
    let sci = format!("{:.*e}", prec - 1, v);
    let (mant, exp) = sci.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    if exp < -4 || exp >= prec as i32 {
        let mant = strip_zeros(mant);
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{mant}e{sign}{:02}", exp.abs())
    } else {
        let decimals = (prec as i32 - 1 - exp).max(0) as usize;
        strip_zeros(&format!("{:.*}", decimals, v)).to_string()
    }
}

fn strip_zeros(s: &str) -> &str {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        s
    }
}

/// A JSON value with Perl number semantics, for output.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(Num),
    Str(String),
    Arr(Vec<Json>),
    Obj(BTreeMap<String, Json>),
}

impl From<&Value> for Json {
    fn from(v: &Value) -> Json {
        match v {
            Value::Null => Json::Null,
            Value::Bool(b) => Json::Bool(*b),
            Value::Number(n) => match n.as_i64() {
                Some(i) => Json::Num(Num::Int(i)),
                None => match n.as_u64() {
                    Some(u) => Json::Num(Num::Float(u as f64)),
                    None => Json::Num(Num::Float(n.as_f64().unwrap_or(0.0))),
                },
            },
            Value::String(s) => Json::Str(s.clone()),
            Value::Array(a) => Json::Arr(a.iter().map(Json::from).collect()),
            Value::Object(o) => {
                Json::Obj(o.iter().map(|(k, v)| (k.clone(), Json::from(v))).collect())
            }
        }
    }
}

/// Serialize like `JSON::XS->new->utf8->ascii->pretty->canonical`, which is
/// what Devel::Cover's JSON IO uses with DEVEL_COVER_IO_OPTIONS=pretty and
/// what the JSON report always uses.
pub fn to_pretty(v: &Json) -> String {
    let mut out = String::new();
    write_pretty(&mut out, v, 0);
    out.push('\n');
    out
}

fn write_pretty(out: &mut String, v: &Json, depth: usize) {
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Num(n) => {
            let _ = write!(out, "{n}");
        }
        Json::Str(s) => write_str(out, s),
        Json::Arr(a) if a.is_empty() => out.push_str("[]"),
        Json::Obj(o) if o.is_empty() => out.push_str("{}"),
        Json::Arr(a) => {
            out.push_str("[\n");
            for (i, x) in a.iter().enumerate() {
                indent(out, depth + 1);
                write_pretty(out, x, depth + 1);
                if i + 1 < a.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(out, depth);
            out.push(']');
        }
        Json::Obj(o) => {
            out.push_str("{\n");
            let n = o.len();
            for (i, (k, x)) in o.iter().enumerate() {
                indent(out, depth + 1);
                write_str(out, k);
                out.push_str(" : ");
                write_pretty(out, x, depth + 1);
                if i + 1 < n {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(out, depth);
            out.push('}');
        }
    }
}

fn indent(out: &mut String, depth: usize) {
    for _ in 0..depth * 3 {
        out.push(' ');
    }
}

fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c if (c as u32) < 0x80 => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    let _ = write!(out, "\\u{:04x}", u);
                }
            }
        }
    }
    out.push('"');
}

/// How Perl stringifies a JSON-decoded scalar: strings as-is, numbers
/// as IV or `%.15g`, booleans as 1/"", undef (null) as "".
pub fn perl_str(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => {
            if *b {
                "1".into()
            } else {
                String::new()
            }
        }
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.to_string(),
            None => match n.as_u64() {
                Some(u) => u.to_string(),
                None => fmt_g(n.as_f64().unwrap_or(0.0), 15),
            },
        },
        other => other.to_string(),
    }
}

/// Perl's `sprintf` for the subset of conversions the text reports use:
/// `%s`, `%Ns`, `%-Ns` and `%%`. As in Perl, missing arguments format as
/// empty strings (undef) and extra arguments are ignored.
pub fn sprintf(fmt: &str, args: &[&str]) -> String {
    let mut out = String::new();
    let mut args = args.iter();
    let mut chars = fmt.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'%') {
            chars.next();
            out.push('%');
            continue;
        }
        let left = chars.peek() == Some(&'-');
        if left {
            chars.next();
        }
        let mut width = 0usize;
        while let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
            width = width * 10 + d as usize;
            chars.next();
        }
        match chars.next() {
            Some('s') => {
                let a = args.next().copied().unwrap_or("");
                if left {
                    let _ = write!(out, "{a:<width$}");
                } else {
                    let _ = write!(out, "{a:>width$}");
                }
            }
            Some(other) => {
                // Not used by the reports; keep it visible rather than guess.
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
}

/// `scalar gmtime $t`, e.g. `Thu Sep  4 12:34:56 2025`.
pub fn gmtime(t: f64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let secs = if t.is_finite() { t.trunc() as i64 } else { 0 };
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (h, m, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!(
        "{} {} {:2} {:02}:{:02}:{:02} {}",
        DAYS[days.rem_euclid(7) as usize],
        MONTHS[(mo - 1) as usize],
        d,
        h,
        m,
        s,
        y
    )
}

/// Perl's `scalar localtime $t`.
pub fn localtime(t: i64) -> String {
    // SAFETY: localtime_r only writes the struct it is given.
    let offset = unsafe {
        let t = t as _; // time_t, a name libc deprecates on musl
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm.tm_gmtoff
    };
    gmtime((t + offset as i64) as f64)
}

/// The local date and time as `YYYY-MM-DD hh:mm:ss`.
pub fn local_date() -> String {
    // SAFETY: localtime_r only writes the struct it is given.
    let tm = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprintf_like_perl() {
        assert_eq!(
            sprintf("%-5s %3s %6s|%s", &["line", "err", "%"]),
            "line  err      %|"
        );
        assert_eq!(sprintf("%s%%", &["a", "extra"]), "a%");
    }

    #[test]
    fn gmtime_like_perl() {
        // perl -e 'print scalar gmtime 1757000000.7'
        assert_eq!(gmtime(1757000000.7), "Thu Sep  4 15:33:20 2025");
        assert_eq!(gmtime(0.0), "Thu Jan  1 00:00:00 1970");
        assert_eq!(gmtime(951782400.0), "Tue Feb 29 00:00:00 2000");
    }

    #[test]
    fn g15_matches_json_xs() {
        // Expected strings are JSON::XS 4.x output on perl 5.34.
        let cases = [
            (1e20, "1e+20"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (1797976728.195432, "1797976728.19543"),
            (1.0 / 3.0, "0.333333333333333"),
            (-0.0, "-0"),
            (1e15, "1e+15"),
            (100.0 - 100.0 / 3.0, "66.6666666666667"),
            (99.99999999999999, "100"),
        ];
        for (v, want) in cases {
            assert_eq!(fmt_g(v, 15), want, "{v}");
        }
    }

    #[test]
    fn perl_division() {
        assert_eq!(Num::div(100, 4), Num::Int(25));
        assert_eq!(Num::sub_from(100, Num::div(100, 4)), Num::Int(75));
        assert_eq!(
            Num::sub_from(100, Num::div(100, 3)).to_string(),
            "66.6666666666667"
        );
    }

    #[test]
    fn pretty_matches_json_xs_layout() {
        let mut o = BTreeMap::new();
        o.insert(
            "b".to_string(),
            Json::Arr(vec![Json::Num(Num::Int(1)), Json::Null]),
        );
        o.insert("a".to_string(), Json::Str("é\u{1}/\"".into()));
        o.insert("c".to_string(), Json::Obj(BTreeMap::new()));
        let s = to_pretty(&Json::Obj(o));
        assert_eq!(
            s,
            "{\n   \"a\" : \"\\u00e9\\u0001/\\\"\",\n   \"b\" : [\n      1,\n      null\n   ],\n   \"c\" : {}\n}\n"
        );
    }
}
