// SPDX-License-Identifier: AGPL-3.0-only
//! Bounded bencoding. Encoding is always canonical.
use std::collections::BTreeMap;

pub type Dict = BTreeMap<Vec<u8>, Value>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Dict(Dict),
}

impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Self::Int(v)
    }
}
impl From<&[u8]> for Value {
    fn from(v: &[u8]) -> Self {
        Self::Bytes(v.to_vec())
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        v.as_bytes().into()
    }
}
impl From<Dict> for Value {
    fn from(v: Dict) -> Self {
        Self::Dict(v)
    }
}

pub fn dict<const N: usize>(entries: [(&str, Value); N]) -> Dict {
    entries
        .into_iter()
        .map(|(key, value)| (key.as_bytes().to_vec(), value))
        .collect()
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Self::Dict(entries) => entries.get(key.as_bytes()),
            _ => None,
        }
    }
    pub fn int(&self, key: &str) -> Option<i64> {
        match self.get(key)? {
            Self::Int(v) => Some(*v),
            _ => None,
        }
    }
    pub fn bytes(&self, key: &str) -> Option<&[u8]> {
        match self.get(key)? {
            Self::Bytes(v) => Some(v),
            _ => None,
        }
    }
    pub fn list(&self, key: &str) -> Option<&[Value]> {
        match self.get(key)? {
            Self::List(v) => Some(v),
            _ => None,
        }
    }
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out);
        out
    }
    fn write(&self, out: &mut Vec<u8>) {
        let text = |bytes: &[u8], out: &mut Vec<u8>| {
            out.extend_from_slice(format!("{}:", bytes.len()).as_bytes());
            out.extend_from_slice(bytes);
        };
        match self {
            Self::Int(v) => out.extend_from_slice(format!("i{v}e").as_bytes()),
            Self::Bytes(v) => text(v, out),
            Self::List(v) => {
                out.push(b'l');
                v.iter().for_each(|item| item.write(out));
                out.push(b'e');
            }
            Self::Dict(v) => {
                out.push(b'd');
                for (key, item) in v {
                    text(key, out);
                    item.write(out);
                }
                out.push(b'e');
            }
        }
    }
}

pub fn decode(bytes: &[u8]) -> Option<Value> {
    decode_prefix(bytes)
        .filter(|(_, rest)| rest.is_empty())
        .map(|(value, _)| value)
}

/// One value and the bytes after it, as used by metadata messages.
pub fn decode_prefix(bytes: &[u8]) -> Option<(Value, &[u8])> {
    let mut parser = Parser {
        rest: bytes,
        budget: 4096,
    };
    let value = parser.value(0)?;
    Some((value, parser.rest))
}

struct Parser<'a> {
    rest: &'a [u8],
    budget: usize,
}

impl<'a> Parser<'a> {
    fn number(&mut self, end: u8) -> Option<i64> {
        let at = self.rest.iter().take(21).position(|b| *b == end)?;
        let text = std::str::from_utf8(&self.rest[..at]).ok()?;
        let value: i64 = text.parse().ok()?;
        // Rejects "+1", "-0" and leading zeros.
        (value.to_string() == text).then_some(())?;
        self.rest = &self.rest[at + 1..];
        Some(value)
    }
    fn text(&mut self) -> Option<&'a [u8]> {
        let size = usize::try_from(self.number(b':')?).ok()?;
        let (text, rest) = self.rest.split_at_checked(size)?;
        self.rest = rest;
        Some(text)
    }
    fn value(&mut self, depth: usize) -> Option<Value> {
        self.budget = self.budget.checked_sub(1)?;
        if depth > 8 {
            return None;
        }
        let kind = *self.rest.first()?;
        if kind.is_ascii_digit() {
            return self.text().map(Value::from);
        }
        self.rest = &self.rest[1..];
        match kind {
            b'i' => self.number(b'e').map(Value::Int),
            b'l' => {
                let mut list = Vec::new();
                while *self.rest.first()? != b'e' {
                    list.push(self.value(depth + 1)?);
                }
                self.rest = &self.rest[1..];
                Some(Value::List(list))
            }
            b'd' => {
                let mut entries = Dict::new();
                while *self.rest.first()? != b'e' {
                    let key = self.text()?.to_vec();
                    let value = self.value(depth + 1)?;
                    if entries.insert(key, value).is_some() {
                        return None;
                    }
                }
                self.rest = &self.rest[1..];
                Some(Value::Dict(entries))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_values_round_trip_and_malformed_ones_are_refused() {
        let value = Value::from(dict([
            ("b", Value::List(vec![(-3).into(), "x".into()])),
            ("a", dict([("n", 0.into())]).into()),
        ]));
        assert_eq!(value.encode(), b"d1:ad1:ni0ee1:bli-3e1:xee");
        assert_eq!(decode(&value.encode()), Some(value));
        for bad in [
            "",
            "i01e",
            "i-0e",
            "i+1e",
            "ie",
            "5:abc",
            "-1:a",
            "l",
            "d1:a",
            "d1:ai1e1:ai2ee",
            "di1ei2ee",
            "i1ei2e",
            "x",
            "99999999999999999999:a",
        ] {
            assert_eq!(decode(bad.as_bytes()), None, "{bad}");
        }
        assert_eq!(decode(&[b'l'; 5000]), None);
        assert_eq!(decode_prefix(b"i1etail"), Some((1.into(), &b"tail"[..])));
    }
}
