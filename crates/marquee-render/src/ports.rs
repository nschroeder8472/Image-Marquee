//! What the renderer needs from whoever is hosting it.
//!
//! Declared by the application layer and implemented by the drivers: the native
//! CLI reads the filesystem, the WASM driver serves bytes the browser uploaded.
//! Nothing here knows which.
//!
//! Two rules the blueprint fixed and that these signatures encode:
//!
//! * Hosts hand over **encoded** bytes, never decoded bitmaps. A host-side
//!   decode would let the browser's decoder and `image`'s decoder disagree, and
//!   byte-identical output across targets (constraint #3) would be gone.
//! * Font *provisioning* — fetching subsets, `marquee fonts add` — is not on
//!   this port. It stays in the drivers, so however §13.3 is answered it changes
//!   one implementation and no contract.

use std::sync::Arc;

use marquee_scene::{AssetRef, DeviceId, FamilyName, LocaleId, Outcome};

use crate::fonts::{FontFaceInfo, FontSet};

/// Encoded file bytes for an asset, addressed as the document addresses it.
pub trait AssetSource {
    fn bytes(&self, asset: &AssetRef) -> Outcome<Arc<[u8]>>;
}

pub trait FontProvider {
    fn load(&self, request: &FontRequest) -> Outcome<FontSet>;

    /// Backs `marquee fonts list`. Returns what this host can supply, which is
    /// bundled faces plus `/data/fonts` — never the system's (constraint #4).
    fn available(&self) -> Vec<FontFaceInfo>;
}

/// The families a scene asks for, in the order the fallback walk must honour.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontRequest {
    /// Every family named anywhere in the document.
    pub families: Vec<FamilyName>,
    /// `theme.fallbacks`, honoured as given. Never re-sorted, never
    /// `fontdb`-iterated (§6.3).
    pub fallbacks: Vec<FamilyName>,
    /// The face colour clusters fall back to. Optional because a Latin-only
    /// project need not carry ~10 MB of emoji.
    pub emoji: Option<FamilyName>,
}

/// Where a rendered frame goes.
///
/// Separate from `SceneStore` because the two have different implementors: the
/// WASM driver loads and saves documents but hands finished PNGs to the browser
/// rather than writing them anywhere.
pub trait OutputSink {
    fn write(&self, target: &OutputTarget, bytes: &[u8]) -> Outcome<()>;
}

/// Identifies one exported image. The sink owns the naming scheme, because
/// fastlane's directory layout is a filesystem convention rather than a
/// rendering one.
#[derive(Clone, Debug, PartialEq)]
pub struct OutputTarget {
    pub locale: LocaleId,
    pub device: DeviceId,
    pub index: usize,
    pub slug: String,
}
