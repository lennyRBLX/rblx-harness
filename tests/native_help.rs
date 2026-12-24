//! `--help` on every command a usage line names: usage, one line per flag, one example, exit 0
//! and no work done.
use std::{collections::BTreeSet, fs, path::Path, process::Command};

/// The indented lines of one section of a help text.
fn section(text: &str, name: &str) -> Vec<String> {
    text.lines()
        .skip_while(|line| *line != format!("{name}:"))
        .skip(1)
        .take_while(|line| !line.is_empty())
        .map(|line| line.trim_start().to_string())
        .collect()
}

/// The `--flag` words of a line.
fn flags(line: &str) -> BTreeSet<String> {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|word| word.starts_with("--") && word.len() > 2)
        .map(str::to_string)
        .collect()
}

#[test]
fn every_command_prints_its_usage_flags_and_one_example() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let started = tempfile::tempdir().unwrap();
    let marker = started.path().join("started");
    let studio = started.path().join("studio.sh");
    fs::write(&studio, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&studio, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let help = |args: &[&str]| -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_harness"))
            .current_dir(root)
            .args(args)
            .env("HOME", root)
            .env("ROBLOX_STUDIO_MCP", &studio)
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(out.status.code(), Some(0), "{args:?}: {text}");
        assert!(out.stderr.is_empty(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        text
    };

    let commands = rblx_harness::help::commands();
    let mut families = BTreeSet::new();
    let mut covered = BTreeSet::new();
    // The api family answers after its own verbs.
    for path in commands.iter().filter(|path| !path.starts_with("api ")) {
        let mut args: Vec<&str> = path.split(' ').collect();
        families.insert(args[0]);
        args.push("--help");
        let text = help(&args);
        let usage = section(&text, "Usage");
        assert!(!usage.is_empty(), "{path} has no usage line:\n{text}");
        let listed: BTreeSet<String> = section(&text, "Flags")
            .iter()
            .map(|line| line.split(' ').next().unwrap().to_string())
            .collect();
        let example = section(&text, "Example");
        assert_eq!(example.len(), 1, "{path}:\n{text}");
        assert!(example[0].starts_with(&format!("harness {path}")), "{path}: {}", example[0]);
        for flag in flags(&example[0]) {
            assert!(listed.contains(&flag), "{path} does not list {flag}:\n{text}");
        }
        let filled = |word: &str| word == "<" || !word.starts_with('<');
        assert!(example[0].split(' ').all(filled), "{path}: {}", example[0]);
        covered.extend(usage);
    }

    // A family lists every usage line of its commands, with the flag lines. Each flag has a
    // meaning, two or more spaces after it and before the commands that share the flag's name.
    for family in &families {
        let text = help(&[family, "-h"]);
        for line in section(&text, "Flags") {
            let about = line.split_once("  ").map_or("", |(_, about)| about.trim_start());
            assert!(!about.is_empty() && !about.starts_with('('), "{family}: {line} has no meaning");
        }
        let listed: BTreeSet<String> = section(&text, "Flags").iter().flat_map(|l| flags(l)).collect();
        for line in section(&text, "Usage") {
            assert!(covered.contains(&line), "no command prints this usage: {line}");
            for flag in flags(&line).iter().filter(|flag| *flag != "--root") {
                assert!(listed.contains(flag), "{family} does not list {flag}:\n{text}");
            }
        }
        assert!(text.contains("\nExample:\n"), "{text}");
    }
    let studio_help = help(&["studio", "--help"]);
    for flag in ["--clients <n>", "--expected-digest <digest>", "--dry-run"] {
        assert!(studio_help.contains(flag), "{studio_help}");
    }

    // The flag counts anywhere, the deepest command named before it wins, and an unusable root,
    // an unknown place and missing arguments do not matter.
    let start = help(&["studio", "session", "start", "--help"]);
    assert_eq!(help(&["studio", "session", "start", "--studio-id", "1", "-h", "--clients"]), start);
    assert_eq!(help(&["--root", "/no/such/folder", "studio", "session", "start", "-h"]), start);
    assert_eq!(help(&["studio", "census", "--place", "Nowhere", "-h"]), help(&["studio", "census", "-h"]));
    assert_eq!(help(&["data-write", "Coins.Amount", "--help"]), help(&["data-write", "--help"]));
    let group = help(&["studio", "session", "--help"]);
    assert_eq!(section(&group, "Usage").len(), 4, "{group}");
    assert!(help(&["nonsense", "--help"]).contains("Families: "));
    assert_eq!(help(&["--help"]), help(&[]));

    let api = Command::new(env!("CARGO_BIN_EXE_harness"))
        .current_dir(root)
        .args(["api", "access", "--help"])
        .env("HOME", root)
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&api.stdout).contains("before `api`"));

    let patch = help(&["studio", "reload", "patch", "--help"]);
    assert!(patch.contains("  harness studio reload <bootstrap|status|patch|"), "{patch}");
    assert!(patch.contains("--audited"), "{patch}");
    assert!(!help(&["studio", "attributes", "audit", "-h"]).contains("  --unread"));

    assert!(!marker.exists(), "help started the Studio connector");
    let left: Vec<_> = fs::read_dir(Path::new(root)).unwrap().flatten().collect();
    assert!(left.is_empty(), "help wrote files: {left:?}");
}

#[test]
fn help_follows_the_usage_lines_of_a_family() {
    // Usage lines that the help module holds no entry for, and changed ones that it does.
    let usage: &[&str] = &[
        "harness studio lamp state",
        "harness studio lamp on|off --studio-id <id> [--color <name|hex>] [--clients <n>] (--room <room name> | --every-room)",
        "harness studio lamp dim <level>\n      e.g. harness studio lamp dim 40",
        "harness studio window --title <window title> --size <W>x<H>",
        "harness studio reload <status|patch|dim> --side <side> --session <id>",
    ];
    let family = ("studio", "Light the room.", usage);
    let help = |path: &str| rblx_harness::help::render(family, path).unwrap();
    let on = help("studio lamp on");
    assert_eq!(section(&on, "Usage"), [usage[1]], "{on}");
    assert_eq!(section(&on, "Example"), ["harness studio lamp on --studio-id 1a2b --room 'room name'"]);
    let listed = section(&on, "Flags");
    // A flag with one meaning in the family keeps it; an unknown or ambiguous one shows alone.
    assert!(listed[2].starts_with("--clients <n> ") && listed[2].len() > 20, "{on}");
    assert_eq!(listed[..2], ["--studio-id <id>", "--color <name|hex>"], "{on}");
    assert_eq!(listed[3..], ["--room <room name>", "--every-room"], "{on}");
    assert_eq!(section(&help("studio lamp dim"), "Example"), ["harness studio lamp dim 40"]);
    assert_eq!(section(&help("studio lamp"), "Usage").len(), 4, "a two-line entry prints whole");

    // A flag that the usage line drops goes, a new one shows, and the example follows.
    let window = help("studio window");
    assert!(!window.contains("--tag"), "{window}");
    assert_eq!(section(&window, "Example"), ["harness studio window --title 'window title' --size 1280x720"]);
    // A command that no usage line names has no help of its own.
    assert!(rblx_harness::help::render(family, "studio reload undo").is_none());
    assert!(!help("studio").contains("undo"));
    assert!(help("studio reload patch").contains("--audited"));
    let dim = help("studio reload dim");
    assert!(dim.contains("--side <side> ") && dim.contains("--session <id> "), "{dim}");
}
