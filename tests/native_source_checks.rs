//! Rule checks over an in-memory Studio `SourceSet`.
use rblx_harness::checks::{check_source_set, SourceCheck, SourceFamily};
use rblx_harness::source::{SourceEntry, SourceSet};
use rblx_harness::source_digest::digest;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn lute_present() -> bool {
    root()
        .join("tools/bin")
        .join(format!("lute{}", std::env::consts::EXE_SUFFIX))
        .is_file()
}

/// One HOME for this binary: the in-process checks read the cache through it.
fn home() -> &'static Path {
    static HOME: OnceLock<tempfile::TempDir> = OnceLock::new();
    HOME.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join(".cache/harness");
        fs::create_dir_all(&cache).unwrap();
        fs::write(
            cache.join("api_globals.luau"),
            r#"return { services = { "Players", "Workspace" }, throws = { ["BindableEvent:Fire"] = true } }"#,
        )
        .unwrap();
        std::env::set_var("HOME", dir.path());
        dir
    })
    .path()
}

fn entry(path: &str, class: &str, run: Option<&str>, text: &str) -> SourceEntry {
    SourceEntry {
        instance_path: path.into(),
        class_name: class.into(),
        run_context: run.map(Into::into),
        digest: digest(text.as_bytes()),
        text: Arc::from(text),
    }
}

fn set(entries: Vec<SourceEntry>) -> SourceSet {
    let mut entries = entries;
    entries.sort_by(|a, b| a.instance_path.cmp(&b.instance_path));
    SourceSet {
        place_id: 4242,
        entries,
    }
}

