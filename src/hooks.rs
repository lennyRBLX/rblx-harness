use anyhow::{anyhow, Result};
use std::ffi::OsString;

pub fn run(args: &[OsString]) -> Result<i32> {
    match args.first().and_then(|arg| arg.to_str()) {
        Some("coord") => crate::coord::run(&[OsString::from("hook")]),
        Some("session-start") => crate::session_start::run_hook(&args[1..]),
        Some("pre-commit") => crate::guards::run_precommit(&std::env::current_dir()?),
        Some("spill-guard") => crate::spill::run(&args[1..]),
        Some("drive") => crate::coord::drive_hook(&std::env::current_dir()?),
        Some(other) => Err(anyhow!("unknown hooks command: {other}")),
        None => Err(anyhow!("missing hooks command")),
    }
}
