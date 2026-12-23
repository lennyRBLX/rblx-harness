use rblx_harness::checks::{check_source_set, fix_texts, SourceCheck};
use rblx_harness::source::{SourceEntry, SourceSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, OnceLock};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn lute() -> PathBuf {
    root()
        .join("tools/bin")
        .join(format!("lute{}", std::env::consts::EXE_SUFFIX))
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn names(dir: &Path, extension: Option<&str>) -> Vec<String> {
    let mut result: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| match extension {
            Some(ext) => path.extension().is_some_and(|value| value == ext),
            None => path.join("SKILL.md").is_file(),
        })
        .map(|path| {
            if extension.is_some() {
                path.file_stem().unwrap().to_string_lossy().into_owned()
            } else {
                path.file_name().unwrap().to_string_lossy().into_owned()
            }
        })
        .collect();
    result.sort();
    result
}

#[test]
fn repository_surface_is_eight_skills_and_five_agents_for_codex_and_claude_code() {
    let root = root();
    assert!(root.join("Cargo.toml").is_file());
    assert!(root.join("src/main.rs").is_file());
    let skills = names(&root.join("shared/skills"), None);
    assert_eq!(
        skills,
        [
            "rblx-debug",
            "rblx-gui",
            "rblx-new-game",
            "rblx-optimize",
            "rblx-plan",
            "rblx-review",
            "rblx-test",
            "rblx-writer"
        ]
    );
    for skill in &skills {
        assert!(
            root.join("shared/skills")
                .join(skill)
                .join("agents/openai.yaml")
                .is_file(),
            "{skill}"
        );
    }
    let agents = [
        "debugger",
        "implementer",
        "optimizer",
        "researcher",
        "reviewer",
    ];
    assert_eq!(names(&root.join("openai/agents"), Some("toml")), agents);
    assert_eq!(names(&root.join("anthropic/agents"), Some("md")), agents);
    assert!(root.join("anthropic/config/settings.json").is_file());

    // Validate the actual definitions using the same public gates used for projects.
    let temp = tempfile::tempdir().unwrap();
    for (host, source, ext) in [(".codex", "openai", "toml"), (".claude", "anthropic", "md")] {
        let target = temp.path().join(host).join("agents");
        fs::create_dir_all(&target).unwrap();
        for agent in agents {
            let file = format!("{agent}.{ext}");
            fs::copy(
                root.join(source).join("agents").join(&file),
                target.join(file),
            )
            .unwrap();
        }
    }
    assert!(rblx_harness::gates::codex_agents(temp.path()).is_ok());
    assert!(rblx_harness::gates::claude_agents(temp.path()).is_ok());
    fs::remove_file(temp.path().join(".codex/agents/reviewer.toml")).unwrap();
    fs::remove_file(temp.path().join(".claude/agents/reviewer.md")).unwrap();
    assert!(rblx_harness::gates::codex_agents(temp.path()).is_err());
    assert!(rblx_harness::gates::claude_agents(temp.path()).is_err());
}

#[test]
fn data_tools_require_no_human_schema_review() {
    if !lute().is_file() {
        println!("UNRUN|data shape cases require tools/bin/lute");
        return;
    }
    let check = |proposed: &str, proposed_path: &str| {
        rblx_harness::studio_write::run_lute_loopback(
            &lute(),
            &root().join("tools/data_shape_diff/data_shape_diff.luau"),
            &serde_json::json!({
                "baseline": "return { score = 1, old = true }\n",
                "proposed": proposed,
                "proposed_path": proposed_path,
                "migrations": [],
            }),
            std::time::Duration::from_secs(60),
        )
        .unwrap()
    };
    let shared = "ServerScriptService/Services/PlayerData/Default";
    let out = |run: &rblx_harness::studio_write::LuteRun| format!("{}{}", run.stdout, run.stderr);
    let result = check("return { score = 2, old = true, extra = 3 }\n", shared);
    assert!(result.success, "{}", out(&result));
    assert!(result.stdout.starts_with("ALLOW"), "{}", out(&result));
    let result = check("return { score = 'two' }\n", shared);
    assert!(result.success, "{}", out(&result));
    assert!(out(&result).contains("retyped"), "{}", out(&result));
    assert!(out(&result).contains("dropped"), "{}", out(&result));
    let result = check("return { score = math.random() }\n", shared);
    assert!(!result.success, "{}", out(&result));
    assert!(out(&result).contains("GATE1"), "{}", out(&result));
    let result = check(
        "return { score = 1 }\n",
        "ServerScriptService/PlaceServices/PlayerData/Default",
    );
    assert!(!result.success, "{}", out(&result));
    assert!(out(&result).contains("DATA5"), "{}", out(&result));
}

/// One HOME for this binary: the in-process checks read the API globals cache through it.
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

