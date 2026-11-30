use std::fmt;

use serde::de::{Error, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// How well a card was recalled, as the `1` through `4` keys of the review screen.
///
/// The numeric value is what the log stores: `1` Again, `2` Hard, `3` Good, `4` Easy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rating {
    Again,
    Hard,
    Good,
    Easy,
}

impl Rating {
    /// The rating for a stored value, or `None` outside `1` through `4`.
    pub fn from_level(level: u8) -> Option<Self> {
        match level {
            1 => Some(Self::Again),
            2 => Some(Self::Hard),
            3 => Some(Self::Good),
            4 => Some(Self::Easy),
            _ => None,
        }
    }

    /// The stored value, `1` through `4`.
    pub fn level(self) -> u8 {
        match self {
            Self::Again => 1,
            Self::Hard => 2,
            Self::Good => 3,
            Self::Easy => 4,
        }
    }
}

impl From<Rating> for u8 {
    fn from(rating: Rating) -> Self {
        rating.level()
    }
}

/// Hand-written so a stored value outside `1` through `4` is a parse error instead of a silent
/// remap, and so the log keeps plain numbers rather than enum names.
impl Serialize for Rating {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.level())
    }
}

impl<'de> Deserialize<'de> for Rating {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LevelVisitor;

        impl Visitor<'_> for LevelVisitor {
            type Value = Rating;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a rating from 1 to 4")
            }

            fn visit_u64<E: Error>(self, value: u64) -> Result<Self::Value, E> {
                match u8::try_from(value).ok().and_then(Rating::from_level) {
                    Some(rating) => Ok(rating),
                    None => Err(E::invalid_value(
                        serde::de::Unexpected::Unsigned(value),
                        &self,
                    )),
                }
            }

            fn visit_i64<E: Error>(self, value: i64) -> Result<Self::Value, E> {
                match u8::try_from(value).ok().and_then(Rating::from_level) {
                    Some(rating) => Ok(rating),
                    None => Err(E::invalid_value(
                        serde::de::Unexpected::Signed(value),
                        &self,
                    )),
                }
            }
        }

        deserializer.deserialize_u8(LevelVisitor)
    }
}
