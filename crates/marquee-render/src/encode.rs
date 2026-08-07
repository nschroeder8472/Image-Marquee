//! Compliant PNG output (§5.5).
//!
//! The store's rules are not advisory (constraint #14), so they are enforced
//! where the bytes are made rather than checked afterwards: alpha is flattened
//! onto a stated backdrop, the colour type is RGB with no alpha channel at all,
//! the depth is 8-bit, the image is non-interlaced, and an `sRGB` chunk says so.
//!
//! `Pixmap::encode_png` is deliberately not used. It writes RGBA — the one
//! thing App Store Connect rejects — and states nothing about colour.

use marquee_scene::{
    BitDepth, ComplianceProfile, Diagnostic, DiagnosticCode, FlattenPolicy, JsonPointer, Outcome,
    Rgb, SizePx,
};
use tiny_skia::Pixmap;

/// Encodes a rendered frame, or explains why it cannot be submitted.
///
/// A dimension mismatch is an error with no output: an off-size screenshot is
/// rejected by the store, so producing the file anyway would only move the
/// failure to a place with less context.
pub fn png(pixmap: &Pixmap, profile: &ComplianceProfile) -> Outcome<Vec<u8>> {
    let size = SizePx { w: pixmap.width(), h: pixmap.height() };
    if size != profile.expect {
        return Outcome::failed(vec![
            Diagnostic::error(
                rootless(),
                DiagnosticCode::DimensionMismatch { expected: profile.expect, got: size },
                format!(
                    "the frame rendered {}×{}, but this device class requires {}×{}",
                    size.w, size.h, profile.expect.w, profile.expect.h
                ),
            )
            .with_hint("render at 1× — a preview scale cannot be submitted"),
        ]);
    }

    let FlattenPolicy::Onto(backdrop) = profile.flatten;
    let BitDepth::Eight = profile.bit_depth;

    // Output is always non-interlaced, which is what §5.5 requires; a profile
    // asking for the opposite is honoured in the only direction that keeps the
    // file submittable, and says so rather than quietly disagreeing.
    let mut notes = Vec::new();
    if profile.interlace {
        notes.push(
            Diagnostic::warning(
                rootless(),
                DiagnosticCode::UnsupportedFeature { feature: "interlaced PNG".into() },
                "this build writes non-interlaced PNGs only",
            )
            .with_hint("§5.5 requires non-interlaced output, so the profile is the odd one out"),
        );
    }

    match write(pixmap, backdrop) {
        Ok(bytes) => Outcome::with(bytes, notes),
        Err(error) => {
            notes.push(Diagnostic::error(
                rootless(),
                DiagnosticCode::InvalidValue,
                format!("the frame could not be encoded: {error}"),
            ));
            Outcome::failed(notes)
        }
    }
}

/// RFC 4648 base64, standard alphabet with padding.
///
/// Twenty lines against a dependency in a workspace that pins every crate
/// exactly — and the algorithm is published, which a crate's implementation is
/// not. The same trade this workspace made for its PRNG.
///
/// Here rather than in a driver because two of them need it: §9.2's MCP tools
/// return preview PNGs as text, and [`crate::contact`] embeds thumbnails as
/// data URIs. A second copy is the drift a private helper always eventually
/// causes.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let triple = chunk.iter().enumerate().fold(0u32, |acc, (index, byte)| {
            acc | (*byte as u32) << (16 - 8 * index)
        });
        for slot in 0..4 {
            if slot <= chunk.len() {
                let index = (triple >> (18 - 6 * slot)) & 0x3F;
                encoded.push(ALPHABET[index as usize] as char);
            } else {
                encoded.push('=');
            }
        }
    }
    encoded
}

fn write(pixmap: &Pixmap, backdrop: Rgb) -> Result<Vec<u8>, png::EncodingError> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, pixmap.width(), pixmap.height());
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    // Perceptual is what a screenshot is: the store shows it, nothing measures
    // it. Stated explicitly so the file does not depend on a decoder's guess.
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);

    encoder.write_header()?.write_image_data(&flattened(pixmap, backdrop))?;
    Ok(bytes)
}

/// Premultiplied RGBA to straight RGB over `backdrop`.
///
/// Composite-then-drop rather than drop-the-channel: a half-transparent
/// caption shadow would otherwise arrive at full strength, which is a visible
/// difference and not one the author asked for.
fn flattened(pixmap: &Pixmap, backdrop: Rgb) -> Vec<u8> {
    let under = [backdrop.r, backdrop.g, backdrop.b];
    let mut rows = Vec::with_capacity(pixmap.width() as usize * pixmap.height() as usize * 3);

    for pixel in pixmap.pixels() {
        // The pixmap is premultiplied, so the source term is already scaled by
        // its own alpha and only the backdrop needs weighting.
        let alpha = u32::from(pixel.alpha());
        let over = [pixel.red(), pixel.green(), pixel.blue()];
        for (source, backdrop) in over.into_iter().zip(under) {
            let composed = u32::from(source) * 255 + u32::from(backdrop) * (255 - alpha);
            rows.push(((composed + 127) / 255) as u8);
        }
    }

    rows
}

