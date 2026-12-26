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
    "api help lists each verb with an example",
    "api lookups print short rows and the source last",
    "api doc prints named members and docs give page and line",
    "api find lists matching members and enum items",
    "api access takes each input form and matches the tool",
    "api behavior miss names the topics and closest docs",
    "api lookups answer every name in one call",
    "api lookups print what the harness holds on a name",
    "api_access returns short member rows and context on request",
    "api labels a sync stale by Studio release or age",
    "types write requires Studio and has no cache",
    "MCP tools are Studio only and the language server replaces file lookups",
    "tool index drift is reported and regenerated",
    "every command prints its usage flags and one example",
    "help follows the usage lines of a family",
    "module rules judge Studio sources",
    "profile MCP distinguishes frame time, scope time and sampled CPU",
    "profile frames count FastCluster work in a marker window",
    "profile scopes find engine labels by text",
    "profile snapshot saves package exports and cleans up",
    "profile snapshot returns a short summary and names missing coverage",
    "profile snapshot encodes a window with unreadable names and samples",
    "performance audit checks MicroProfiler capture lifecycle",
    "project validation, boot output, and verification selection",
    "session audit, bounded context and console deltas",
    "native Codex migration and consolidated commands",
    "local ATC overlap, concurrent scope leases and lifecycle cleanup",
    "Studio scope leases conflict across worktrees",
    "leases work outside Git and Studio scopes conflict across projects",
    "native Claude Code settings, agents, hook migration, and permission profile",
    "style fixtures isolate rule IDs and advisory severity",
    "style autofixes preserve const and source trivia",
    "Studio source sets report style, correctness and replication findings",
    "Studio source sets scope rules by instance path, class and run context",
    "Luau contracts: const, profile/parallel pairing, codecs and remote ownership",
    "test buffer, capture coverage, collection and cleanup boundaries",
    "plain transport is compact and preserves spaces at chunk edges",
    "test buffers decode named failures, editor text and cases",
    "test decode requires Studio for recorded digests and test compare marks control noise",
    "test decode reads a saved output result through its snapshot",
    "Jest codec source digests round trip to the decoder",
    "Jest driver lists every failing test and runs editor drafts",
    "Runner keeps the first failure and only formats recorded reasons",
    "Runner records worst samples, rated cases and runs without a driver",
    "lean logging rules distinguish flags and clean code",
    "engine facts flag correctness and performance mistakes",
    "Studio correctness reports joint write severity per finding",
    "Collisions package registry ownership and lifecycle",
    "hot reload and source persistence refuse stale state and preserve callers",
    "hot reload singleton patch undo and refused pairs",
    "hot reload and source verbs run in the chosen Studio windows",
    "source persist commits once through the batch writer with digest CAS",
    "PlayerData scaffold departure cleanup and optional packages",
    "session start shipped sums match the harness copies",
    "session start hook installs into a temporary home and then matches",
    "session start runs when the MCP server starts",
    "session start names hooks that differ from what setup writes",
    "studio setup emits only manifest and guidance files",
    "studio scaffold emit writes only manifest and guidance",
    "studio organize builds a new two place game from a schema 1 manifest",
    "studio organize refuses a wrong place id and local files",
    "studio scaffold test specs are created in Studio",
    "studio check project reads the Studio tree and session start",
    "check project names a TestSupport older than the harness",
    "copy checks leave out scripts that do not parse",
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
    "check studio invariants probe runs under Lute",
    "HarnessBackup subtrees are skipped",
    "hot reload invoke calls live singleton functions",
    "reload run, gui and watch work in a live client bridge",
    "source run loads draft modules in stopped Edit",
    "harness Luau passes its style check",
    "module rules note any in public types",
    "player data generator round trips the shipped modules",
    "data writes use the manifest player data path",
    "studio session start then end restores LIVE flags",
    "studio session relaunches a hung start once",
    "studio session refuses a second LIVE pair",
    "studio session takes a place name",
    "studio session starts without a LIVE pair or clients",
    "studio session holds the drive lease until its end",
    "studio session reports the log of a lost client",
    "studio session recovers a dead test and turns LIVE scripts off",
    "studio session relaunches an empty end and names a lapsed sign in",
    "studio session keepalive takes a test it did not start",
    "studio session network sets each client and waits for the ping",
    "studio session and collect programs run under lute",
    "studio wait watches several windows",
    "studio artifact saves attributes of several windows",
    "studio artifact reads a driver or a run folder",
    "studio output saves the console of each window",
    "studio sessions ends the test of an edit studio without arguments",
    "studio wait times out as unrun",
    "studio window refuses an unknown tag and an unclear window",
    "studio windows with one title get their own tags",
    "studio window refuses the tag of a closed window",
    "studio window tags never pass to a reused pid",
    "studio window tags survive title changes",
    "studio window tags stay in memory",
    "studio windows leave an unsure match empty",
    "studio sessions parses ps output and ends only test processes",
    "studio screen state reads locked and unlocked",
    "studio screen capture saves one picture in a dot folder",
    "studio screen names what needs the real screen",
    "studio screen windows are built in, open and free of script text",
    "studio screen input holds the drive lease",
    "studio checkpoint saves, compares and restores in-place copies",
    "studio models push and pull refuse scripts",
    "studio attributes remove only unread names through the batch writer",
    "place names resolve the studio id",
    "studio backup marks its root HarnessBackup",
    "persist on a dotted-name script returns the hook checks",
    "scaffolded LIVE pair passes check studio",
    "new TestSupport modules pass the style check",
    "Runner run then subject edit decodes as stale",
    "a Jest run on drafts compares with editor text",
    "inspect diff compares left and right by lines and tokens",
    "inspect diff compares Studio drafts with stored source",
    "write_boilerplate creates modules and scripts under a named parent",
    "packages push --git builds a committed folder",
    "packages push Jest sends one set and packages remove takes it back",
    "packages remove unparents only tagged roots in one change",
    "collector hints that Jest in stopped Edit emits CLIENT",
    "profile readers report invalid JSON before schema errors",
    "RemoteCensus spec flags unreliable sends over 900 bytes",
    "PeerTiming spec summarizes two-sided latency",
    "hook root: check studio --changed from a subfolder resolves the place",
    "hook says once that a check cannot run",
    "setup installs rooted hooks, the spill guard and the Studio drive hook",
    "MCP instruction groups match the tool groups",
    "harness --version and mcp --list report the build and tools",
    "MCP tool output schemas validate structured results",
    "spill guard refuses whole reads of long scripts and deletes spills",
    "Studio drive lease lets one agent drive Studio",
    "Studio drive lease goes to the first in line",
    "api notes NotReplicated tags, units, house entries and the LogService topic",
    "lsp_symbols finds scripts by name and project_inspect counts lines",
    "broker reads drafts and leaves out scripts that are not UTF-8",
    "lsp outlines page and names give positions",
    "check project reports broken doc links",
    "search_scripts finds text across a place by root with context and pages",
    "read_script pages dotted scripts, finds plain text and marks drafts",
    "script and language server replies match their output schemas",
    "edit_script commits pairs once and refuses ambiguous pairs, drafts and Play",
    "hook renames a short range name without approving the read",
    "hook points dotted Studio paths at the harness script tools",
    "script size program runs under Lute",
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
