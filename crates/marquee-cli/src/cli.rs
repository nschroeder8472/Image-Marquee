//! The command surface (§4.1).
//!
//! Deliberately few verbs, each taking a whole `scene.json` and doing something
//! whole to it. §4.1 rules out granular mutation verbs by name: `marquee
//! set-caption --frame 2` is the beginning of a second, worse editor, and the
//! JSON is already the API.
//!
//! `mcp` landed in Phase 6 and completes §4.1's table; it is the one verb whose
//! stdout is a protocol rather than a report.

use std::net::IpAddr;
use std::path::PathBuf;
use std::str::FromStr;

use clap::{Args, Parser, Subcommand};

/// Every device the catalog knows, spelled the way §4.1's examples spell it.
pub const ALL_DEVICES: &str = "all";

#[derive(Parser, Debug)]
#[command(name = "marquee", version, about = "Local-first App Store screenshot generator")]
pub struct Cli {
    /// The project directory. Defaults to the working directory (§10).
    #[arg(long, short = 'C', global = true)]
    pub project: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Render a scene to out/ (§5.1).
    Render(RenderArgs),
    /// Check a scene without rendering it. Exits non-zero on any error (§5.5).
    Validate(ValidateArgs),
    /// Serve the project to the editor in a browser (§4.2).
    Serve(ServeArgs),
    /// Scaffold a project directory (§10).
    Init(InitArgs),
    /// List the device classes this build knows.
    Devices,
    /// Serve this project to an MCP client over stdin/stdout (§9.2).
    ///
    /// stdout carries JSON-RPC and nothing else — everything this process has
    /// to say goes to stderr.
    Mcp,
    /// Inspect the fonts a project can render with (§6.3).
    Fonts {
        #[command(subcommand)]
        command: FontsCommand,
    },
}

#[derive(Args, Debug)]
pub struct RenderArgs {
    /// The scene document, relative to the project directory.
    #[arg(default_value = "scene.json")]
    pub scene: String,

    /// Device ids to render, or `all`. Defaults to the document's own list.
    #[arg(long, value_delimiter = ',')]
    pub devices: Vec<String>,

    /// Locales to render. Defaults to the document's own list.
    #[arg(long, value_delimiter = ',')]
    pub locales: Vec<String>,

    /// Frames to render, e.g. `2`, `1-3`, `1,4-5`. Defaults to all of them.
    #[arg(long)]
    pub frames: Option<FrameRange>,

    /// Render at quarter scale for a fast look. Not submittable (§5.5).
    #[arg(long)]
    pub preview: bool,

    /// Skip the review page a run otherwise writes to `out/contact-sheet.html`.
    #[arg(long)]
    pub no_contact_sheet: bool,
}

#[derive(Args, Debug)]
pub struct ValidateArgs {
    #[arg(default_value = "scene.json")]
    pub scene: String,
}

#[derive(Args, Debug)]
pub struct ServeArgs {
    /// The scene document, relative to the project directory.
    #[arg(default_value = "scene.json")]
    pub scene: String,

    /// Port to listen on.
    #[arg(long, default_value_t = 8787)]
    pub port: u16,

    /// Address to bind. Defaults to loopback.
    ///
    /// `/api/*` is an unauthenticated read *and write* filesystem API over the
    /// project directory, so exposing it to a network is a deliberate act with
    /// a printed warning — never a default.
    #[arg(long, default_value = "127.0.0.1")]
    pub host: IpAddr,
}

#[derive(Args, Debug)]
pub struct InitArgs {
    /// Where to scaffold. Defaults to the project directory.
    pub directory: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
pub enum FontsCommand {
    /// What this project can render with — bundled plus its own fonts/.
    List,
    /// Explain how to install a Noto subset (§13.3 is unresolved).
    Add {
        /// The subset, e.g. `noto-sans-jp`.
        subset: String,
    },
    /// Report characters no loaded font covers (§6.4).
    Coverage {
        #[arg(default_value = "scene.json")]
        scene: String,
    },
}

/// Which frames of the sheet to render.
///
/// One-based on the command line, because that is how a store numbers
/// screenshots and how the exported file names read; zero-based everywhere
/// inside, because that is what indexes a `Vec`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameRange(Vec<usize>);

impl FrameRange {
    /// Whether frame `index` — zero-based — was asked for.
    pub fn wants(&self, index: usize) -> bool {
        self.0.contains(&index)
    }
}

impl FromStr for FrameRange {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let mut wanted = Vec::new();

