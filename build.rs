//! Stamps the binary with the harness commit it was built from and the build time, for
//! `harness --version`.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() {
    let sources = ["src", "shared", "tools", "packages", "Cargo.toml", "Cargo.lock", "build.rs"];
    for path in sources {
        println!("cargo:rerun-if-changed={path}");
    }
    for name in ["HEAD", "index"] {
        if let Some(path) = git(&["rev-parse", "--git-path", name]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let commit = match git(&["rev-parse", "--short=12", "HEAD"]).filter(|c| !c.is_empty()) {
        Some(head) => {
            let mut args = vec!["status", "--porcelain", "--"];
            args.extend(sources);
            match git(&args) {
                Some(status) if status.is_empty() => head,
                _ => format!("{head}+dirty"),
            }
        }
        None => "unknown".to_string(),
    };
    let built = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    println!("cargo:rustc-env=HARNESS_COMMIT={commit}");
    println!("cargo:rustc-env=HARNESS_BUILT={built}");
}