/// Checks `source` as the Studio script at `path`, a ModuleScript unless the last segment ends
/// in `.server` (Script) or `.client` (LocalScript). Returns the family status and report.
fn scan(source: &str, path: &str, family: &str) -> (i32, String) {
    home();
    let (path, class, run) = if let Some(p) = path.strip_suffix(".server") {
        (p, "Script", Some("Legacy"))
    } else if let Some(p) = path.strip_suffix(".client") {
        (p, "LocalScript", Some("Legacy"))
    } else {
        (path, "ModuleScript", None)
    };
    let set = SourceSet {
        place_id: 4242,
        entries: vec![SourceEntry {
            instance_path: path.into(),
            class_name: class.into(),
            run_context: run.map(Into::into),
            digest: rblx_harness::source_digest::digest(source.as_bytes()),
            text: Arc::from(source),
        }],
    };
    let mut result = check_source_set(
        &set,
        &SourceCheck {
            families: vec![family.into()],
            ..Default::default()
        },
    )
    .unwrap();
    let family = result.remove(0);
    (family.status, format!("{}{}", family.stdout, family.stderr))
}

#[test]
fn lean_logging_rules_distinguish_flags_and_clean_code() {
    if !lute().is_file() {
        println!("UNRUN|logging rule cases require tools/bin/lute");
        return;
    }
    let flagged = include_str!("fixtures/logging-flags.luau");
    let clean = include_str!("fixtures/logging-clean.luau");
    for (family, cases) in [
        (
            "correctness",
            &[("WRIT64", 1), ("WRIT65", 2), ("BC8", 1)][..],
        ),
        ("performance", &[("OPT27", 4)][..]),
    ] {
        let blocked = scan(flagged, "Flags", family).1;
        let clear = scan(clean, "Clean", family).1;
        for (id, count) in cases {
            assert_eq!(
                blocked.matches(&format!("|{id}|")).count(),
                *count,
                "{blocked}"
            );
            assert!(!clear.contains(id), "{clear}");
        }
        assert!(!clear.contains("GATE4"), "{clear}");
    }
}

#[test]
fn engine_facts_flag_correctness_and_performance_mistakes() {
    if !lute().is_file() {
        println!("UNRUN|engine fact cases require tools/bin/lute");
        return;
    }
    for (family, id, fixture, count, status) in [
        ("correctness", "BC9", "move-phase", 3, 0),
        ("correctness", "BC10", "joint-writes", 13, 2),
        ("correctness", "BC11", "parent-impulse", 4, 0),
        ("performance", "OPT28", "track-upload", 4, 0),
    ] {
        let read = |suffix: &str| {
            fs::read_to_string(root().join(format!("tests/fixtures/{fixture}-{suffix}.luau")))
                .unwrap()
        };
        let (code, report) = scan(&read("flags"), "Flags", family);
        assert_eq!(code, status, "{id}: {report}");
        assert_eq!(report.matches(&format!("|{id}|")).count(), count, "{report}");
        let (code, clean) = scan(&read("clean"), "Clean", family);
        assert_eq!(code, 0, "{id}: {clean}");
        assert!(clean.is_empty(), "{id}: {clean}");
    }
}

#[test]
fn luau_contracts_const_profile_parallel_pairing_codecs_and_remote_ownership() {
    if !lute().is_file() {
        println!("UNRUN|Luau rule cases require tools/bin/lute");
        return;
    }
    for (source, status, rule) in [
        ("const T = {}\nT.x = 1", 0, ""),
        ("const X = 1\nX = 2", 2, "GATE4"),
        (
            "debug.profilebegin('a')\nif x then debug.profileend() return end\ndebug.profileend()",
            0,
            "",
        ),
        (
            "debug.profilebegin('a')\nif x then return end\ndebug.profileend()",
            2,
            "OPT20",
        ),
        (
            "task.desynchronize()\nif x then task.synchronize() return end\ntask.synchronize()",
            0,
            "",
        ),
        (
            "task.desynchronize()\nif x then return end\ntask.synchronize()",
            2,
            "OPT15",
        ),
        (
            "event:ConnectParallel(function() require('./m') end)",
            2,
            "OPT15",
        ),
        ("buffer.writeu8(b, 0, 256)", 0, "DATA38"),
        ("buffer.writebits(b, 0, 4, 16)", 0, "DATA38"),
    ] {
        let (code, report) = scan(source, "Example", "correctness");
        assert_eq!(code, status, "{source}: {report}");
        assert!(rule.is_empty() || report.contains(rule), "{source}: {report}");
    }
    for source in [
        "buffer.writeu8(b, 0, 255)",
        "buffer.writebits(b, 0, 4, 15)",
        "local function f(buffer) buffer.writeu8(b, 0, 999) end",
    ] {
        let (code, report) = scan(source, "Example", "correctness");
        assert_eq!(code, 0, "{report}");
        assert!(!report.contains("DATA38"), "{report}");
    }
    let remote = "const Remote = Instance.new('UnreliableRemoteEvent')";
    let (code, report) = scan(remote, "Feature", "replication");
    assert_eq!(code, 2, "{report}");
    assert!(report.contains("WRIT8"), "{report}");
    let (code, report) = scan(remote, "Packages/Event", "replication");
    assert_eq!(code, 0, "{report}");
    assert!(!report.contains("WRIT8"), "{report}");
}

