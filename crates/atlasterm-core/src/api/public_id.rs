//! Short public identifiers: `w1`, `w1:t2`, `w1:p3`.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PublicId {
    Workspace(u32),
    Tab { w: u32, t: u32 },
    Pane { w: u32, p: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicIdError(pub String);

impl fmt::Display for PublicIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Invalid public id format: '{}' (expected w<N>, w<N>:t<M>, or w<N>:p<K>)",
            self.0
        )
    }
}

impl std::error::Error for PublicIdError {}

impl PublicId {
    /// Parses `^w(\d+)(?::([tp])(\d+))?$` after trimming whitespace.
    pub fn parse(input: &str) -> Result<Self, PublicIdError> {
        let err = || PublicIdError(input.to_string());
        let s = input.trim();
        let rest = s.strip_prefix('w').ok_or_else(err)?;
        let (w_str, tail) = match rest.split_once(':') {
            Some((a, b)) => (a, Some(b)),
            None => (rest, None),
        };
        let w = parse_num(w_str).ok_or_else(err)?;
        let Some(tail) = tail else {
            return Ok(Self::Workspace(w));
        };
        let mut chars = tail.chars();
        let kind = chars.next().ok_or_else(err)?;
        let n = parse_num(chars.as_str()).ok_or_else(err)?;
        match kind {
            't' => Ok(Self::Tab { w, t: n }),
            'p' => Ok(Self::Pane { w, p: n }),
            _ => Err(err()),
        }
    }
}

fn parse_num(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

impl fmt::Display for PublicId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Workspace(w) => write!(f, "w{w}"),
            Self::Tab { w, t } => write!(f, "w{w}:t{t}"),
            Self::Pane { w, p } => write!(f, "w{w}:p{p}"),
        }
    }
}

impl FromStr for PublicId {
    type Err = PublicIdError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for PublicId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PublicId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}