        for part in raw.split(',').map(str::trim).filter(|part| !part.is_empty()) {
            let (from, to) = match part.split_once('-') {
                Some((from, to)) => (number(from)?, number(to)?),
                None => {
                    let single = number(part)?;
                    (single, single)
                }
            };
            if from > to {
                return Err(format!("'{part}' counts backwards"));
            }
            wanted.extend(from - 1..to);
        }

        if wanted.is_empty() {
            return Err("names no frames".to_owned());
        }
        wanted.sort_unstable();
        wanted.dedup();
        Ok(Self(wanted))
    }
}

fn number(raw: &str) -> Result<usize, String> {
    match raw.trim().parse::<usize>() {
        Ok(0) => Err("frames are numbered from 1".to_owned()),
        Ok(value) => Ok(value),
        Err(_) => Err(format!("'{raw}' is not a frame number")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(raw: &str) -> FrameRange {
        raw.parse().expect("a valid range")
    }

    #[test]
    fn a_single_frame_selects_only_itself() {
        let wanted = range("2");

        assert!(wanted.wants(1), "frame 2 on the command line is index 1");
        assert!(!wanted.wants(0) && !wanted.wants(2));
    }

    #[test]
    fn a_span_selects_both_ends_and_everything_between() {
        let wanted = range("1-3");

        assert!((0..3).all(|index| wanted.wants(index)));
        assert!(!wanted.wants(3));
    }

    #[test]
    fn a_list_selects_each_part() {
        let wanted = range("1,4-5");

        assert!(wanted.wants(0) && wanted.wants(3) && wanted.wants(4));
        assert!(!wanted.wants(1) && !wanted.wants(2));
    }

    #[test]
    fn overlapping_parts_select_each_frame_once() {
        assert_eq!(range("1-3,2-4"), range("1-4"));
    }

    #[test]
    fn frame_zero_is_refused_because_frames_are_numbered_from_one() {
        let refused = "0".parse::<FrameRange>();

        assert!(refused.is_err_and(|reason| reason.contains("numbered from 1")));
    }

    #[test]
    fn a_backwards_span_is_refused() {
        assert!("5-2".parse::<FrameRange>().is_err());
    }

    #[test]
    fn something_that_is_not_a_number_is_refused() {
        assert!("first".parse::<FrameRange>().is_err());
    }

    #[test]
    fn an_empty_range_is_refused_rather_than_meaning_everything() {
        assert!("".parse::<FrameRange>().is_err(), "silence must not become a selection");
    }

    #[test]
    fn the_command_surface_parses_the_documented_invocation() {
        let cli = Cli::try_parse_from(["marquee", "render", "scene.json", "--devices", "all"])
            .expect("§4.1's own example");

        let Command::Render(args) = cli.command else {
            panic!("expected the render verb");
        };
        assert_eq!(args.devices, vec![ALL_DEVICES]);
    }

    #[test]
    fn render_defaults_to_the_conventional_document_name() {
        let cli = Cli::try_parse_from(["marquee", "render"]).expect("parses");

        let Command::Render(args) = cli.command else {
            panic!("expected the render verb");
        };
        assert_eq!(args.scene, "scene.json");
    }

    /// Replaces `the_phase_six_verbs_are_absent_rather_than_stubbed`, which
    /// asserted the opposite and was true only while §9.2 was unbuilt. A test
    /// written to pin a gap has to be replaced by the change that closes it,
    /// not left to pass for a reason that no longer exists.
    #[test]
    fn the_mcp_verb_takes_no_arguments_of_its_own() {
        let cli = Cli::try_parse_from(["marquee", "mcp"]).expect("parses");

        assert!(matches!(cli.command, Command::Mcp));
        // The project comes from `-C`, like every other verb — an MCP client
        // launches this as a subprocess and has one place to say where.
        let elsewhere = Cli::try_parse_from(["marquee", "-C", "/tmp/x", "mcp"]).expect("parses");
        assert_eq!(elsewhere.project.as_deref(), Some(std::path::Path::new("/tmp/x")));
    }

    /// `/api/*` is an unauthenticated read *and* write API over the project
    /// directory, so reaching the network has to be something the operator
    /// typed.
    #[test]
    fn serve_binds_loopback_unless_a_host_is_named() {
        let cli = Cli::try_parse_from(["marquee", "serve"]).expect("parses");

        let Command::Serve(args) = cli.command else {
            panic!("expected the serve verb");
        };
        assert!(args.host.is_loopback());
        assert_eq!(args.port, 8787);
        assert_eq!(args.scene, "scene.json");
    }
}
