use anyhow::Result;
use std::{ffi::OsString, path::Path, process::Command};

const CASES: &[&str] = &[
    "Studio RPC targets each call without global activation",
    "repository surface is eight skills and five agents for Codex and Claude Code",
    "harness setup rebuilds ignored Codex and Claude Code support and all source skills",
    "project setup installs shared rules and preserves tool reference",
    "setup reports a stale harness binary with the install command",
    "project setup links no module files",
    "project scope lists out of scope systems only when recorded",
    "setup registers both MCP hosts and keeps server configuration",
    "setup preserves an unrelated MCP server with the reserved name",
    "setup keeps project MCP registration out of linked user config",
    "Codex config merge preserves custom tables",
    "Claude settings merge preserves custom values",
    "Claude Roblox settings profile allows the harness cache and remains optional",
    "new-game approval installs the fixed GitHub submodule into an unborn repository",
    "inspection reads places and modules from the manifest without writing",
    "scaffold requires bare service and controller names",
    "integration failure retains state and reports setup-only recovery",
    "full scaffold writes guidance and no script files",
    "plugins directory is optional",
    "declined harness keeps custom instructions",
    "data tools require no human schema review",
    "API access evidence preserves restrictions",
    "types write requires Studio and has no cache",
    "MCP tools are Studio only and the language server replaces file lookups",
    "tool index drift is reported and regenerated",
    "module rules judge Studio sources",
    "profile MCP distinguishes frame time, scope time and sampled CPU",
    "profile snapshot saves package exports and cleans up",
    "performance audit checks MicroProfiler capture lifecycle",
    "project validation, boot output, and verification selection",
    "session audit, bounded context and console deltas",
    "native Codex migration and consolidated commands",
    "local ATC overlap, concurrent scope leases and lifecycle cleanup",
    "Studio scope leases conflict across worktrees",
    "native Claude Code settings, agents, hook migration, and permission profile",
    "style fixtures isolate rule IDs and advisory severity",
    "style autofixes preserve const and source trivia",
    "Studio source sets report style, correctness and replication findings",
    "Studio source sets scope rules by instance path, class and run context",
    "Luau contracts: const, profile/parallel pairing, codecs and remote ownership",
    "test buffer, capture coverage, collection and cleanup boundaries",
    "plain transport is compact and preserves spaces at chunk edges",
    "test decode requires Studio for recorded digests and test compare marks control noise",
    "Jest codec source digests round trip to the decoder",
    "Runner keeps the first failure and only formats recorded reasons",
    "lean logging rules distinguish flags and clean code",
    "engine facts flag correctness and performance mistakes",
    "Studio correctness reports joint write severity per finding",
    "Collisions package registry ownership and lifecycle",
    "hot reload and source persistence refuse stale state and preserve callers",
    "hot reload singleton patch undo and refused pairs",
    "source persist commits once through the batch writer with digest CAS",
    "PlayerData scaffold departure cleanup and optional packages",
    "session start shipped sums match the harness copies",
    "session start hook installs into a temporary home and then matches",
    "session start runs when the MCP server starts",
    "studio setup emits only manifest and guidance files",
    "studio scaffold emit writes only manifest and guidance",
    "studio organize builds a new two place game from a schema 1 manifest",
    "studio organize refuses a wrong place id and local files",
    "studio scaffold test specs are created in Studio",
    "studio check project reads the Studio tree and session start",
    "folder and script creates roll back atomically",
    "broker baselines feed Studio diffs, checks, consoles and inspection",
    "Studio scripts never reach the filesystem",
    "file guard and pre-commit hook reject script files",
    "Studio writes refuse local and unsaved places",
    "no-sync: canonical sources never name file sync tools or paths",
    "no-sync scanner finds terms and honors the allow list",
    "baseline findings",
    "missing path",
    "play mode stale",
    "check studio summary",
    "check studio invariants",
    "HarnessBackup subtrees are skipped",
    "hot reload invoke calls live singleton functions",
    "harness Luau passes its style check",
    "module rules note any in public types",
    "player data generator round trips the shipped modules",
    "studio session start then end restores LIVE flags",
    "studio session relaunches a hung start once",
    "studio session refuses a second LIVE pair",
    "studio wait times out as unrun",
    "studio window refuses a title mismatch",
    "studio sessions parses ps output and ends only test processes",
    "studio checkpoint saves, compares and restores in-place copies",
    "studio models push and pull refuse scripts",
    "studio attributes remove only unread names through the batch writer",
    "place names resolve the studio id",
    "studio backup marks its root HarnessBackup",
    "persist on a dotted-name script returns the hook checks",
    "scaffolded LIVE pair passes check studio",
    "new TestSupport modules pass the style check",
    "Runner run then subject edit decodes as stale",
    "inspect diff compares left and right by lines and tokens",
    "packages push --git builds a committed folder",
    "collector hints that Jest in stopped Edit emits CLIENT",
    "profile readers report invalid JSON before schema errors",
    "RemoteCensus spec flags unreliable sends over 900 bytes",
    "PeerTiming spec summarizes two-sided latency",
    "hook root: check studio --changed from a subfolder resolves the place",
    "setup installs rooted hooks, the spill guard and the Studio drive hook",
    "MCP instruction groups match the tool groups",
    "harness --version and mcp --list report the build and tools",
    "MCP tool output schemas validate structured results",
    "spill guard refuses whole reads of long scripts and deletes spills",
    "Studio drive lease lets one agent drive Studio",
    "api notes NotReplicated tags, units, house entries and the LogService topic",
    "lsp_symbols finds scripts by name and project_inspect counts lines",
    "check project reports broken doc links",
];

