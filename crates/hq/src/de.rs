//! Lenient field deserializers: the server is JavaScript over SQLite, so
//! booleans may arrive as 0/1, strings as null, and new fields appear without
//! notice. A surprise in one field must not fail a whole response.

use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// `null` (or a missing field, with `#[serde(default)]`) becomes `T::default()`.
pub fn nullable<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// ISO-8601 / RFC 3339 (what the server sends), SQLite's `YYYY-MM-DD HH:MM:SS`,
/// or epoch milliseconds. Anything else becomes `None`.
pub fn ts<'de, D>(d: D) -> Result<Option<DateTime<Utc>>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(parse_ts(&Value::deserialize(d)?))
}

pub fn parse_ts(v: &Value) -> Option<DateTime<Utc>> {
    match v {
        Value::String(s) => DateTime::parse_from_rfc3339(s)
            .map(|t| t.with_timezone(&Utc))
            .ok()
            .or_else(|| {
                NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f")
                    .ok()
                    .map(|n| n.and_utc())
            }),
        Value::Number(n) => n.as_i64().and_then(DateTime::from_timestamp_millis),
        _ => None,
    }
}

/// true/false, 0/1, "1"/"true"; anything else is false.
pub fn flag<'de, D>(d: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(truthy(&Value::deserialize(d)?).unwrap_or(false))
}

fn truthy(v: &Value) -> Option<bool> {
    match v {
        Value::Null => None,
        Value::Bool(b) => Some(*b),
        Value::Number(n) => Some(n.as_f64().is_some_and(|f| f != 0.0)),
        Value::String(s) => Some(matches!(s.as_str(), "1" | "true" | "yes")),
        _ => Some(true),
    }
}

/// A run/ask id given as a number, a numeric string, or an object with `id`.
pub fn opt_id<'de, D>(d: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(id_of(&Value::deserialize(d)?))
}

pub fn id_of(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().trim_start_matches('#').parse().ok(),
        Value::Object(o) => o.get("id").and_then(id_of),
        _ => None,
    }
}

/// A number, or a numeric string; anything else is `None`.
pub fn opt_num<'de, D>(d: D) -> Result<Option<f64>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(num_of(&Value::deserialize(d)?))
}

pub fn num_of(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// A time series as `[[epoch seconds, value], ...]`; pairs that aren't two
/// numbers are dropped.
pub fn points<'de, D>(d: D) -> Result<Vec<(f64, f64)>, D::Error>
where
    D: Deserializer<'de>,
{
    let Value::Array(list) = Value::deserialize(d)? else {
        return Ok(Vec::new());
    };
    Ok(list
        .iter()
        .filter_map(|p| match p.as_array()?.as_slice() {
            [t, v] => Some((num_of(t)?, num_of(v)?)),
            _ => None,
        })
        .collect())
}

/// A string; numbers/bools are stringified, objects/arrays become their JSON
/// text, `null` stays `None`.
pub fn opt_string<'de, D>(d: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        Value::String(s) => Some(s),
        other => Some(other.to_string()),
    })
}

/// A JSON object kept in server order as `Vec<(key, T)>` (a `BTreeMap` would
/// sort it, and the server's order is meaningful, e.g. the default harness
/// first). `null` becomes empty. Values are read straight from the input (no
/// `serde_json::Value` detour, which would sort nested objects), so use it
/// with lenient `T`s.
pub mod ordered_map {
    use std::fmt;
    use std::marker::PhantomData;

    use serde::de::{DeserializeOwned, MapAccess, Visitor};
    use serde::ser::SerializeMap;
    use serde::{Deserializer, Serialize, Serializer};

    pub fn serialize<S, T>(v: &[(String, T)], s: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        T: Serialize,
    {
        let mut m = s.serialize_map(Some(v.len()))?;
        for (k, x) in v {
            m.serialize_entry(k, x)?;
        }
        m.end()
    }

    pub fn deserialize<'de, D, T>(d: D) -> Result<Vec<(String, T)>, D::Error>
    where
        D: Deserializer<'de>,
        T: DeserializeOwned,
    {
        struct V<T>(PhantomData<T>);
        impl<'de, T: DeserializeOwned> Visitor<'de> for V<T> {
            type Value = Vec<(String, T)>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object or null")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(Vec::new())
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(Vec::new())
            }
            fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
                d.deserialize_map(self)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::with_capacity(map.size_hint().unwrap_or(0));
                while let Some(entry) = map.next_entry::<String, T>()? {
                    out.push(entry);
                }
                Ok(out)
            }
        }
        d.deserialize_option(V(PhantomData))
    }
}

/// Generates a string-backed enum that keeps unknown values in `Other(String)`
/// (so new server states never break parsing) and (de)serializes as the bare
/// string. `Default` is `Other("")`, meaning "missing".
macro_rules! string_enum {
    ($(#[$meta:meta])* pub enum $name:ident { $($(#[$vmeta:meta])* $var:ident = $s:literal),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $var,)*
            /// A value this client does not know (or `""` when missing).
            Other(String),
        }

        impl $name {
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$var => $s,)*
                    Self::Other(s) => s,
                }
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::Other(String::new())
            }
        }

        impl From<&str> for $name {
            fn from(s: &str) -> Self {
                match s {
                    $($s => Self::$var,)*
                    other => Self::Other(other.to_owned()),
                }
            }
        }

        impl From<String> for $name {
            fn from(s: String) -> Self {
                match s.as_str() {
                    $($s => Self::$var,)*
                    _ => Self::Other(s),
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                Ok(match <serde_json::Value as serde::Deserialize>::deserialize(d)? {
                    serde_json::Value::String(s) => Self::from(s),
                    serde_json::Value::Null => Self::default(),
                    other => Self::Other(other.to_string()),
                })
            }
        }
    };
}
pub(crate) use string_enum;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn timestamps() {
        let iso = parse_ts(&json!("2026-11-28T08:30:36.035Z")).unwrap();
        assert_eq!(iso.timestamp_millis(), 1_795_854_636_035);
        let sqlite = parse_ts(&json!("2026-11-28 08:30:36")).unwrap();
        assert_eq!(sqlite.timestamp(), 1_795_854_636);
        assert_eq!(parse_ts(&json!(1_795_854_636_035_i64)), Some(iso));
        assert_eq!(parse_ts(&json!("yesterday")), None);
        assert_eq!(parse_ts(&Value::Null), None);
    }

    #[test]
    fn ids_and_flags() {
        assert_eq!(id_of(&json!(7)), Some(7));
        assert_eq!(id_of(&json!("#7")), Some(7));
        assert_eq!(id_of(&json!({"id": 7, "status": "running"})), Some(7));
        assert_eq!(id_of(&json!(null)), None);
        assert_eq!(truthy(&json!(1)), Some(true));
        assert_eq!(truthy(&json!(0)), Some(false));
        assert_eq!(truthy(&json!(null)), None);
    }
}