fn rootless() -> JsonPointer {
    JsonPointer::new(JsonPointer::ROOT).expect("the root pointer is always valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::Color;

    fn pixmap(width: u32, height: u32, color: Color) -> Pixmap {
        let mut pixmap = Pixmap::new(width, height).expect("allocates");
        pixmap.fill(color);
        pixmap
    }

    /// Checked against RFC 4648's own test vectors, including both padding
    /// lengths — the two cases a hand-rolled encoder gets wrong.
    #[test]
    fn base64_matches_the_rfc_4648_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    /// High bytes are what a PNG is made of, and a sign error here would only
    /// show up as an image a client cannot decode.
    #[test]
    fn base64_survives_bytes_with_the_top_bit_set() {
        assert_eq!(base64(&[0xFF, 0xFE, 0xFD]), "//79");
        assert_eq!(base64(&[0x89, b'P', b'N', b'G']), "iVBORw==");
    }

    fn profile(width: u32, height: u32) -> ComplianceProfile {
        ComplianceProfile::for_size(SizePx { w: width, h: height })
    }

    fn decoded(bytes: &[u8]) -> (png::OutputInfo, Vec<u8>) {
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = decoder.read_info().expect("the encoder produced a readable PNG");
        let mut pixels = vec![0; reader.output_buffer_size().expect("bounded")];
        let info = reader.next_frame(&mut pixels).expect("one frame");
        pixels.truncate(info.buffer_size());
        (info, pixels)
    }

    #[test]
    fn an_encoded_frame_carries_no_alpha_channel() {
        let opaque = pixmap(4, 4, Color::from_rgba8(10, 20, 30, 255));

        let bytes = png(&opaque, &profile(4, 4)).output.expect("encodes");

        let (info, _) = decoded(&bytes);
        assert_eq!(info.color_type, png::ColorType::Rgb, "App Store Connect rejects transparency");
    }

    #[test]
    fn an_encoded_frame_is_eight_bit_and_not_interlaced() {
        let bytes = png(&pixmap(4, 4, Color::BLACK), &profile(4, 4)).output.expect("encodes");

        let (info, _) = decoded(&bytes);
        assert_eq!(info.bit_depth, png::BitDepth::Eight);
        assert_eq!(info.line_size, 4 * 3, "an interlaced image would not decode as whole rows");
    }

    #[test]
    fn a_transparent_frame_flattens_onto_the_profile_backdrop() {
        let empty = Pixmap::new(2, 2).expect("allocates");

        let bytes = png(&empty, &profile(2, 2)).output.expect("encodes");

        let (_, pixels) = decoded(&bytes);
        assert_eq!(&pixels[0..3], &[255, 255, 255], "the default profile flattens onto white");
    }

    #[test]
    fn a_half_transparent_pixel_is_composited_not_stripped() {
        let half = pixmap(1, 1, Color::from_rgba8(0, 0, 0, 128));

        let bytes = png(&half, &profile(1, 1)).output.expect("encodes");

        let (_, pixels) = decoded(&bytes);
        assert_eq!(pixels[0], 127, "black at half alpha over white is mid-grey");
    }

    #[test]
    fn an_opaque_pixel_survives_flattening_unchanged() {
        let colour = pixmap(1, 1, Color::from_rgba8(200, 40, 40, 255));

        let bytes = png(&colour, &profile(1, 1)).output.expect("encodes");

        let (_, pixels) = decoded(&bytes);
        assert_eq!(&pixels[0..3], &[200, 40, 40]);
    }

    #[test]
    fn a_frame_of_the_wrong_size_is_refused_rather_than_written() {
        let preview = pixmap(2, 2, Color::BLACK);

        let outcome = png(&preview, &profile(8, 8));

        assert!(outcome.output.is_none(), "an off-size screenshot cannot be submitted");
        assert!(matches!(
            outcome.diagnostics[0].code,
            DiagnosticCode::DimensionMismatch { .. }
        ));
    }

    #[test]
    fn the_same_pixmap_encodes_to_the_same_bytes_every_time() {
        let frame = pixmap(16, 16, Color::from_rgba8(90, 120, 200, 200));

        let once = png(&frame, &profile(16, 16)).output.expect("encodes");
        let again = png(&frame, &profile(16, 16)).output.expect("encodes");

        assert_eq!(once, again, "constraint #3 ends here");
    }

    #[test]
    fn an_encoded_frame_declares_srgb() {
        let bytes = png(&pixmap(2, 2, Color::BLACK), &profile(2, 2)).output.expect("encodes");

        let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
        let reader = decoder.read_info().expect("readable");

        assert!(reader.info().srgb.is_some(), "§5.5 requires sRGB output, stated");
    }
}
