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
    // A named callback runs every frame once it is connected, and not before.
    let named = "local function update()\n\tdebug.profilebegin(\"Log.update.Sum\")\n\tprint(count)\n\tdebug.profileend()\nend\n";
    let report = scan(
        &format!("{named}RunService.Heartbeat:Connect(update)"),
        "Named",
        "performance",
    )
    .1;
    assert_eq!(report.matches("|OPT27|").count(), 1, "{report}");
    let report = scan(named, "Named", "performance").1;
    assert!(report.is_empty(), "{report}");
    // OPT27 also reads string building, method-form string calls and threads per item.
    let opt27 = |source: &str| {
        let (code, report) = scan(source, "Text", "performance");
        assert_eq!(code, 0, "{source}: {report}");
        report
    };
    let frame = |body: &str| {
        opt27(&format!(
            "RunService.Heartbeat:Connect(function()\n\tdebug.profilebegin(\"Text.update.Sum\")\n\t{body}\n\tdebug.profileend()\nend)"
        ))
    };
    for (body, said) in [
        ("for _, name in names do text ..= name .. \",\" end", "join them once with table.concat"),
        ("while string.byte(text, 1) == 32 do text ..= pad end", "join them once with table.concat"),
        ("for i = 1, 8 do total += text:byte(i) end", "as string.byte(text, …)"),
        ("while text:sub(at, at) == \" \" do at += 1 end", "as string.sub(text, …)"),
        ("repeat at += 1 until at > row.text:len()", "as string.len(row.text)"),
    ] {
        for report in [opt27(body), frame(body)] {
            assert_eq!(report.matches("|OPT27|").count(), 1, "{body}: {report}");
            assert!(report.contains(said), "{body}: {report}");
        }
    }
    for (body, said) in [
        ("label.Text = \"Coins: \" .. coins .. \"!\"", "precompute names and keys"),
        ("part:SetAttribute(`Slot{index}`, true)", "precompute names and keys"),
        ("text ..= name", "precompute names and keys"),
        ("local key = name:lower()", "as string.lower(name)"),
        ("for _, item in items do task.spawn(update, item) end", "run the batch in one thread"),
    ] {
        let report = frame(body);
        assert_eq!(report.matches("|OPT27|").count(), 1, "{body}: {report}");
        assert!(report.contains(said), "{body}: {report}");
        // The same code outside a per-frame body stays clear.
        let report = opt27(body);
        assert!(report.is_empty(), "{body}: {report}");
    }
    for body in [
        "for _, name in names do table.insert(pieces, name) end\n\ttext = table.concat(pieces)",
        "for i = 1, 8 do total += string.byte(text, i) end",
        "for word in text:gmatch(\"%a+\") do use(word) end",
        "for _, name in names do use(name:match(\"^%a+\")) end",
    ] {
        let report = opt27(body);
        assert!(report.is_empty(), "{body}: {report}");
    }
    for body in [
        "label.Text = `ready`",
        "if broken then debug.profileend() error(`bad item {item}`) end",
        "task.spawn(update, items)",
        "remote.OnClientEvent:Once(function(name) label.Text = \"Hi \" .. name end)",
        "for i = 1, 8 do self:find(i) end",
    ] {
        let report = frame(body);
        assert!(report.is_empty(), "{body}: {report}");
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
    // BC10 leaves a proven Bone alone and keeps a receiver it cannot prove.
    let pose = |body: &str| {
        let source =
            format!("local bones: {{ Bone }} = {{}}\nRunService.PreRender:Connect(function()\n\t{body}\nend)");
        let (code, report) = scan(&source, "Pose", "correctness");
        assert_eq!(code, 0, "{body}: {report}");
        report
    };
    for body in [
        "for _, item in items do item.Transform = offset end",
        "for _, item: Motor6D in items do item.Transform = offset end",
        "local bone: Bone | Motor6D = item\n\tbone.Transform = offset",
        "if item:IsA(\"Bone\") then other.Transform = offset end",
    ] {
        let report = pose(body);
        assert_eq!(report.matches("|BC10|").count(), 1, "{body}: {report}");
    }
    for body in [
        "local bone: Bone? = item\n\tbone.Transform = offset",
        "for _, bone in bones do bone.Transform = offset end",
        "for index = 1, #bones do bones[index].Transform = offset end",
        "if item:IsA(\"Bone\") then item.Transform = offset end",
        "for _, item in items do\n\t\tif not item:IsA(\"Bone\") then continue end\n\t\titem.Transform = offset\n\tend",
    ] {
        let report = pose(body);
        assert!(report.is_empty(), "{body}: {report}");
    }
    // OPT18 and OPT19 read one labeled per-frame body.
    let frame = |connect: &str, body: &str| {
        let source = format!(
            "local bones: {{ Bone }} = {{}}\nlocal function update()\n\tdebug.profilebegin(\"Pose.update.Sum\")\n\t{body}\n\tdebug.profileend()\nend\n{connect}"
        );
        let (code, report) = scan(&source, "Frame", "performance");
        assert_eq!(code, 0, "{body}: {report}");
        report
    };
    let heartbeat = "RunService.Heartbeat:Connect(update)";
    for (id, said, bodies) in [
        (
            "OPT18",
            "BulkMoveMode.FireCFrameChanged and reuse both arrays; use FireAllEvents",
            &[
                "for i, part in parts do part.CFrame = poses[i] end",
                "while live do part.CFrame *= spin end",
                "for i, part in parts do part:PivotTo(poses[i]) end",
                "left.CFrame = a\n\tright.CFrame = b",
            ][..],
        ),
        (
            "OPT18",
            "write Bone.Transform",
            &[
                "for _, bone in bones do bone.CFrame = pose end",
                "bones[1].Position = offset",
                "bones[1].WorldCFrame = pose",
                "bones[1].WorldPosition += offset",
            ],
        ),
        (
            "OPT18",
            "hoist it out of the loop and reuse it with table.clear",
            &[
                "for i, part in parts do local row = { part, i } end",
                "while live do local seen: Seen = {} end",
            ],
        ),
        (
            "OPT18",
            "make one function outside the loop",
            &[
                "for _, part in parts do run(function() use(part) end) end",
                "for i = 1, 8 do\n\t\tlocal function show() use(i) end\n\t\tshow()\n\tend",
            ],
        ),
        (
            "OPT19",
            "hoist to a module-level constant",
            &["local params = RaycastParams.new()"],
        ),
        (
            "OPT19",
            "once outside the frame",
            &[
                "local root = model:FindFirstChild(\"Root\")",
                "local root = model:FindFirstChildOfClass(\"Part\")",
                "local root = model:FindFirstChildWhichIsA(\"BasePart\")",
                "local root = model:WaitForChild(\"Root\")",
                "local parts = model:GetChildren()",
                "local parts = model:GetDescendants()",
            ],
        ),
        ("OPT28", "Seek only tracks", &["track.TimePosition = time"]),
    ] {
        for body in bodies {
            let report = frame(heartbeat, body);
            assert_eq!(
                report.matches(&format!("|{id}|")).count(),
                1,
                "{body}: {report}"
            );
            assert!(report.contains(said), "{body}: {report}");
        }
    }
    for body in [
        "root.CFrame = pose",
        "model:PivotTo(pose)",
        "for _, bone in bones do bone.Transform = pose end",
        "local camera = workspace.CurrentCamera\n\tcamera.CFrame = a\n\tcamera.CFrame = b",
        "local camera: Camera = view\n\tcamera.CFrame = a\n\tcamera.CFrame = b",
        "for _, grip: Attachment in grips do grip.CFrame = pose end",
        "for i in parts do poses[i] = pose end\n\tworkspace:BulkMoveTo(parts, poses, mode)",
        "for i in parts do\n\t\tlocal pose, size = CFrame.new(i, 0, 0), Vector3.new(i, 0, 0)\n\tend",
        "local row = {}\n\tfor _, part in parts do\n\t\ttable.clear(row)\n\t\trow[1] = part\n\tend",
        "for _, part in parts do run(function() use(parts) end) end",
        "input.Changed:Connect(function() for _, part in parts do local row = { part } end end)",
        "input.Changed:Connect(function() root = model:FindFirstChild(\"Root\") end)",
    ] {
        let report = frame(heartbeat, body);
        assert!(report.is_empty(), "{body}: {report}");
    }
    // A named callback counts on each frame signal and bind. One that runs once does not.
    let lookup = "local root = model:FindFirstChild(\"Root\")";
    for (connect, count) in [
        (
            "local signal = RunService.PreAnimation\nsignal:Connect(update)",
            1,
        ),
        ("RunService:BindToRenderStep(\"Pose\", 1, update)", 1),
        ("RunService:BindToSimulation(update)", 1),
        ("RunService.Heartbeat:Once(update)", 0),
        ("update()", 0),
    ] {
        let report = frame(connect, lookup);
        assert_eq!(
            report.matches("|OPT19|").count(),
            count,
            "{connect}: {report}"
        );
        assert!(count == 1 || report.is_empty(), "{connect}: {report}");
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
    // DATA38 names the stored value, wide shifts and unrounded fractions.
    for (source, said) in [
        ("buffer.writeu8(b, 0, 300)", "300 is stored as 44"),
        ("buffer.writei16(b, 0, 40000)", "40000 is stored as -25536"),
        ("buffer.writebits(b, 0, 4, 18)", "18 is stored as 2"),
        ("buffer.writeu8(b, 0, 2.999)", "integer codec truncates literal"),
        ("local v = bit32.lshift(x, 32)", "bit32.lshift by 32 or more gives 0"),
        ("local v = bit32.rshift(x, 40)", "bit32.rshift by 32 or more gives 0"),
        ("buffer.writei16(b, 0, x / 16)", "integer codec drops a fraction"),
        ("buffer.writei16(b, 0, math.clamp(x * 0.5, 0, 9))", "integer codec drops a fraction"),
        ("buffer.writebits(b, 0, 4, x / 16)", "bit codec drops a fraction"),
    ] {
        let (code, report) = scan(source, "Example", "correctness");
        assert_eq!(code, 0, "{source}: {report}");
        assert_eq!(report.matches("|DATA38|").count(), 1, "{source}: {report}");
        assert!(report.contains(said), "{source}: {report}");
    }
    for source in [
        "buffer.writei16(b, 0, 32767)",
        "local v = bit32.lshift(x, 31) + bit32.rshift(x, n)",
        "buffer.writeu16(b, 0, index * 4)",
        "buffer.writei16(b, 0, math.clamp(math.round(x / 16), 0, 9))",
        "buffer.writeu8(b, 0, math.floor(angle / 6 * 256) % 256)",
        "buffer.writeu8(b, 0, x / 2 // 1)",
        "buffer.writeu8(b, 0, quantize(x / 2))",
        "buffer.writef32(b, 0, x / 16)",
    ] {
        let (code, report) = scan(source, "Example", "correctness");
        assert_eq!(code, 0, "{source}: {report}");
        assert!(!report.contains("DATA38"), "{source}: {report}");
    }
    // REV6 advises sending the used bytes of a module-level scratch buffer.
    let scratch = "local scratch = buffer.create(64)\n";
    let whole = format!("{scratch}remote:FireAllClients(scratch)\nremote:FireClient(player, scratch)");
    let (code, report) = scan(&whole, "Feature", "replication");
    assert_eq!(code, 0, "{report}");
    assert_eq!(report.matches("|REV6|").count(), 2, "{report}");
    assert!(report.contains("Copy the used bytes"), "{report}");
    let used = format!(
        "{scratch}local function flush(used)\n\tlocal out = buffer.create(used)\n\tbuffer.copy(out, 0, scratch, 0, used)\n\tremote:FireAllClients(out)\nend"
    );
    let (code, report) = scan(&used, "Feature", "replication");
    assert_eq!(code, 0, "{report}");
    assert!(!report.contains("REV6"), "{report}");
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
        "WRIT49", "WRIT52", "WRIT53", "WRIT54", "WRIT55", "WRIT56", "WRIT57", "WRIT59", "WRIT60",
        "WRIT61", "WRIT62", "WRIT63",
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

    // Of two late requires, only the local without a written type is reported.
    let both = "local Effects: any = nil\nlocal Sounds = nil\n\nconst m = {}\n\n-- publics\nfunction m:Start(): ()\n\tEffects = require(script.Effects)\n\tSounds = require(script.Sounds)\n\tconsume(Effects, Sounds)\nend\n\nreturn m\n";
    let (_, rendered) = scan(both, "ReplicatedStorage/Cyclic", "style");
    let found: Vec<_> = rendered.lines().filter(|line| line.contains("|WRIT35|")).collect();
    assert_eq!(found.len(), 1, "{rendered}");
    assert!(found[0].starts_with("2|") && found[0].contains("Sounds"), "{rendered}");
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
