//! The document port: where a scene comes from and where it goes back to.
//!
//! Declared in the domain because the document is the domain's own concern —
//! the native driver backs it with the filesystem and the WASM driver backs it
//! with host callbacks, and neither shape is visible from here.
//!
//! Deliberately *not* the port that writes rendered output. Loading a document
//! and writing export artifacts have different lifetimes and different
//! implementors — the WASM driver implements this one and not `OutputSink`.

use crate::diagnostics::Outcome;
use crate::parse::RawScene;
use crate::resolve::StringTable;
use crate::values::{LocaleId, ScenePath};

pub trait SceneStore {
    /// Raw bytes, not a parsed `Scene` — parsing is the domain's job, and a
    /// store that parsed would need its own copy of the unknown-key collector.
    fn load(&self, path: &ScenePath) -> Outcome<Vec<u8>>;

    /// Saves the untyped form, because that is what survives a round trip.
    /// Serializing the typed `Scene` would drop any unknown key the document
    /// carried in, and constraint #13 says those warn rather than disappear.
    fn save(&self, path: &ScenePath, raw: &RawScene) -> Outcome<()>;

    /// `strings/{locale}.json` (§11). Separate from `load` because one scene is
    /// resolved against N locales in a single export run.
    fn read_strings(&self, locale: &LocaleId) -> Outcome<StringTable>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::values::StringKey;

    /// Stands in for a driver. Its only job here is to prove the port is usable
    /// through a trait object — the drivers are chosen at runtime by target, so
    /// a port that only worked as a generic bound would not serve them.
    struct InMemoryStore {
        document: Vec<u8>,
    }

    impl SceneStore for InMemoryStore {
        fn load(&self, _path: &ScenePath) -> Outcome<Vec<u8>> {
            Outcome::ok(self.document.clone())
        }

        fn save(&self, _path: &ScenePath, _raw: &RawScene) -> Outcome<()> {
            Outcome::ok(())
        }

        fn read_strings(&self, _locale: &LocaleId) -> Outcome<StringTable> {
            Outcome::ok(
                [(StringKey::new("caption.1").unwrap(), "Write anywhere".to_owned())]
                    .into_iter()
                    .collect(),
            )
        }
    }

    #[test]
    fn a_store_is_usable_behind_a_trait_object() {
        let store: Box<dyn SceneStore> = Box::new(InMemoryStore { document: b"{}".to_vec() });

        let loaded = store.load(&ScenePath::new("scene.json").unwrap());

        assert_eq!(loaded.output, Some(b"{}".to_vec()));
    }
}
