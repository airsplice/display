//! Packaging tasks that need more than cargo, run as `cargo xtask <task>`.

mod package;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
usage: cargo xtask <task>

  icons    draw assets/icon.png and assets/icon.ico from assets/icon.svg
  bundle   a release packaged for this OS in target/bundle: Airsplice Display.app
           on macOS, a bin and share tree on Linux";

/// How the packages name the app.
const APP: package::App = package::App {
    binary: "airsplice-display",
    title: "Airsplice Display",
    id: "com.airsplice.display",
    network: "Finds and shows video sources on the network over OMT.",
    bonjour: &["_omt._tcp"],
    categories: "AudioVideo;Video;",
    opens_files: false,
};

type Result<T = ()> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["icons"] => package::icons(&root()),
        ["bundle"] => package::bundle(&root(), &APP),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::FAILURE
        }
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}