fn check(set: &SourceSet, family: &str) -> SourceFamily {
    let mut result = check_source_set(
        set,
        &SourceCheck {
            families: vec![family.into()],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(result.len(), 1);
    result.remove(0)
}

/// Finding rows of a report; a GATE4 checker-failure remedy names the source, so it is dropped.
fn rows(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|line| {
            let fields: Vec<_> = line.splitn(5, '|').collect();
            if fields.len() < 4
                || fields[0].parse::<usize>().is_err()
                || fields[1].parse::<usize>().is_err()
            {
                return None;
            }
            Some(
                if fields[2] == "GATE4" && fields[3] == "required checker failed" {
                    fields[..4].join("|")
                } else {
                    line.to_owned()
                },
            )
        })
        .collect()
}

/// The instance path a synced file maps to: `init` names its folder, `.server` is a Script and
/// `.client` a LocalScript.
fn synced(file: &str) -> (String, &'static str, Option<&'static str>) {
    let stem = file
        .strip_suffix(".luau")
        .or_else(|| file.strip_suffix(".lua"))
        .unwrap_or(file);
    let (stem, class, run) = if let Some(s) = stem.strip_suffix(".server") {
        (s, "Script", Some("Legacy"))
    } else if let Some(s) = stem.strip_suffix(".client") {
        (s, "LocalScript", Some("Legacy"))
    } else {
        (stem, "ModuleScript", None)
    };
    let path = stem.strip_suffix("/init").unwrap_or(stem);
    (path.to_owned(), class, run)
}

/// Runs one source as a one-entry `SourceSet` at the instance path `file` maps to, and returns
/// the status and finding rows; every finding names that instance.
fn parity(file: &str, source: &str, family: &str) -> (i32, BTreeSet<String>) {
    let (instance, class, run) = synced(file);
    let studio = check(&set(vec![entry(&instance, class, run, source)]), family);
    let studio_text = format!("{}{}", studio.stdout, studio.stderr);
    for finding in &studio.findings {
        assert_eq!(finding.instance_path, instance, "{studio_text}");
    }
    (studio.status, rows(&studio_text))
}

#[test]
fn studio_source_sets_report_style_correctness_and_replication_findings() {
    if !lute_present() {
        println!("UNRUN|source set checks require tools/bin/lute");
        return;
    }
    home();
    let mut compared = 0;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut note = |found: &BTreeSet<String>| {
        for row in found {
            if let Some(id) = row.split('|').nth(2) {
                seen.insert(id.to_owned());
            }
        }
    };

    #[derive(serde::Deserialize)]
    struct StyleCase {
        id: String,
        name: String,
        path: Option<String>,
        pass: String,
        fail: String,
    }
    #[derive(serde::Deserialize)]
    struct StyleCases {
        case: Vec<StyleCase>,
    }
    let style: StyleCases = toml::from_str(include_str!("fixtures/style_cases.toml")).unwrap();
    for case in style.case {
        for (label, source) in [("pass", &case.pass), ("fail", &case.fail)] {
            let default = format!("{}_{label}.luau", case.name);
            let file = case.path.as_deref().unwrap_or(&default);
            let (_, found) = parity(file, source, "style");
            let ids: BTreeSet<_> = found
                .iter()
                .filter_map(|row| row.split('|').nth(2).map(str::to_owned))
                .collect();
            let expected: BTreeSet<_> = if label == "fail" {
                [case.id.clone()].into_iter().collect()
            } else {
                BTreeSet::new()
            };
            assert_eq!(ids, expected, "{} {label}", case.name);
            compared += 1;
        }
    }

    let contracts = [
        "const T = {}\nT.x = 1",
        "const X = 1\nX = 2",
        "debug.profilebegin('a')\nif x then debug.profileend() return end\ndebug.profileend()",
        "debug.profilebegin('a')\nif x then return end\ndebug.profileend()",
        "task.desynchronize()\nif x then task.synchronize() return end\ntask.synchronize()",
        "task.desynchronize()\nif x then return end\ntask.synchronize()",
        "event:ConnectParallel(function() require('./m') end)",
        "buffer.writeu8(b, 0, 256)",
        "buffer.writebits(b, 0, 4, 16)",
        "buffer.writeu8(b, 0, 255)",
        "local function f(buffer) buffer.writeu8(b, 0, 999) end",
        "wait(1)\nprint(game.Players.LocalPlayer)",
        "local api_key = 'abc' -- lute-lint-ignore(BC1)\nlocal password = 'x'",
        "--lute-lint-global-ignore(BC3)\nwait(1)",
        include_str!("fixtures/logging-flags.luau"),
        include_str!("fixtures/logging-clean.luau"),
    ];
    for source in contracts {
        for file in [
            "Example.luau",
            "ServerScriptService/Main.server.luau",
            "ReplicatedStorage/Shared.luau",
            "StarterPlayer/StarterPlayerScripts/Client.client.luau",
            "src/Services/PlayerData/init.luau",
        ] {
            note(&parity(file, source, "correctness").1);
            compared += 1;
        }
    }

    // WRIT18 covers every script in Studio.
    for file in [
        "src/Services/Meta.luau",
        "ServerScriptService/Meta.server.luau",
    ] {
        note(
            &parity(
                file,
                "local t = setmetatable({}, {})\nreturn t",
                "correctness",
            )
            .1,
        );
        compared += 1;
    }

    let remote = "const Remote = Instance.new('UnreliableRemoteEvent')";
    let market = "local MarketplaceService = game:GetService('MarketplaceService')\nMarketplaceService:PromptProductPurchase(player, 1)";
    let data =
        "local PlayerData = require(script.Parent.PlayerData)\nPlayerData:Get(player, 'Other')";
    for source in [remote, market, data] {
        for file in [
            "Feature.luau",
            "Packages/Event.luau",
            "Packages/Event/init.luau",
            "Services/Payments/init.luau",
            "Services/Shop.luau",
            "Services/Shop/init.luau",
        ] {
            note(&parity(file, source, "replication").1);
            compared += 1;
        }
    }

    #[derive(serde::Deserialize)]
    struct PerfCase {
        name: String,
        source: String,
    }
    #[derive(serde::Deserialize)]
    struct PerfCases {
        cases: Vec<PerfCase>,
    }
    let perf: PerfCases =
        toml::from_str(include_str!("fixtures/microprofiler-audit.toml")).unwrap();
    for case in perf.cases {
        note(
            &parity(
                &format!("{}.luau", case.name),
                &case.source,
                "performance",
            )
            .1,
        );
        compared += 1;
    }
    for id in [
        "BC1", "BC3", "BC7", "BC8", "DATA29", "OPT15", "OPT20", "WRIT18", "WRIT64", "WRIT65",
        "GATE4", "WRIT8", "DES2", "DATA1", "OPT24", "OPT25", "OPT26",
    ] {
        assert!(seen.contains(id), "no source set run produced {id}: {seen:?}");
    }
    println!("source set checks: {compared} runs; ids {seen:?}");
}

#[test]
fn studio_correctness_reports_joint_write_severity_per_finding() {
    if !lute_present() {
        println!("UNRUN|joint write cases require tools/bin/lute");
        return;
    }
    home();
    let report = |source: &str| {
        rblx_harness::checks::studio::rule_report(
            &root(),
            &set(vec![entry("Pose", "ModuleScript", None, source)]),
            &["Pose".into()],
            &["correctness".into()],
        )
        .unwrap()
    };
    let mixed = report(include_str!("fixtures/joint-writes-flags.luau"));
    assert_eq!(mixed["status"], 2, "{mixed}");
    let findings = mixed["rules"][0]["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 13, "{mixed}");
    let errors = findings.iter().filter(|f| f["error"] == true).count();
    assert_eq!(errors, 7, "{mixed}");
    for finding in findings {
        assert_eq!(finding["id"], "BC10");
        let transform = finding["subject"].as_str().unwrap().starts_with("Transform");
        assert_eq!(finding["error"], !transform, "{finding}");
    }
    let advisory = report("run.PreRender:Connect(function() joint.Transform = pose end)");
    assert_eq!(advisory["status"], 0, "{advisory}");
    assert_eq!(advisory["rules"][0]["findings"][0]["error"], false);
}

#[test]
fn studio_source_sets_scope_rules_by_instance_path_class_and_run_context() {
    if !lute_present() {
        println!("UNRUN|source set checks require tools/bin/lute");
        return;
    }
    home();
    let local_player = "print(game.Players.LocalPlayer)\n";
    let secret = "local token = 'abc'\nreturn token\n";
    let remote = "const Remote = Instance.new('UnreliableRemoteEvent')\n";
    let places = set(vec![
        entry(
            "ServerScriptService/Main",
            "Script",
            Some("Legacy"),
            local_player,
        ),
        entry("Workspace/Door", "Script", Some("Client"), local_player),
        entry(
            "ReplicatedFirst/Boot",
            "LocalScript",
            Some("Legacy"),
            local_player,
        ),
        entry("ReplicatedStorage/Config", "ModuleScript", None, secret),
        entry("ServerStorage/Config", "ModuleScript", None, secret),
        entry(
            "ReplicatedStorage/Packages/Event",
            "ModuleScript",
            None,
            remote,
        ),
        entry(
            "ReplicatedStorage/Packages/Event/Remote",
            "ModuleScript",
            None,
            remote,
        ),
        entry(
            "ReplicatedStorage/Modules/Feature",
            "ModuleScript",
            None,
            remote,
        ),
        entry(
            "ServerScriptService/Meta",
            "Script",
            None,
            "local t = setmetatable({}, {})\n",
        ),
    ]);
    let correctness = check(&places, "correctness");
    let at = |family: &SourceFamily, id: &str| -> BTreeSet<String> {
        family
            .findings
            .iter()
            .filter(|f| f.id == id)
            .map(|f| f.instance_path.clone())
            .collect()
    };
    let paths =
        |list: &[&str]| -> BTreeSet<String> { list.iter().map(|s| s.to_string()).collect() };
    // BC7: a server Script; a Script with RunContext Client is client code.
    assert_eq!(
        at(&correctness, "BC7"),
        paths(&["ServerScriptService/Main"]),
        "{correctness:?}"
    );
    // BC1: client-visible trees only.
    assert_eq!(
        at(&correctness, "BC1"),
        paths(&["ReplicatedStorage/Config"]),
        "{correctness:?}"
    );
    // WRIT18: every Studio script is game code.
    assert_eq!(
        at(&correctness, "WRIT18"),
        paths(&["ServerScriptService/Meta"]),
        "{correctness:?}"
    );
    assert_eq!(correctness.status, 2);
    assert!(
        correctness.stderr.contains("ServerScriptService/Main:"),
        "{}",
        correctness.stderr
    );

    let replication = check(&places, "replication");
    assert_eq!(
        at(&replication, "WRIT8"),
        paths(&["ReplicatedStorage/Modules/Feature"]),
        "{replication:?}"
    );

    // WRIT32 skips server scripts; it reads every client script, whatever its class.
    let style = check(&places, "style");
    let writ32 = at(&style, "WRIT32");
    assert!(!writ32.contains("ServerScriptService/Main"), "{style:?}");

    // Style: the MicroProfiler package is skipped; a `.spec` module gets spec rules; WRIT20
    // reports a server copy of a package function with its owner's instance path.
    let helper = "local m = {}\n\nfunction m.Double(value: number): number\n\treturn value * 2\nend\n\nreturn m\n";
    let style_set = set(vec![
        entry("ReplicatedStorage/Packages/MicroProfiler/Core", "ModuleScript", None, "local   x=1\n"),
        entry("ReplicatedStorage/Packages/Math", "ModuleScript", None, helper),
        entry("ServerScriptService/Modules/Math", "ModuleScript", None, helper),
        entry(
            "ServerScriptService/Tests/Subject.spec",
            "ModuleScript",
            None,
            "local Subject = require(script.Parent.Subject)\n\ntest(\"works\", function()\n\texpect(Subject).never.toBeNil()\nend)\n",
        ),
    ]);
    let style = check(&style_set, "style");
    let text = format!("{}{}", style.stdout, style.stderr);
    assert!(
        style
            .findings
            .iter()
            .all(|f| !f.instance_path.contains("MicroProfiler")),
        "{text}"
    );
    let reuse: Vec<_> = style.findings.iter().filter(|f| f.id == "WRIT20").collect();
    assert_eq!(reuse.len(), 1, "{text}");
    assert_eq!(reuse[0].instance_path, "ServerScriptService/Modules/Math");
    assert!(
        reuse[0]
            .remedy
            .contains("reuse ReplicatedStorage/Packages/Math:3"),
        "{text}"
    );
    assert!(
        at(&style, "WRIT60").contains("ServerScriptService/Tests/Subject.spec"),
        "{text}"
    );

    // Selection covers a root and its descendants; text never reaches a file.
    let only = check_source_set(
        &places,
        &SourceCheck {
            families: vec!["correctness".into()],
            selected: Some(vec!["ReplicatedStorage".into()]),
            now: None,
        },
    )
    .unwrap();
    assert!(only[0]
        .findings
        .iter()
        .all(|f| f.instance_path.starts_with("ReplicatedStorage/")));
    let sentinel = format!("sentinel_{}", uuid_like());
    let probe = set(vec![entry(
        "ServerScriptService/Probe",
        "Script",
        None,
        &format!("local {sentinel} = 1\nprint({sentinel})\n"),
    )]);
    let before = std::time::SystemTime::now();
    for family in ["correctness", "replication", "style", "performance"] {
        check(&probe, family);
    }
    for dir in [home().to_path_buf(), std::env::temp_dir()] {
        for found in walkdir::WalkDir::new(&dir)
            .max_depth(4)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .filter(|e| {
                e.metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .is_some_and(|t| t >= before)
            })
        {
            let bytes = fs::read(found.path()).unwrap_or_default();
            assert!(
                !String::from_utf8_lossy(&bytes).contains(&sentinel),
                "script text reached {}",
                found.path().display()
            );
        }
    }
}

#[test]
fn copy_checks_leave_out_scripts_that_do_not_parse() {
    if !lute_present() {
        println!("UNRUN|copy checks require tools/bin/lute");
        return;
    }
    home();
    let places = set(vec![
        entry("ServerScriptService/Modules/Clean", "ModuleScript", None, "const m = {}\n\nreturn m\n"),
        entry("ReplicatedStorage/Packages/Broken", "ModuleScript", None, "local = = 1\n"),
    ]);
    let checked = check_source_set(
        &places,
        &SourceCheck {
            families: vec!["style".into()],
            selected: Some(vec!["ServerScriptService/Modules/Clean".into()]),
            now: None,
        },
    )
    .unwrap();
    let style = &checked[0];
    assert_eq!(style.status, 0, "{style:?}");
    let note = style.note.as_deref().unwrap_or_default();
    assert!(note.contains("ReplicatedStorage/Packages/Broken"), "{style:?}");
}

fn uuid_like() -> String {
    format!(
        "{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}
