//! The `marquee` binary — the presentation layer, and the trust boundary.
//!
//! Composes the native port implementations, calls the pipeline, and turns
//! diagnostics into exit codes. Holds no logic the WASM driver lacks (§4.1).
//!
//! Layer 4 of the implementation plan. Not yet written.

fn main() {
    eprintln!("marquee: not implemented yet — see .lattice/context/image-marquee.md");
    std::process::exit(70);
}