fn case(index: usize, root: &Path) -> Result<()> {
    let mut slug = String::new();
    let mut separator = false;
    for ch in CASES[index].chars() {
        if ch.is_ascii_alphanumeric() {
            if separator && !slug.is_empty() {
                slug.push('_');
            }
            slug.push(ch.to_ascii_lowercase());
            separator = false;
        } else {
            separator = true;
        }
    }
    let output = Command::new("cargo")
        .current_dir(root)
        .args(["test", "--tests", &slug, "--", "--exact", "--nocapture"])
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let test_output = format!("{stdout}{stderr}");
    if let Some(reason) = test_output.lines().find(|line| line.starts_with("UNRUN|")) {
        anyhow::bail!("{reason}");
    }
    if let Some(reason) = test_output
        .lines()
        .find(|line| line.contains(" ... ignored"))
    {
        anyhow::bail!("UNRUN|{reason}");
    }
    if !output.status.success() {
        anyhow::bail!("native test failed: {}{}", stdout.trim(), stderr.trim());
    }
    let expected = format!("test {slug} ... ok");
    if !stdout.lines().any(|line| line.trim() == expected) {
        anyhow::bail!("native test {slug} did not run successfully");
    }
    Ok(())
}

pub fn run(args: &[OsString]) -> Result<i32> {
    let mut patterns = Vec::new();
    let mut list = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].to_string_lossy();
        if arg == "--list" {
            list = true;
        } else if arg == "--case" {
            i += 1;
            let Some(pattern) = args.get(i) else {
                eprintln!("usage: harness check harness [-h] [--list] [--case MATCH]\nharness check harness: error: argument --case: expected one argument");
                return Ok(2);
            };
            patterns.push(pattern.to_string_lossy().into_owned());
        } else if let Some(pattern) = arg.strip_prefix("--case=") {
            patterns.push(pattern.to_owned());
        } else if arg == "--help" || arg == "-h" {
            println!("usage: harness check harness [-h] [--list] [--case MATCH]\n\nFocused verification for the lean rblx-harness surface.\n\noptions:\n  -h, --help    show this help message and exit\n  --list        List case names without running them\n  --case MATCH  Select names containing MATCH, ignoring case; repeatable, each must match");
            return Ok(0);
        } else {
            eprintln!("usage: harness check harness [-h] [--list] [--case MATCH]\nharness check harness: error: unrecognized arguments: {arg}");
            return Ok(2);
        }
        i += 1;
    }
    for pattern in &patterns {
        if pattern.trim().is_empty()
            || !CASES
                .iter()
                .any(|name| name.to_lowercase().contains(&pattern.to_lowercase()))
        {
            eprintln!("usage: harness check harness [-h] [--list] [--case MATCH]\nharness check harness: error: no cases match {pattern:?}; use --list");
            return Ok(2);
        }
    }
    let selected: Vec<_> = CASES
        .iter()
        .enumerate()
        .filter(|(_, name)| {
            patterns.is_empty()
                || patterns
                    .iter()
                    .any(|p| name.to_lowercase().contains(&p.to_lowercase()))
        })
        .collect();
    if list {
        for (_, name) in selected {
            println!("{name}");
        }
        return Ok(0);
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut failures = 0;
    let mut skipped = 0;
    for &(index, name) in &selected {
        if let Err(error) = case(index, root) {
            let message = error.to_string();
            if let Some(reason) = message.strip_prefix("UNRUN|") {
                println!("SKIP|{name}|{reason}");
                skipped += 1;
            } else {
                println!("FAIL|{name}|{error}");
                failures += 1;
            }
        }
    }
    let state = if failures > 0 {
        "FAILED"
    } else if skipped > 0 {
        "BLOCKED"
    } else {
        "READY"
    };
    if !patterns.is_empty() {
        println!(
            "VERIFY|SELECTED|{state}|{}/{}|failures={failures}|skipped={skipped}",
            selected.len(),
            CASES.len()
        );
    } else if failures != 0 {
        println!(
            "VERIFY|FAILED|{failures}/{}|skipped={skipped}",
            selected.len()
        );
    } else if skipped != 0 {
        println!("VERIFY|BLOCKED|{}|skipped={skipped}", selected.len());
    } else {
        println!("VERIFY|READY|{}", selected.len());
    }
    Ok(if failures != 0 {
        2
    } else if skipped != 0 {
        3
    } else {
        0
    })
}
