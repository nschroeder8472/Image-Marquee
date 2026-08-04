//! The checked-in catalogue of fetchable font subsets (§13.3).
//!
//! Compiled in, like `devices.json`: adding a subset is a data edit, and the
//! list has to be available before anything is fetched, so it cannot itself be
//! fetched.
//!
//! Every entry pins a URL **and** the hash of what should be there. The hash is
//! what makes §2.7 survive an upstream that re-cuts a release: the same subset
//! name always installs the same bytes, or it installs nothing and says why.

use serde::Deserialize;

const BUNDLED_INDEX: &str = include_str!("../../fonts/subsets.json");

/// One fetchable face.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Subset {
    /// What `marquee fonts add` is given, e.g. `noto-sans-jp`.
    pub name: String,
    /// What it is called once it lands in the project's `fonts/`.
    pub file: String,
    /// What it covers, for `marquee fonts add` with no argument.
    pub covers: String,
    /// HTTPS, and pinned to a commit or tag rather than a moving branch.
    pub url: String,
    /// `blake3` of the bytes, checked before anything is written.
    pub blake3: String,
    /// The size those bytes should be. Bounds the read before it is made, so a
    /// hostile or broken endpoint cannot stream until memory runs out.
    pub bytes: u64,
}

/// The subsets this build knows how to fetch.
#[derive(Clone, Debug)]
pub struct SubsetIndex {
    subsets: Vec<Subset>,
}

impl SubsetIndex {
    /// The compiled-in catalogue.
    ///
    /// Parsed rather than trusted: a malformed index is a build-time mistake,
    /// and the test below is what turns it into a failing build rather than a
    /// panic in front of a user.
    pub fn bundled() -> Self {
        Self {
            subsets: serde_json::from_str(BUNDLED_INDEX)
                .expect("the compiled-in subset index must parse — see the test in this module"),
        }
    }

    pub fn get(&self, name: &str) -> Option<&Subset> {
        self.subsets.iter().find(|subset| subset.name == name)
    }

    /// Every subset, in the order the index lists them.
    pub fn all(&self) -> &[Subset] {
        &self.subsets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_index_parses() {
        assert!(!SubsetIndex::bundled().all().is_empty(), "an empty index helps nobody");
    }

    #[test]
    fn section_6_4_names_a_subset_this_index_can_supply() {
        // §6.4's example error ends with `→ marquee fonts add noto-sans-jp`.
        // That line is the whole point of §13.3 being answered, so the name it
        // prints has to exist.
        assert!(SubsetIndex::bundled().get("noto-sans-jp").is_some());
    }

    #[test]
    fn every_subset_is_pinned_and_hashed() {
        for subset in SubsetIndex::bundled().all() {
            assert!(
                subset.url.starts_with("https://"),
                "{} is not fetched over HTTPS",
                subset.name
            );
            assert!(
                !subset.url.contains("/main/") && !subset.url.contains("/master/"),
                "{} points at a moving branch — pin a commit or a tag",
                subset.name
            );
            assert_eq!(subset.blake3.len(), 64, "{} has no usable hash", subset.name);
            assert!(subset.bytes > 0, "{} declares no size to bound the read", subset.name);
        }
    }

    #[test]
    fn subset_names_are_unique() {
        let index = SubsetIndex::bundled();
        let mut names: Vec<&str> = index.all().iter().map(|subset| subset.name.as_str()).collect();
        names.sort_unstable();
        let count = names.len();
        names.dedup();

        assert_eq!(names.len(), count, "two subsets share a name; `get` would reach only one");
    }
}