#[test]
fn collisions_package_registry_ownership_and_lifecycle() {
    if !lute().is_file() {
        println!("UNRUN|collision lifecycle fixture requires tools/bin/lute");
        return;
    }
    let source =
        fs::read_to_string(root().join("packages/ServerScriptService/Modules/Collisions.luau"))
            .unwrap();
    let fixture = fs::read_to_string(root().join("tests/fixtures/collisions.luau")).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("collisions.luau");
    fs::write(&script, format!("const factory = function(game, typeof, Vector3, Enum, OverlapParams)\n{source}\nend\nconst run = (function()\n{fixture}\nend)()\nrun(factory)\n")).unwrap();
    let result = Command::new(lute())
        .arg("run")
        .arg(script)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", text(&result));
    assert!(text(&result).contains("C01 pass"), "{}", text(&result));
}


#[test]
fn style_fixtures_isolate_rule_ids_and_advisory_severity() {
    if !lute().is_file() {
        println!("UNRUN|style fixtures require tools/bin/lute");
        return;
    }

    #[derive(serde::Deserialize)]
    struct Fixture {
        id: String,
        name: String,
        path: Option<String>,
        pass: String,
        fail: String,
    }
    #[derive(serde::Deserialize)]
    struct Fixtures {
        case: Vec<Fixture>,
    }

    let fixtures: Fixtures = toml::from_str(include_str!("fixtures/style_cases.toml")).unwrap();
    let advisory = [
        "WRIT52", "WRIT53", "WRIT54", "WRIT55", "WRIT56", "WRIT57", "WRIT59", "WRIT60", "WRIT61",
        "WRIT62", "WRIT63",
    ];
    for fixture in fixtures.case {
        for (label, source) in [("pass", &fixture.pass), ("fail", &fixture.fail)] {
            let failing = label == "fail";
            let is_advisory = advisory.contains(&fixture.id.as_str());
            let expected_status = if failing && !is_advisory { 2 } else { 0 };
            let default_path = format!("{}_{label}", fixture.name);
            let path = fixture.path.as_deref().map(studio_path).unwrap_or(default_path);
            let (status, rendered) = scan(source, &path, "style");
            assert_eq!(
                status,
                expected_status,
                "{} {label}: {rendered}",
                fixture.name
            );
            let codes = rendered
                .lines()
                .filter_map(|line| {
                    let mut fields = line.split('|');
                    fields.next()?.parse::<usize>().ok()?;
                    fields.next()?.parse::<usize>().ok()?;
                    fields.next()
                })
                .collect::<std::collections::BTreeSet<_>>();
            let expected = if failing {
                [fixture.id.as_str()].into_iter().collect()
            } else {
                Default::default()
            };
            assert_eq!(codes, expected, "{} {label}: {rendered}", fixture.name);
            if failing && is_advisory {
                assert!(rendered.starts_with("style_assess: NOTED"), "{rendered}");
            }
        }
    }
}

/// A style fixture's file path as an instance path: the extension and `init` drop, keeping the
/// `.server` and `.client` suffixes `scan` reads.
fn studio_path(file: &str) -> String {
    let stem = file.strip_suffix(".luau").unwrap_or(file);
    let stem = stem.strip_suffix("/init").unwrap_or(stem);
    stem.to_string()
}

#[test]
fn style_autofixes_preserve_const_and_source_trivia() {
    if !lute().is_file() {
        println!("UNRUN|style autofixes require tools/bin/lute");
        return;
    }
    home();
    #[derive(serde::Deserialize)]
    struct Fixture {
        before: String,
        after: String,
    }

    let fixture: Fixture = toml::from_str(include_str!("fixtures/style_fix.toml")).unwrap();
    for newline in ["\n", "\r\n"] {
        let before = fixture.before.replace('\n', newline);
        let after = fixture.after.replace('\n', newline);
        let first = fix_texts(&[before]).unwrap().remove(0).unwrap();
        for id in [
            "BC5", "WRIT12", "WRIT14", "WRIT15", "WRIT22", "WRIT36", "WRIT37", "WRIT40", "WRIT43",
        ] {
            assert!(first.1.iter().any(|x| x == id), "{id}: {:?}", first.1);
        }
        assert_eq!(first.0, after);
        let second = fix_texts(&[after.clone()]).unwrap().remove(0).unwrap();
        assert!(second.1.is_empty(), "{:?}", second.1);
        assert_eq!(second.0, after);
    }
}
