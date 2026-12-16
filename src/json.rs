//! Minimal JSON value with Python-`json.dumps` compatible formatting.
//!
//! Python is the oracle for MemCore's CLI/MCP output (`ensure_ascii=False`,
//! `indent=2` for CLI results, default separators for MCP lines). Keeping an
//! insertion-ordered value here lets the Rust port emit byte-identical text.

use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum J {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    pub fn s(v: impl Into<String>) -> J {
        J::Str(v.into())
    }

    pub fn obj(pairs: Vec<(&str, J)>) -> J {
        J::Obj(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    pub fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn push(&mut self, key: &str, value: J) {
        if let J::Obj(pairs) = self {
            pairs.push((key.to_string(), value));
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            J::Str(s) => Some(s),
            _ => None,
        }
    }
}

pub fn value_to_j(v: Option<&Value>) -> J {
    match v {
        None | Some(Value::Null) => J::Null,
        Some(Value::Bool(b)) => J::Bool(*b),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                J::Int(i)
            } else {
                J::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        Some(Value::String(s)) => J::Str(s.clone()),
        Some(Value::Array(items)) => J::Arr(items.iter().map(|x| value_to_j(Some(x))).collect()),
        Some(Value::Object(map)) => J::Obj(
            map.iter()
                .map(|(k, v)| (k.clone(), value_to_j(Some(v))))
                .collect(),
        ),
    }
}

/// `json.dumps(s, ensure_ascii=False)` string literal escaping.
pub fn esc_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn fmt_float(f: f64) -> String {
    if f.is_nan() {
        return "NaN".to_string();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    let mut s = format!("{:?}", f);
    if let Some(pos) = s.find(['e', 'E']) {
        let mant = &s[..pos];
        let exp = &s[pos + 1..];
        let (sign, digits) = match exp.strip_prefix('-') {
            Some(rest) => ("-", rest),
            None => ("+", exp.strip_prefix('+').unwrap_or(exp)),
        };
        let digits = if digits.len() < 2 {
            format!("0{}", digits)
        } else {
            digits.to_string()
        };
        s = format!("{}e{}{}", mant, sign, digits);
    } else if !s.contains('.') {
        s.push_str(".0");
    }
    s
}

fn write_scalar(v: &J, out: &mut String) -> bool {
    match v {
        J::Null => out.push_str("null"),
        J::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        J::Int(i) => out.push_str(&i.to_string()),
        J::Float(f) => out.push_str(&fmt_float(*f)),
        J::Str(s) => out.push_str(&esc_str(s)),
        _ => return false,
    }
    true
}

/// `json.dumps(v, ensure_ascii=False, indent=2)`
pub fn py_pretty(v: &J) -> String {
    let mut out = String::new();
    write_pretty(v, 0, &mut out);
    out
}

fn write_pretty(v: &J, level: usize, out: &mut String) {
    if write_scalar(v, out) {
        return;
    }
    match v {
        J::Arr(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            let pad = "  ".repeat(level + 1);
            for (i, it) in items.iter().enumerate() {
                out.push_str(&pad);
                write_pretty(it, level + 1, out);
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&"  ".repeat(level));
            out.push(']');
        }
        J::Obj(pairs) => {
            if pairs.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            let pad = "  ".repeat(level + 1);
            for (i, (k, val)) in pairs.iter().enumerate() {
                out.push_str(&pad);
                out.push_str(&esc_str(k));
                out.push_str(": ");
                write_pretty(val, level + 1, out);
                if i + 1 < pairs.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&"  ".repeat(level));
            out.push('}');
        }
        _ => unreachable!(),
    }
}

/// `json.dumps(v, ensure_ascii=False)` — Python's default separators are
/// `", "` and `": "`.
pub fn py_compact(v: &J) -> String {
    let mut out = String::new();
    write_compact(v, &mut out);
    out
}

fn write_compact(v: &J, out: &mut String) {
    if write_scalar(v, out) {
        return;
    }
    match v {
        J::Arr(items) => {
            out.push('[');
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_compact(it, out);
            }
            out.push(']');
        }
        J::Obj(pairs) => {
            out.push('{');
            for (i, (k, val)) in pairs.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&esc_str(k));
                out.push_str(": ");
                write_compact(val, out);
            }
            out.push('}');
        }
        _ => unreachable!(),
    }
}
