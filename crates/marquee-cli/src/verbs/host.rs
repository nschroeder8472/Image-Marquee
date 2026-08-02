//! `marquee serve` — hands the project to the editor and stays out of the way.
//!
//! The only verb that does not take a scene and produce something whole from
//! it: it runs until interrupted, and every change it makes to the project came
//! from the browser. The async runtime lives here rather than around `main`,
//! so the four verbs that need no runtime do not pay for one.

use std::net::SocketAddr;
use std::path::Path;

use crate::cli::ServeArgs;
use crate::report::Exit;
use crate::serve::{self, ServeConfig};

pub fn run(root: &Path, args: &ServeArgs) -> Exit {
    let mut config = match ServeConfig::new(root, &args.scene) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("error: the server could not be configured: {error}");
            return Exit::Failed;
        }
    };
    config.bind = SocketAddr::new(args.host, args.port);

    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("error: no async runtime: {error}");
            return Exit::Failed;
        }
    };

    match runtime.block_on(serve::run(config)) {
        Ok(()) => Exit::Clean,
        Err(error) => {
            eprintln!("error: {error}");
            Exit::Failed
        }
    }
}
