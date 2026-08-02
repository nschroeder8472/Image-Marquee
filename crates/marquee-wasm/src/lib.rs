//! The WASM driver: the Phase 1 renderer, wrapped for a browser worker.
//!
//! §2.2 renders on the client, so this crate is the whole server-side of the
//! editor's rendering — there is no other. It composes `marquee-scene` and
//! `marquee-render` exactly as the CLI does and adds no logic either lacks
//! (§4.1): the same resolve, the same layout, the same rasterizer, the same
//! encoder. Anything the browser could do differently — image decode, font
//! resolution, float width — stays inside the crates, which is what makes
//! constraint #2's byte-identical output possible at all.
//!
//! The split here is by testability rather than by concept: [`session`] holds
//! every decision and is plain Rust, [`shim`] and [`surfaces`] are the parts
//! that genuinely need a browser and are as small as that allows.

pub mod protocol;
pub mod registry;
pub mod session;

#[cfg(target_arch = "wasm32")]
mod shim;
#[cfg(target_arch = "wasm32")]
mod surfaces;

#[cfg(target_arch = "wasm32")]
pub use shim::MarqueeSession;

pub use session::MarqueeCore;
