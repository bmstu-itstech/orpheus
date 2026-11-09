//! Stable identifiers. All entities use a UUIDv7 rendered as a string, but any non-empty
//! string read from a project file is accepted (hand-written projects, older tools).

use std::fmt;
use std::marker::PhantomData;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Typed identifier. `T` is a zero-sized marker so that a `CueId` can't be passed where an
/// `AssetId` is expected.
pub struct Id<T> {
    raw: String,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Id<T> {
    /// A fresh time-ordered UUIDv7.
    pub fn new() -> Self {
        Self::from_raw(uuid::Uuid::now_v7().to_string())
    }

    /// Wraps an existing string. Empty strings are allowed here; [`crate::validate`]
    /// reports them as errors.
    pub fn from_raw(raw: impl Into<String>) -> Self {
        Self {
            raw: raw.into(),
            _marker: PhantomData,
        }
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }
}

impl<T> Default for Id<T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<T> Clone for Id<T> {
    fn clone(&self) -> Self {
        Self::from_raw(self.raw.clone())
    }
}
impl<T> PartialEq for Id<T> {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}
impl<T> Eq for Id<T> {}
impl<T> PartialOrd for Id<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl<T> Ord for Id<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.raw.cmp(&other.raw)
    }
}
impl<T> std::hash::Hash for Id<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.raw.hash(state);
    }
}
impl<T> fmt::Debug for Id<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.raw)
    }
}
impl<T> fmt::Display for Id<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}
impl<T> Serialize for Id<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.raw)
    }
}
impl<'de, T> Deserialize<'de> for Id<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(Self::from_raw)
    }
}
impl<T> JsonSchema for Id<T> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Id".into()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        String::json_schema(generator)
    }
}

macro_rules! markers {
    ($($marker:ident => $alias:ident),* $(,)?) => {
        $(
            #[doc = concat!("Marker type for [`", stringify!($alias), "`].")]
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub enum $marker {}
            pub type $alias = Id<$marker>;
        )*
    };
}

markers! {
    ProjectMarker => ProjectId,
    AssetMarker => AssetId,
    BusMarker => BusId,
    PlayerMarker => PlayerId,
    PlaylistMarker => PlaylistId,
    PlaylistItemMarker => PlaylistItemId,
    OutputMarker => OutputId,
    ScreenMarker => ScreenId,
    LayerMarker => LayerId,
    SequenceMarker => SequenceId,
    CueMarker => CueId,
    MappingMarker => MappingId,
    CommandMarker => CommandId,
    JobMarker => JobId,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_ids_are_unique_and_time_ordered() {
        let a = CueId::new();
        let b = CueId::new();
        assert_ne!(a, b);
        assert!(a < b, "UUIDv7 must sort by creation time");
    }

    #[test]
    fn serializes_as_plain_string() {
        let id = AssetId::from_raw("abc");
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"abc\"");
        let back: AssetId = serde_json::from_str("\"abc\"").unwrap();
        assert_eq!(back, id);
    }
}
