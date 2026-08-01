//! The face the font and layout tests measure against.
//!
//! A real font file rather than a synthetic one: coverage, shaping and metrics
//! are exactly the places where a hand-built fixture would agree with the code
//! and disagree with reality. This is the same face §6.3 bundles as the Latin
//! sans, so the tests measure what ships.

use std::sync::{Arc, OnceLock};

/// The family name inside the file. Asserted by a test, so a font swap that
/// changed it cannot pass unnoticed.
pub const SANS_FAMILY: &str = "Noto Sans";

/// Shared rather than re-read: 550 KB per test adds up across a suite.
pub fn sans() -> Arc<[u8]> {
    static BYTES: OnceLock<Arc<[u8]>> = OnceLock::new();
    Arc::clone(BYTES.get_or_init(|| Arc::from(&include_bytes!("../fonts/NotoSans-Regular.ttf")[..])))
}
