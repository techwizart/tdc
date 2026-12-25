//! RFC 8785 canonical JSON, SHA-256 digests and exact value interning.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// ECMAScript `Number::toString` for a finite double.
pub fn es_number(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    let sign = if x < 0.0 { "-" } else { "" };
    let sci = format!("{:e}", x.abs());
    let (mant, exp) = sci.split_once('e').expect("LowerExp always prints an exponent");
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp.parse::<i32>().expect("exponent is an integer") + 1;
    let body = if k <= n && n <= 21 {
        format!("{}{}", digits, "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{}", "0".repeat((-n) as usize), digits)
    } else {
        let e = n - 1;
        let s = if e < 0 { '-' } else { '+' };
        if k == 1 { format!("{}e{}{}", digits, s, e.abs()) } else { format!("{}.{}e{}{}", &digits[..1], &digits[1..], s, e.abs()) }
    };
    format!("{sign}{body}")
}

fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            // RFC 8785 numbers are IEEE doubles. Integers outside the exact range are kept
            // verbatim, so two distinct 64-bit integers never share a digest.
            const EXACT: u64 = 1 << 53;
            match (n.as_i64(), n.as_u64()) {
                (Some(i), _) if i.unsigned_abs() > EXACT => out.push_str(&i.to_string()),
                (None, Some(u)) => out.push_str(&u.to_string()),
                _ => out.push_str(&es_number(n.as_f64().expect("JSON numbers are finite"))),
            }
        }
        Value::String(s) => write_string(s, out),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(x, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            let mut members: Vec<(&String, &Value)> = o.iter().collect();
            members.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
            out.push('{');
            for (i, (k, x)) in members.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(k, out);
                out.push(':');
                write(x, out);
            }
            out.push('}');
        }
    }
}

pub fn canonical(v: &Value) -> String {
    let mut out = String::new();
    write(v, &mut out);
    out
}

/// Canonical form of an object whose members are written already, by key. For something large, so that its values never exist all at once.
pub fn canonical_object<'a>(members: impl IntoIterator<Item = (&'a str, String)>) -> String {
    let mut members: Vec<(&str, String)> = members.into_iter().collect();
    members.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
    let mut out = String::from("{");
    for (i, (k, text)) in members.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_string(k, &mut out);
        out.push(':');
        out.push_str(text);
    }
    out.push('}');
    out
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-256 of the canonical form.
pub fn digest(v: &Value) -> String {
    sha256_hex(canonical(v).as_bytes())
}

/// Injective mapping from canonical JSON (or an absent value) to small integers.
/// Identifier 0 is never produced, so verified code may reserve it for "no value".
#[derive(Default, Debug)]
pub struct Interner {
    ids: BTreeMap<String, u64>,
}

impl Interner {
    fn intern(&mut self, key: String) -> u64 {
        let next = self.ids.len() as u64 + 1;
        *self.ids.entry(key).or_insert(next)
    }
    pub fn value(&mut self, v: &Value) -> u64 {
        self.intern(format!("v{}", canonical(v)))
    }
    pub fn optional(&mut self, v: Option<&Value>) -> u64 {
        match v {
            Some(v) => self.value(v),
            None => self.intern("absent".into()),
        }
    }
    pub fn text(&mut self, s: &str) -> u64 {
        self.intern(format!("t{s}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rfc8785_number_vectors() {
        for (x, s) in [
            (0.0, "0"),
            (-0.0, "0"),
            (5e-324, "5e-324"),
            (f64::MAX, "1.7976931348623157e+308"),
            (9007199254740992.0, "9007199254740992"),
            (295147905179352830000.0, "295147905179352830000"),
            (9.999999999999997e22, "9.999999999999997e+22"),
            (1e23, "1e+23"),
            (1e21, "1e+21"),
            (999999999999999900000.0, "999999999999999900000"),
            (0.000001, "0.000001"),
            (1e-7, "1e-7"),
            (333333333.3333333, "333333333.3333333"),
            (-2.5, "-2.5"),
        ] {
            assert_eq!(es_number(x), s);
        }
    }

    #[test]
    fn sorts_by_utf16_and_separates_null_from_absent() {
        assert_eq!(canonical(&json!({"\u{10000}":1, "\u{e000}":2, "a":"\n"})), "{\"a\":\"\\n\",\"\u{10000}\":1,\"\u{e000}\":2}");
        assert_eq!(digest(&json!({"a":2.0})), digest(&json!({"a":2})));
        assert_ne!(digest(&json!({"a":null})), digest(&json!({})));
        assert_ne!(digest(&json!(9007199254740993i64)), digest(&json!(9007199254740995i64)));
        let mut i = Interner::default();
        assert_ne!(i.optional(None), i.value(&Value::Null));
        assert_eq!(i.value(&json!(3)), i.value(&json!(3.0)));
        assert_ne!(i.value(&json!("3")), i.value(&json!(3)));
    }
}
