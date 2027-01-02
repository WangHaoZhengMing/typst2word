//! Forward `cargo overlay` to the same launcher Finder uses, keeping the caller's cwd.
use std::process::ExitCode;

fn main() -> ExitCode {
    if !cfg!(target_os = "macos") {
        eprintln!("cargo overlay requires macOS and Swift.");
        return ExitCode::FAILURE;
    }

    let launcher = concat!(env!("CARGO_MANIFEST_DIR"), "/../导出红黑对比.command");
    match std::process::Command::new(launcher)
        .args(std::env::args_os().skip(1))
        .status()
    {
        Ok(status) => ExitCode::from(status.code().unwrap_or(1) as u8),
        Err(err) => {
            eprintln!("Cannot launch {launcher}: {err}");
            ExitCode::FAILURE
        }
    }
}
