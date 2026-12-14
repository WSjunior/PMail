//! A set of UIDs kept as sorted ranges and written as IMAP writes a sequence set (`1:5,7,9:12`), so a sync state
//! that knows tens of thousands of messages stays a short string.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Sorted, disjoint, non-adjacent inclusive ranges.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Uids(Vec<(u32, u32)>);

impl Uids {
    /// The set a sequence set writes; none when it is not one.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        if text.is_empty() {
            return Some(Self::default());
        }
        let mut uids = Vec::new();
        for part in text.split(',') {
            let (first, last) = part.split_once(':').unwrap_or((part, part));
            let (first, last): (u32, u32) = (first.parse().ok()?, last.parse().ok()?);
            if first > last {
                return None;
            }
            uids.push((first, last));
        }
        Some(Self::from_ranges(uids))
    }

    fn from_ranges(mut ranges: Vec<(u32, u32)>) -> Self {
        ranges.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
        for (first, last) in ranges {
            match merged.last_mut() {
                Some(prev) if first <= prev.1.saturating_add(1) => prev.1 = prev.1.max(last),
                _ => merged.push((first, last)),
            }
        }
        Self(merged)
    }

    pub(crate) fn contains(&self, uid: u32) -> bool {
        self.0
            .binary_search_by(|&(first, last)| {
                if last < uid {
                    std::cmp::Ordering::Less
                } else if first > uid {
                    std::cmp::Ordering::Greater
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
    }

    /// Every UID, in ascending order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.0.iter().flat_map(|&(first, last)| first..=last)
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.iter().map(|&(first, last)| (last - first) as usize + 1).sum()
    }

    pub(crate) fn min(&self) -> Option<u32> {
        self.0.first().map(|r| r.0)
    }

    pub(crate) fn max(&self) -> Option<u32> {
        self.0.last().map(|r| r.1)
    }

    /// The UIDs also in `other`.
    pub(crate) fn keep(&self, other: &Self) -> Self {
        self.iter().filter(|&uid| other.contains(uid)).collect()
    }

    /// Adds or takes out one UID.
    pub(crate) fn set(&mut self, uid: u32, present: bool) {
        if self.contains(uid) == present {
            return;
        }
        *self = if present {
            self.iter().chain([uid]).collect()
        } else {
            self.iter().filter(|&u| u != uid).collect()
        };
    }

    /// Adds many UIDs at once.
    pub(crate) fn extend(&mut self, uids: impl IntoIterator<Item = u32>) {
        let mut ranges = std::mem::take(&mut self.0);
        ranges.extend(uids.into_iter().map(|uid| (uid, uid)));
        *self = Self::from_ranges(ranges);
    }
}

impl FromIterator<u32> for Uids {
    fn from_iter<I: IntoIterator<Item = u32>>(iter: I) -> Self {
        Self::from_ranges(iter.into_iter().map(|uid| (uid, uid)).collect())
    }
}

impl fmt::Display for Uids {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, &(first, last)) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(",")?;
            }
            if first == last {
                write!(f, "{first}")?;
            } else {
                write!(f, "{first}:{last}")?;
            }
        }
        Ok(())
    }
}

impl Serialize for Uids {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Uids {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::custom(format!("not a UID set: {text}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbouring_uids_are_written_as_one_range() {
        let uids: Uids = [9, 1, 2, 3, 7, 10, 11, 12].into_iter().collect();

        assert_eq!(uids.to_string(), "1:3,7,9:12");
        assert_eq!(uids.len(), 8);
        assert_eq!((uids.min(), uids.max()), (Some(1), Some(12)));
    }

    #[test]
    fn a_written_set_reads_back_the_same() {
        let uids = Uids::parse("4:6,20,31:33").unwrap();

        assert_eq!(uids.iter().collect::<Vec<_>>(), [4, 5, 6, 20, 31, 32, 33]);
        assert!(uids.contains(32) && !uids.contains(7));
        assert_eq!(Uids::parse("").unwrap(), Uids::default());
        assert_eq!(Uids::parse("5:2"), None);
        assert_eq!(Uids::parse("a"), None);
    }

    #[test]
    fn a_uid_taken_out_of_a_range_splits_it() {
        let mut uids = Uids::parse("1:5").unwrap();

        uids.set(3, false);
        uids.set(9, true);

        assert_eq!(uids.to_string(), "1:2,4:5,9");
    }

    #[test]
    fn keeping_what_another_set_has_drops_the_rest() {
        let known = Uids::parse("1:10").unwrap();
        let there = Uids::parse("2,4:6,30").unwrap();

        assert_eq!(known.keep(&there).to_string(), "2,4:6");
    }
}
