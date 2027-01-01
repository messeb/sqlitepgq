//! Name value objects. Each wraps the original spelling and compares ASCII
//! case-insensitively, like SQLite identifiers. `#[serde(transparent)]` keeps
//! the persisted JSON identical to a plain string.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;

macro_rules! name_type {
    ($(#[$m:meta])* $t:ident) => {
        $(#[$m])*
        #[derive(Clone, Default, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $t(String);

        impl $t {
            pub fn new(s: impl Into<String>) -> Self {
                $t(s.into())
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
            pub fn into_string(self) -> String {
                self.0
            }
        }
        impl Deref for $t {
            type Target = str;
            fn deref(&self) -> &str {
                &self.0
            }
        }
        impl AsRef<str> for $t {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
        impl fmt::Display for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl fmt::Debug for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Debug::fmt(&self.0, f)
            }
        }
        impl PartialEq for $t {
            fn eq(&self, o: &Self) -> bool {
                self.0.eq_ignore_ascii_case(&o.0)
            }
        }
        impl Eq for $t {}
        impl PartialEq<str> for $t {
            fn eq(&self, o: &str) -> bool {
                self.0.eq_ignore_ascii_case(o)
            }
        }
        impl PartialEq<&str> for $t {
            fn eq(&self, o: &&str) -> bool {
                self.0.eq_ignore_ascii_case(o)
            }
        }
        impl PartialEq<String> for $t {
            fn eq(&self, o: &String) -> bool {
                self.0.eq_ignore_ascii_case(o)
            }
        }
        impl Hash for $t {
            fn hash<H: Hasher>(&self, h: &mut H) {
                for b in self.0.bytes() {
                    h.write_u8(b.to_ascii_lowercase());
                }
                h.write_u8(0xff);
            }
        }
        impl PartialOrd for $t {
            fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
                Some(self.cmp(o))
            }
        }
        impl Ord for $t {
            fn cmp(&self, o: &Self) -> Ordering {
                self.0.bytes().map(|b| b.to_ascii_lowercase()).cmp(o.0.bytes().map(|b| b.to_ascii_lowercase()))
            }
        }
        impl From<&str> for $t {
            fn from(s: &str) -> Self {
                $t(s.to_string())
            }
        }
        impl From<&String> for $t {
            fn from(s: &String) -> Self {
                $t(s.clone())
            }
        }
        impl From<String> for $t {
            fn from(s: String) -> Self {
                $t(s)
            }
        }
        impl From<$t> for String {
            fn from(n: $t) -> String {
                n.0
            }
        }
    };
}

name_type!(
    /// Name of a property graph; unique per database.
    GraphName
);
name_type!(
    /// Name of an element table inside a graph (alias or base table name).
    ElementName
);
name_type!(
    /// Element label (also used for discriminator sub-labels).
    Label
);
name_type!(
    /// Base table name.
    TableName
);
name_type!(
    /// Attached database schema (`main`, `temp`, or an attached name).
    SchemaName
);
name_type!(
    /// Column of a base table.
    ColumnName
);
name_type!(
    /// Property name as used in queries.
    PropertyName
);

/// Convert a list of strings into name value objects.
pub fn names<T: From<String>>(v: &[String]) -> Vec<T> {
    v.iter().cloned().map(T::from).collect()
}

/// Join names with `sep` (for messages).
pub fn join<I>(v: I, sep: &str) -> String
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    let parts: Vec<I::Item> = v.into_iter().collect();
    parts.iter().map(|x| x.as_ref()).collect::<Vec<_>>().join(sep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn case_insensitive_identity_keeps_spelling() {
        let a = Label::from("Person");
        assert_eq!(a, Label::from("PERSON"));
        assert_eq!(a, "person");
        assert_eq!(a.to_string(), "Person");
        let s: HashSet<Label> = [Label::from("a"), Label::from("A")].into_iter().collect();
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn serde_is_transparent() {
        let g = GraphName::from("social");
        assert_eq!(serde_json::to_string(&g).unwrap(), "\"social\"");
        let back: GraphName = serde_json::from_str("\"Social\"").unwrap();
        assert_eq!(back, g);
        assert_eq!(back.as_str(), "Social");
    }
}
