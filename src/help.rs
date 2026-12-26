//! Help for every command: `--help` prints the usage, flags and one example of the deepest
//! command named before it. The usage lines in `FAMILIES` decide which commands and flags exist;
//! the entries here add their meanings.
use crate::FAMILIES;
use std::ffi::OsString;

/// A flag as typed and what it does.
type Flag = (&'static str, &'static str);

/// What the usage lines leave unsaid about one command. An entry counts only while a usage line
/// names its command or stands for it.
struct Command {
    path: &'static str,
    about: &'static str,
    /// Flags of its usage lines. One that they drop no longer shows.
    flags: &'static [Flag],
    /// Flags that its usage lines leave out.
    more: &'static [Flag],
    example: &'static str,
}

const STUDIO_ID: Flag = (
    "--studio-id <id>",
    "Id of the open Studio. `--place <Name>` finds it from the AGENTS.md places instead.",
);
const OPEN_STUDIO: Flag = (
    "--studio-id <id>",
    "Id of the open Studio. Needed when several are open.",
);
const RUN_IN: Flag = (
    "--studio-id <id>",
    "Window to act in, printing its reply. Repeat for more. `--place <Name>` finds it instead. Without one, print the Luau.",
);
const EDIT_TAG: Flag = (
    "--tag <edit tag>",
    "The Edit window's tag, from `studio sessions`. `--place <Name>` finds it instead.",
);
const TAGS: Flag = (
    "--tag <tag>",
    "Window tag, from `studio sessions`. An Edit tag stands for the test it runs. Repeat for more.",
);
const IN_PLACE_OF_TAG: Flag = (
    "--studio-id <id>",
    "Studio id in place of a tag. `--place <Name>` finds it instead.",
);
const TEST_SIDE: Flag = (
    "--side <side>",
    "Edit, Server or Client. Default: Server in a test, else Edit.",
);
const SCREEN_ID: Flag = ("--studio-id <id>", "Id of the window, from `studio sessions`.");
const SCREEN_WINDOW: Flag = (
    "--window <name>",
    "Open built-in window, such as Explorer, in place of a view.",
);
const PLACE: Flag = ("--place <name>", "Place name from the AGENTS.md places block.");
const SIDE: Flag = ("--side <side>", "Datamodel of the running playtest: Server or Client.");
const RELOAD_SESSION: Flag = (
    "--session <id>",
    "Bridge id for this playtest: 1-48 letters, digits, underscores or hyphens.",
);
const TARGET: Flag = (
    "--path <json>",
    "Target script as a JSON array of instance names, or - for stdin.",
);
const DIGEST: Flag = (
    "--expected-digest <digest>",
    "Digest the stored source must still have, from `studio source snapshot`.",
);
const PAIRS: Flag = (
    "--pairs <json|->",
    "JSON array of {\"find\", \"replace\"} objects, applied in order.",
);
const REVISION: Flag = ("--revision <n>", "The target's current revision, from `reload status`.");
const METHOD: Flag = ("--method <name>", "Call module:name(...).");
const FUNCTION: Flag = ("--function <name>", "Call module.name(...).");
const CALL_ARGS: Flag = ("--args <json|->", "Call arguments as a JSON array, or - for stdin.");
const CALL_WAIT: Flag = (
    "--wait <seconds>",
    "Time to wait for the call to end, 0 to 30. Default 5.",
);
const PATCH_WAIT: Flag = (
    "--wait <seconds>",
    "Time to wait for the change to finish, 0 to 30. Default 10.",
);
const OWNER: Flag = (
    "--owner <id>",
    "Lease owner. Default: CODEX_THREAD_ID, then CLAUDE_CODE_SESSION_ID.",
);
const LEASE: Flag = ("--lease <n>", "Lease token that `coord begin` returned.");
const SCOPE: Flag = ("--path <path>", "Project-relative file or folder scope. Repeat for more.");
const SCOPE_PLACE: Flag = ("--place-id <id>", "PlaceId that the --instance scopes belong to.");
const SCOPE_INSTANCE: Flag = (
    "--instance <path>",
    "Instance-path scope in that place, shared by every project that names it. Repeat for more.",
);
const INSTALL: Flag = ("--install", "Write the profile. Without it, print whether it is present.");
const RELINK: Flag = ("--relink", "Run project setup again from the saved manifest.");
const LABEL: Flag = ("--label <text>", "Checkpoint name: 1-64 letters, digits, - _ or a dot.");
const DECODE_SCRIPT: Flag = ("--script <name>", "Test script name printed in the buffer.");
const QUERY_ARGS: Flag = ("--args <json>", "The query's input as a JSON object.");

const COMMANDS: &[Command] = &[
    Command {
        path: "api",
        about: "Look up Roblox API access, docs and engine behavior.",
        flags: &[
            ("--json", "Print the records as JSON."),
            ("--all", "Also list the members that game code cannot read."),
            ("--sync", "Refresh the API and documentation caches over the network."),
            ("--emit-globals", "Write the API globals cache for style checks."),
            ("--check-overlay", "List house notes whose class or member left the dump. Exit 2 when one did."),
        ],
        more: &[],
        example: "harness api access Humanoid.Health",
    },
    Command {
        path: "types write",
        about: "Create, update, move or delete types and paired data in one Studio batch.",
        flags: &[
            ("--request <json|->", "JSON request, or - for stdin."),
            ("--request-file <file>", "Read the request from a project file."),
            STUDIO_ID,
        ],
        more: &[
            ("--operation <json>", "One operation as JSON. Repeat for more."),
            ("--parent <path>", "Instance path of an owned destination."),
        ],
        example: "harness types write --request-file request.json --studio-id 1a2b",
    },
    Command {
        path: "data-write",
        about: "Edit one paired PlayerData default and development value.",
        flags: &[
            ("--default <literal>", "Luau literal for the Default module."),
            ("--dev <literal>", "Luau literal for the Development module."),
            STUDIO_ID,
        ],
        more: &[],
        example: "harness data-write Coins.Amount --default 0 --dev 100 --studio-id 1a2b",
    },
    Command {
        path: "check studio",
        about: "Check Studio scripts: type errors, lints and rule findings.",
        flags: &[
            ("--changed", "Check the script a multi_edit hook event on stdin names."),
            STUDIO_ID,
            ("--path <instance path>", "Script to check, or a container for every script under it. Repeat for more."),
            ("--only <families>", "Comma list of correctness, replication, style, performance, modules. Default: the first four."),
            ("--summary", "Leave out the finding rows. With --json, print counts per script."),
            ("--json", "Print the whole report as JSON."),
            ("--new-only", "With --json: only findings added since the session baseline."),
            ("--invariants <json|file|->", "Check mode, Enabled and property values, counts and absent names from a JSON object: inline, a project file, or - for stdin."),
        ],
        more: &[
            PLACE,
        ],
        example: "harness check studio --studio-id 1a2b --path ServerScriptService/Services/Shop",
    },
    Command {
        path: "check style",
        about: "Run the style family on Studio scripts and optionally repair them.",
        flags: &[
            ("--fix", "Apply the available repairs in one batch commit."),
            STUDIO_ID,
            ("--path <instance path>", "Script to check, or a container for every script under it. Repeat for more."),
        ],
        more: &[
            ("--now <epoch>", "Time in seconds to judge dated comments by."),
        ],
        example: "harness check style --fix --studio-id 1a2b --path ServerScriptService/Services/Shop",
    },
    Command {
        path: "check project",
        about: "Check the manifest, guidance files, session-start record and each open mapped place.",
        flags: &[
            OPEN_STUDIO,
        ],
        more: &[],
        example: "harness check project",
    },
    Command {
        path: "check harness",
        about: "Run the harness regression cases.",
        flags: &[
            ("--list", "List case names without running them."),
            ("--case <match>", "Run cases whose name contains the text, ignoring case. Repeat for more."),
        ],
        more: &[],
        example: "harness check harness --case lease",
    },
    Command {
        path: "docs tools",
        about: "Write the harness entries of TOOLS.md.",
        flags: &[
            ("--check", "Exit 2 when the file differs, and write nothing."),
        ],
        more: &[],
        example: "harness docs tools --check",
    },
    Command {
        path: "inspect diff",
        about: "Compare files, Studio scripts or Studio drafts and print hunks as JSON.",
        flags: &[
            ("--path <path>", "Repository path, or instance path with --drafts. Repeat for more."),
            ("--overlap", "Compare the paths across local worktrees. A scan stops at 20 seconds or 20 peers; skipped coverage reads unknown."),
            ("--studio", "Compare a place's scripts with the session or lease baseline."),
            ("--drafts", "With --studio: compare editor drafts with stored source."),
            ("--place <name>", "Place name from the AGENTS.md places block. Needed when several are mapped."),
            ("--key <owner>", "Baseline to use: a `coord begin` owner. Default: this session."),
            ("--left <file|rev:path>", "Left side: a project file or a Git blob."),
            ("--right <file|rev:path>", "Right side: a project file or a Git blob."),
            ("--tokens", "Compare Luau tokens, ignoring layout and comments."),
        ],
        more: &[
            ("--base <rev>", "Commit to compare files with. Default HEAD."),
            ("--max-chars <n>", "Source characters to print. Put it before `diff`. Default 12000."),
            ("--since <pack>", "Show only what changed after a saved pack. Put it before `diff`."),
            ("--no-cache", "Save no pack. Put it before `diff`."),
        ],
        example: "harness inspect diff --studio --drafts --place Game",
    },
    Command {
        path: "inspect session",
        about: "Audit a project's agent sessions into <stem>.json and <stem>.md.",
        flags: &[
            ("--project <project>", "Project whose sessions to read."),
            ("--output <stem>", "Output path without an extension."),
        ],
        more: &[
            ("--codex-home <folder>", "Codex home folder. Default ~/.codex."),
        ],
        example: "harness inspect session --project . --output .harness/reports/session",
    },
    Command {
        path: "coord begin",
        about: "Reserve scopes and print a lease token. A repeat renews it; changed scopes replace it.",
        flags: &[
            OWNER,
            ("--parent <id>", "Owner whose end also ends this lease."),
            SCOPE,
            SCOPE_PLACE,
            SCOPE_INSTANCE,
            ("--drive", "Reserve the right to drive Studio: play, input, opening and closing places."),
            ("--wait <seconds>", "Time to wait in line for a busy --drive, 0 to 3600. Default 0."),
        ],
        more: &[
            ("--ttl <seconds>", "Time until renewal is due, 30 to 3600. Default 300."),
            ("--pid <pid>", "Process whose death releases the lease."),
        ],
        example: "harness coord begin --owner agent-1 --path src/shop",
    },
    Command {
        path: "coord check",
        about: "Renew a lease, or list the owners that hold the named scopes.",
        flags: &[
            OWNER,
            LEASE,
            SCOPE,
            ("--overlap", "Also compare the paths across local worktrees."),
        ],
        more: &[
            SCOPE_PLACE,
            SCOPE_INSTANCE,
            ("--drive", "Check the Studio drive scope."),
            ("--ttl <seconds>", "Time a renewal adds at least, 30 to 3600. Default 300. A longer lease keeps its end."),
            ("--base <rev>", "Commit for --overlap. Default HEAD."),
        ],
        example: "harness coord check --path src/shop",
    },
    Command {
        path: "coord end",
        about: "Release a lease.",
        flags: &[
            OWNER,
            LEASE,
        ],
        more: &[],
        example: "harness coord end --owner agent-1 --lease 3",
    },
    Command {
        path: "profile luau",
        about: "Print Script Profiler capture Luau.",
        flags: &[
            ("--emit-harness <side>", "server, client or both."),
            ("--seconds <n>", "Capture length. Default 3."),
            ("--frequency <hz>", "Samples per second, 1 to 10000. Default 1000."),
        ],
        more: &[],
        example: "harness profile luau --emit-harness server --seconds 5",
    },
    Command {
        path: "studio source snapshot",
        about: "Return each script's stored and editor digests, and whether they match.",
        flags: &[
            ("--side <side>", "Datamodel: Edit, Server or Client."),
            ("--path <json>", "Script as a JSON array of instance names, or - for stdin. Repeat for more."),
            RUN_IN,
        ],
        more: &[],
        example: "harness studio source snapshot --side Edit --path '[\"ServerScriptService\",\"Main\"]' --studio-id 1a2b",
    },
    Command {
        path: "studio source run",
        about: "Call a module function in stopped Edit, from the text the editor shows. Drafts of the modules it requires count too.",
        flags: &[
            TARGET,
            METHOD,
            FUNCTION,
            CALL_ARGS,
            RUN_IN,
        ],
        more: &[],
        example: "harness studio source run --path '[\"ReplicatedStorage\",\"Modules\",\"Prices\"]' --function GetPrice --args '[\"Sword\"]' --studio-id 1a2b",
    },
    Command {
        path: "studio source persist",
        about: "Write accepted source in stopped Edit in one commit, then check the script.",
        flags: &[
            STUDIO_ID,
            TARGET,
            DIGEST,
            ("--source <text|->", "The whole new source, or - for stdin."),
            PAIRS,
        ],
        more: &[],
        example: "harness studio source persist --studio-id 1a2b --path '[\"ServerScriptService\",\"Main\"]' --expected-digest fnv1a32:0a1b2c3d:120 --pairs -",
    },
    Command {
        path: "studio reload bootstrap",
        about: "Create the hot reload bridge on one side and wait until it is ready.",
        flags: &[
            SIDE,
            RELOAD_SESSION,
            RUN_IN,
        ],
        more: &[
            ("--wait <seconds>", "Time to wait until the bridge is ready, 0 to 30. Default 5."),
        ],
        example: "harness studio reload bootstrap --side Server --session run1 --studio-id 1a2b",
    },
    Command {
        path: "studio reload status",
        about: "Report the bridge, or one target's mode, revision and undo state.",
        flags: &[
            SIDE,
            RELOAD_SESSION,
            RUN_IN,
        ],
        more: &[
            ("--path <json>", "Patch target to report, as a JSON array of instance names. Without it, report the bridge."),
        ],
        example: "harness studio reload status --side Server --session run1 --studio-id 1a2b",
    },
    Command {
        path: "studio reload patch",
        about: "Patch a live module and wait for the outcome.",
        flags: &[
            SIDE,
            RELOAD_SESSION,
            RUN_IN,
        ],
        more: &[
            TARGET,
            ("--mode <flat|singleton>", "flat replaces a flat export table; singleton rebinds functions. Default flat. A target keeps the mode of its first patch."),
            ("--source <text|->", "flat: the whole candidate source, or - for stdin."),
            PAIRS,
            DIGEST,
            REVISION,
            ("--audited", "State that the module and its callers were reviewed."),
            PATCH_WAIT,
        ],
        example: "harness studio reload patch --side Server --session run1 --studio-id 1a2b --mode singleton --path '[\"ServerScriptService\",\"Services\",\"Shop\"]' --pairs - --expected-digest fnv1a32:0a1b2c3d:120 --revision 0 --audited",
    },
    Command {
        path: "studio reload undo",
        about: "Undo a target's last patch and wait for the outcome.",
        flags: &[
            SIDE,
            RELOAD_SESSION,
            RUN_IN,
        ],
        more: &[
            TARGET,
            REVISION,
            PATCH_WAIT,
        ],
        example: "harness studio reload undo --side Server --session run1 --studio-id 1a2b --path '[\"ServerScriptService\",\"Services\",\"Shop\"]' --revision 1",
    },
    Command {
        path: "studio reload invoke",
        about: "Call a function on the live module and return its values, or collect a call that was still running. Instances return their full name and class; tables stop at depth 4 and 64 entries. The bridge keeps its last 24 calls.",
        flags: &[
            SIDE,
            RELOAD_SESSION,
            RUN_IN,
            TARGET,
            METHOD,
            FUNCTION,
            CALL_ARGS,
            ("--request <id>", "Collect this running call instead: the RequestId that invoke or run returned."),
            CALL_WAIT,
        ],
        more: &[],
        example: "harness studio reload invoke --side Server --session run1 --studio-id 1a2b --path '[\"ServerScriptService\",\"Services\",\"Shop\"]' --method GetStock --args '[\"Sword\"]'",
    },
    Command {
        path: "studio reload run",
        about: "Run your own Luau files in the bridge's VM, where they can require live modules, and return their values.",
        flags: &[
            SIDE,
            RELOAD_SESSION,
            RUN_IN,
            ("--file <path>", "Project-relative .luau file in a dot folder. Repeat to join files in order."),
            ("--config <json|->", "JSON that the files read as Config, or - for stdin. Default {}."),
            CALL_WAIT,
        ],
        more: &[],
        example: "harness studio reload run --side Server --session run1 --studio-id 1a2b --file .harness/probes/stock.luau --config '{\"item\": \"Sword\"}'",
    },
    Command {
        path: "studio reload gui",
        about: "List the buttons and text boxes a client's player can click, and where. Takes --side Client. Input points leave out the top inset that Screenshot points include; a covering object is not checked.",
        flags: &[
            SIDE,
            RELOAD_SESSION,
            RUN_IN,
        ],
        more: &[
            ("--filter <text>", "Show only objects whose text or path holds this, in any case."),
            ("--offset <n>", "Objects to skip: the last page's Next. Default 0."),
            ("--limit <n>", "Objects per page, 1 to 200. Default 50."),
        ],
        example: "harness studio reload gui --side Client --session run1 --studio-id 1a2b --filter Buy",
    },
    Command {
        path: "studio reload watch",
        about: "Record an instance's signals and changes, or read the record. One bridge holds 512 events and counts the ones it drops.",
        flags: &[
            SIDE,
            RELOAD_SESSION,
            RUN_IN,
        ],
        more: &[
            ("--path <json>", "Instance to record, as a JSON array of names, or - for stdin. Without it, read the record."),
            ("--signal <name>", "Signal to record. Repeat for more."),
            ("--property <name>", "Property whose changes to record. Repeat for more."),
            ("--attribute <name>", "Attribute whose changes to record. Repeat for more."),
            ("--since <n>", "Read events after this index: the last page's Next."),
            ("--limit <n>", "Events per page, 1 to 200. Default 100."),
            ("--stop", "Disconnect every listener, then read the record."),
        ],
        example: "harness studio reload watch --side Server --session run1 --studio-id 1a2b --path '[\"Workspace\",\"Door\"]' --signal Touched --attribute Open",
    },
    Command {
        path: "studio output",
        about: "Save each window's console text to a folder, or decode one complete test buffer.",
        flags: &[
            ("--studio-id <id>", "Studio to read. `--place <Name>` finds it instead."),
            ("--side <side>", "Decoding: SERVER or CLIENT, the side that printed the run. With --out: Server, Client or Edit. Default: every window of the test."),
            DECODE_SCRIPT,
            ("--run <id>", "Run ID printed in the buffer. Goes with --side and --script."),
            ("--wait <seconds>", "Time to wait for the complete run, 0 to 300. Default 0."),
            TAGS,
            ("--out <folder>", "Project-relative folder in a dot folder. Each window gets its own console.log there, with the last 20,000 characters of its console."),
        ],
        more: &[
            ("--input <log>", "Read a saved log instead of a Studio. Studio's own log file holds the lines its console dropped."),
            ("--since <snapshot>", "Keep output from an earlier snapshot across log rotation."),
            ("--contains <marker>", "Show only lines with this text. Repeat for more."),
            ("--tail <n>", "Lines to show, 1 to 1000. Default 40."),
            ("--max-chars <n>", "Characters to show, 1 to 100000. Default 8000."),
            ("--scope <name>", "Name for an --input log's snapshots. Default: its path."),
        ],
        example: "harness studio output --tag edit-7KQ2 --out .harness/captures/shop",
    },
    Command {
        path: "studio artifact",
        about: "Save an instance's attributes from each window to a folder, or one TestSupport artifact, up to 16 MiB, to a file.",
        flags: &[
            TAGS,
            ("--path <path>", "Instance that holds the attributes: a / path or a JSON array of names."),
            ("--attribute <name>", "Attribute to save. Repeat for more."),
            ("--all", "Save every attribute of the instance and its descendants."),
            ("--out <folder|file>", "With --path: a project-relative folder in a dot folder. With --driver: the file to write."),
            TEST_SIDE,
            STUDIO_ID,
            ("--driver <path>", "Instance path of the test driver or run folder that published the artifact."),
            ("--run <id>", "Run ID that published it. Goes with --driver."),
        ],
        more: &[],
        example: "harness studio artifact --tag edit-7KQ2 --path ReplicatedStorage/Report --attribute Summary --out .harness/captures/shop",
    },
    Command {
        path: "studio boot",
        about: "Check a place's types, then playtest it and report boot errors.",
        flags: &[
            ("--place <name>", "Place name from the AGENTS.md places block. Default: the open mapped place."),
            ("--play-seconds <n>", "Playtest length. Default 12."),
            ("--console-log <file>", "Judge a saved console log instead of playing."),
        ],
        more: &[
            ("--session <id>", "Name to hold the place lock under. Default local."),
        ],
        example: "harness studio boot --place Game",
    },
    Command {
        path: "studio map",
        about: "Record the open Studio's PlaceId under a manifest place name in AGENTS.md.",
        flags: &[
            OPEN_STUDIO,
        ],
        more: &[],
        example: "harness studio map Game",
    },
    Command {
        path: "studio census",
        about: "Scan the place's own scripts for :Destroy() and :Clone() on large models.",
        flags: &[
            STUDIO_ID,
        ],
        more: &[
            ("--session <id>", "Name to hold the place lock under. Default local."),
        ],
        example: "harness studio census --studio-id 1a2b",
    },
    Command {
        path: "studio clean",
        about: "Find leftover test rigs in the open mapped place.",
        flags: &[
            ("--delete", "Delete what the scan finds."),
        ],
        more: &[
            ("--session <id>", "Name to hold the place lock under. Default local."),
        ],
        example: "harness studio clean",
    },
    Command {
        path: "studio organize",
        about: "Build a place's folders, entry scripts, frames and attributes from manifest.json in one commit, then push the selected assets. The Studio must hold the cloud-saved place that AGENTS.md maps. Reruns change nothing.",
        flags: &[
            ("--place <name>", "Place name from the AGENTS.md places block."),
            OPEN_STUDIO,
        ],
        more: &[],
        example: "harness studio organize --place Game",
    },
    Command {
        path: "studio session start",
        about: "Start a test, with one LIVE pair or none, and wait for every player. With clients, about one launch in four hangs or loses a client; a hung start is relaunched once.",
        flags: &[
            EDIT_TAG,
            ("--clients <n>", "Test clients, 0 to 8. With 0 the Edit window runs the server alone."),
            ("--enable <LIVE name>", "The one LIVE pair to enable. Without it, every LIVE script is off."),
            ("--args <json>", "Test arguments as a JSON object."),
            ("--timeout <s>", "Time to wait for every player before a relaunch. Default 90. Keep it above 30: a new window can look unresponsive for up to 30 s and still run."),
        ],
        more: &[
            ("--settle <s>", "Time to wait before the one relaunch. Default 20."),
            ("--wait <s>", "Time to wait in line for the drive lease, 0 to 3600. Default 0."),
            OWNER,
            LEASE,
        ],
        example: "harness studio session start --tag edit-7KQ2 --clients 2 --enable LIVE.Shop",
    },
    Command {
        path: "studio session keepalive",
        about: "Poke each window of a running test until the time is up or the test ends.",
        flags: &[
            ("--tag <tag>", "Tag of the Edit window or any window of its test, from `studio sessions`."),
            ("--for <s>", "Time to keep going. Default 0: one round."),
        ],
        more: &[
            IN_PLACE_OF_TAG,
            ("--interval <s>", "Time between rounds, 10 to 15. Default 12."),
            OWNER,
            LEASE,
        ],
        example: "harness studio session keepalive --tag edit-7KQ2 --for 120",
    },
    Command {
        path: "studio session network",
        about: "Set the network conditions of a test's clients and wait for the ping to settle. Without values, read them.",
        flags: &[
            TAGS,
            ("--delay <ms>", "Delay added each way, 0 to 500, the most Studio takes; the ping grows by twice as much. Giving one of --delay, --jitter and --loss sets the others to 0."),
            ("--jitter <ms>", "How much the delay varies each way, 0 to 1000."),
            ("--loss <percent>", "Packets dropped each way, 0 to 0.5 percent."),
            ("--reset", "Put back what each client had before its first change."),
        ],
        more: &[
            IN_PLACE_OF_TAG,
            ("--settle <s>", "Time the ping may take to settle. Default 30."),
        ],
        example: "harness studio session network --tag edit-7KQ2 --delay 100 --jitter 20",
    },
    Command {
        path: "studio session end",
        about: "End the test, reset its network conditions and restore the recorded Enabled flags.",
        flags: &[
            EDIT_TAG,
            ("--live-off", "Leave every LIVE script off, also those that were on before the test. Works without a session."),
        ],
        more: &[
            ("--timeout <s>", "Time to wait for the test windows and their processes to close. Default 30."),
            OWNER,
            LEASE,
        ],
        example: "harness studio session end --tag edit-7KQ2",
    },
    Command {
        path: "studio wait",
        about: "Wait until an instance has an attribute in every named window. Exit 2 on an error, a timeout or a closed window.",
        flags: &[
            TAGS,
            ("--path <path>", "Instance path: a / path or a JSON array of names."),
            ("--timeout <s>", "Time to wait in all."),
            ("--attribute <name>", "Attribute that ends the wait; false counts as not set. Default Done."),
            TEST_SIDE,
        ],
        more: &[
            IN_PLACE_OF_TAG,
            ("--error-attribute <name>", "Attribute that ends the wait with exit 2 and its text. Default Error."),
            ("--progress-attribute <name>", "Attribute to print on each change. Default Progress."),
        ],
        example: "harness studio wait --tag edit-7KQ2 --path ServerScriptService/Tests/LIVE.Shop --timeout 60",
    },
    Command {
        path: "studio sessions",
        about: "List the open Studio windows with their tags, roles and Studio ids.",
        flags: &[
            ("--end <edit tag>", "Stop the test server and clients of this Edit window."),
        ],
        more: &[],
        example: "harness studio sessions --end edit-7KQ2",
    },
    Command {
        path: "studio window",
        about: "Resize a Studio window (macOS).",
        flags: &[
            ("--tag <tag>", "The window's tag, from `studio sessions`."),
            ("--size <W>x<H>", "New size, 200 to 8192 pixels a side. A client's 3D view is about 396 points narrower and 294 shorter than its window, measured on macOS in one panel layout."),
        ],
        more: &[],
        example: "harness studio window --tag client-M4XD --size 1280x720",
    },
    Command {
        path: "studio screen state",
        about: "Print whether the Mac's screen is locked or unlocked.",
        flags: &[],
        more: &[],
        example: "harness studio screen state",
    },
    Command {
        path: "studio screen capture",
        about: "Save one picture of the view Studio shows, or of an open built-in window.",
        flags: &[
            SCREEN_ID,
            ("--side <Client|Edit>", "View to save: a running client's, or the Edit view."),
            SCREEN_WINDOW,
            ("--out <file>", "Project-relative file in a dot folder: .jpg for a view, .png for a window."),
        ],
        more: &[],
        example: "harness studio screen capture --studio-id 1a2b --side Client --out .harness/captures/view.jpg",
    },
    Command {
        path: "studio screen click",
        about: "Left-click a running client's view or an open built-in window. Takes or renews the Studio drive lease.",
        flags: &[
            SCREEN_ID,
            ("--side Client", "Act in a running client's view."),
            SCREEN_WINDOW,
            ("--path <path>", "GuiObject to click at its center, such as LocalPlayer.PlayerGui.Shop.Buy. Not with --window."),
            ("--x <n>", "Horizontal position in the picture's pixels. Goes with --y."),
            ("--y <n>", "Vertical position in the picture's pixels. In a view, subtract the top bar inset."),
            OWNER,
            LEASE,
        ],
        more: &[],
        example: "harness studio screen click --studio-id 1a2b --side Client --path LocalPlayer.PlayerGui.Shop.Buy",
    },
    Command {
        path: "studio screen press",
        about: "Press and release one key in a running client. Takes or renews the Studio drive lease.",
        flags: &[
            SCREEN_ID,
            ("--side Client", "Act in a running client's view."),
            ("--key <KeyCode>", "Enum.KeyCode name, such as K or Space. A gamepad key such as DPadUp reaches the game as Keyboard input."),
            OWNER,
            LEASE,
        ],
        more: &[],
        example: "harness studio screen press --studio-id 1a2b --side Client --key Space",
    },
    Command {
        path: "studio backup",
        about: "Clone instances into ServerStorage/HarnessBackups/<label>.",
        flags: &[
            LABEL,
            STUDIO_ID,
        ],
        more: &[],
        example: "harness studio backup ServerScriptService/Services/Shop --label before-split --studio-id 1a2b",
    },
    Command {
        path: "studio checkpoint save",
        about: "Save copies of instances under a label.",
        flags: &[
            LABEL,
            ("--path <path>", "Instance to copy. Repeat for more."),
            STUDIO_ID,
        ],
        more: &[],
        example: "harness studio checkpoint save --label before-split --path ServerScriptService/Services/Shop --studio-id 1a2b",
    },
    Command {
        path: "studio checkpoint restore",
        about: "Write a checkpoint's scripts back in one batch.",
        flags: &[
            LABEL,
            STUDIO_ID,
        ],
        more: &[],
        example: "harness studio checkpoint restore --label before-split --studio-id 1a2b",
    },
    Command {
        path: "studio checkpoint compare",
        about: "Compare live scripts with a checkpoint by digest.",
        flags: &[
            LABEL,
            STUDIO_ID,
        ],
        more: &[],
        example: "harness studio checkpoint compare --label before-split --studio-id 1a2b",
    },
    Command {
        path: "studio models push",
        about: "Insert a script-free .rbxm in stopped Edit.",
        flags: &[
            ("--parent <path>", "Instance path to insert it under."),
            ("--replace", "Swap an existing child of the same name."),
            STUDIO_ID,
        ],
        more: &[],
        example: "harness studio models push .harness/models/Crate.rbxm --parent ReplicatedStorage/Assets --studio-id 1a2b",
    },
    Command {
        path: "studio models pull",
        about: "Save a script-free instance as .rbxm.",
        flags: &[
            ("--out <file.rbxm>", "Project-relative file in a dot folder."),
            STUDIO_ID,
        ],
        more: &[],
        example: "harness studio models pull ReplicatedStorage/Assets/Crate --out .harness/models/Crate.rbxm --studio-id 1a2b",
    },
    Command {
        path: "studio attributes audit",
        about: "Count attribute names under roots and say which ones scripts mention.",
        flags: &[
            ("--path <path>", "Root instance. Repeat for more."),
            STUDIO_ID,
        ],
        more: &[],
        example: "harness studio attributes audit --path Workspace/Map --studio-id 1a2b",
    },
    Command {
        path: "studio attributes remove",
        about: "Remove attribute names that no script mentions.",
        flags: &[
            ("--unread", "Required: remove only names no script mentions."),
            ("--path <path>", "Root instance. Repeat for more."),
            ("--keep <name>", "Name to keep even when unread. Repeat for more."),
            STUDIO_ID,
        ],
        more: &[
            ("--allow-dynamic", "Proceed although a script calls GetAttributes()."),
            ("--dry-run", "Print the plan and write nothing."),
        ],
        example: "harness studio attributes remove --unread --dry-run --path Workspace/Map --studio-id 1a2b",
    },
    Command {
        path: "packages list",
        about: "Print each harness package's name, source path and default parent, then the Jest set.",
        flags: &[],
        more: &[],
        example: "harness packages list",
    },
    Command {
        path: "packages push",
        about: "Build a package in memory, send it to stopped Edit, check digests and parent it. Jest names the bundled Jest packages and TestSupport together.",
        flags: &[
            ("--all", "Push every package and TestSupport to its default parent."),
            ("--git <rev>:<dir>", "Push a folder or script as committed at that revision. Needs --parent."),
            ("--parent <path>", "Instance path to parent one package under. Default: the package's own."),
            ("--replace", "Swap an existing instance of the same name."),
            STUDIO_ID,
        ],
        more: &[],
        example: "harness packages push Jest --studio-id 1a2b",
    },
    Command {
        path: "packages remove",
        about: "Remove packages that the harness pushed, found by their HarnessPackage attribute, in one undo step. Jest names the whole Jest set.",
        flags: &[
            ("--all", "Remove every root that carries the HarnessPackage attribute."),
            ("--studio-id <id>", "Id of the open Studio."),
            ("--parent <path>", "Instance path of the package's parent, when several roots carry its name."),
        ],
        more: &[],
        example: "harness packages remove Jest --studio-id 1a2b",
    },
    Command {
        path: "packages record",
        about: "Store each package root's PackageId, version and digest in manifest.json. Run it after each Convert to Package or Publish to Package. Exits 2 when a root has no PackageLink or is refused.",
        flags: &[
            PLACE,
            OPEN_STUDIO,
            ("--replace-id", "Accept a root that links a different PackageId."),
        ],
        more: &[],
        example: "harness packages record --place Game",
    },
    Command {
        path: "packages status",
        about: "Compare each open mapped place's package roots with manifest.json and name the Studio step that fixes each. Exits 2 unless every checked root is current.",
        flags: &[
            PLACE,
            ("--all", "Check every open mapped place."),
            OPEN_STUDIO,
        ],
        more: &[],
        example: "harness packages status --place Game",
    },
    Command {
        path: "scaffold project status",
        about: "Print the recorded answers and the missing ones.",
        flags: &[],
        more: &[],
        example: "harness scaffold project status",
    },
    Command {
        path: "scaffold project answer",
        about: "Record one new-game answer: gameplay, places, services, controllers, assets or harness.",
        flags: &[],
        more: &[],
        example: "harness scaffold project answer places Lobby, Match",
    },
    Command {
        path: "scaffold project emit",
        about: "Write manifest.json and the guidance files for a new project.",
        flags: &[],
        more: &[],
        example: "harness scaffold project emit",
    },
    Command {
        path: "scaffold dependency status",
        about: "Report whether the rblx-harness submodule is ready.",
        flags: &[],
        more: &[],
        example: "harness scaffold dependency status",
    },
    Command {
        path: "scaffold dependency init",
        about: "Initialize the registered rblx-harness submodule.",
        flags: &[],
        more: &[],
        example: "harness scaffold dependency init",
    },
    Command {
        path: "scaffold dependency setup",
        about: "Add rblx-harness to the project as a Git submodule.",
        flags: &[],
        more: &[
            ("--yes", "Consent to the change. Without it, print what it adds and exit 3."),
        ],
        example: "harness scaffold dependency setup --yes",
    },
    Command {
        path: "scaffold module",
        about: "Create a disabled test driver in Studio and push TestSupport when absent. LIVE creates a server and client pair.",
        flags: &[
            ("--test <Mode>.<Name>", "Driver name. Modes are Fix, Diagnose, Measure and LIVE."),
            PLACE,
            ("--studio-id <id>", "Id of the open Studio that holds the place."),
            ("--side <server|client>", "Side of the driver. Omit it for LIVE."),
        ],
        more: &[],
        example: "harness scaffold module --test LIVE.Shop --place Game --studio-id 1a2b",
    },
    Command {
        path: "setup",
        about: "Install harness rules, indexes and MCP registration into a project or this checkout.",
        flags: &[
            ("--project <project>", "Project folder to set up."),
            ("--from-state", "Use the project's saved manifest.json."),
            ("--manifest <file>", "Use this manifest file."),
            ("--harness", "Set up this harness checkout instead of a project."),
        ],
        more: &[],
        example: "harness setup --project . --from-state",
    },
    Command {
        path: "setup permissions",
        about: "Install or check the optional Claude Code permission profile.",
        flags: &[
            INSTALL,
            RELINK,
        ],
        more: &[],
        example: "harness setup permissions --install",
    },
    Command {
        path: "setup codex-permissions",
        about: "Install or check the optional Codex permission profile.",
        flags: &[],
        more: &[
            INSTALL,
            RELINK,
        ],
        example: "harness setup codex-permissions --install",
    },
    Command {
        path: "hook coord",
        about: "Release a finished agent's leases. Reads a SubagentStop or SessionEnd event from stdin.",
        flags: &[],
        more: &[],
        example: "harness hook coord < event.json",
    },
    Command {
        path: "hook session-start",
        about: "Check the installed luau-lsp files, broker, places and hooks, and print one line each.",
        flags: &[],
        more: &[],
        example: "harness hook session-start",
    },
    Command {
        path: "hook pre-commit",
        about: "Reject script, model and place files in the staged changes.",
        flags: &[],
        more: &[],
        example: "harness hook pre-commit",
    },
    Command {
        path: "hook spill-guard",
        about: "Keep Studio script text out of spill files. Reads a PreToolUse or PostToolUse event from stdin.",
        flags: &[
            ("--mcp-cmd <cmd>", "Command that starts the Studio connector."),
        ],
        more: &[],
        example: "harness hook spill-guard < event.json",
    },
    Command {
        path: "hook drive",
        about: "Hold the Studio drive lease for the calling agent. Reads a PreToolUse event from stdin.",
        flags: &[],
        more: &[],
        example: "harness hook drive < event.json",
    },
    Command {
        path: "lsp serve",
        about: "Run the project's language-server broker.",
        flags: &[
            ("--idle-seconds <n>", "Time without clients before it exits. Default 600."),
            ("--studio-cmd <cmd>", "Command that starts the Studio connector."),
        ],
        more: &[],
        example: "harness lsp serve --idle-seconds 60",
    },
    Command {
        path: "lsp status",
        about: "Report each place's port, plugin state and open documents.",
        flags: &[],
        more: &[],
        example: "harness lsp status",
    },
    Command {
        path: "lsp stop",
        about: "Stop the broker and its servers.",
        flags: &[],
        more: &[],
        example: "harness lsp stop",
    },
    Command {
        path: "lsp query",
        about: "Query a place's scripts: search, diagnostics, symbols, navigate, inspect or edit.",
        flags: &[
            QUERY_ARGS,
        ],
        more: &[],
        example: "harness lsp query search --args '{\"queries\": [\"GetStock\"]}'",
    },
    Command {
        path: "lsp query diagnostics",
        about: "List type errors and lints of the named scripts, or of the whole place.",
        flags: &[
            QUERY_ARGS,
        ],
        more: &[],
        example: "harness lsp query diagnostics --args '{\"paths\": [\"ServerScriptService/Services/Shop\"]}'",
    },
    Command {
        path: "lsp query symbols",
        about: "Find declarations by name, or outline or fold one script. Kinds: workspace, document, folding.",
        flags: &[
            QUERY_ARGS,
        ],
        more: &[],
        example: "harness lsp query symbols --args '{\"kind\": \"workspace\", \"query\": \"Shop\"}'",
    },
    Command {
        path: "lsp query navigate",
        about: "Follow a name. Kinds: definition, type_definition, references, incoming_calls, outgoing_calls, links.",
        flags: &[
            QUERY_ARGS,
        ],
        more: &[],
        example: "harness lsp query navigate --args '{\"kind\": \"references\", \"path\": \"ServerScriptService/Services/Shop\", \"name\": \"GetStock\"}'",
    },
    Command {
        path: "lsp query inspect",
        about: "Read what the type checker knows at a spot. Kinds: hover, signature_help, inlay_hints, completion, colors, semantic_tokens.",
        flags: &[
            QUERY_ARGS,
        ],
        more: &[],
        example: "harness lsp query inspect --args '{\"kind\": \"hover\", \"path\": \"ServerScriptService/Services/Shop\", \"name\": \"GetStock\"}'",
    },
    Command {
        path: "lsp query edit",
        about: "Preview a rename or code action, or write it with \"apply\": true. Kinds: rename, code_actions.",
        flags: &[
            QUERY_ARGS,
        ],
        more: &[],
        example: "harness lsp query edit --args '{\"kind\": \"rename\", \"path\": \"ServerScriptService/Services/Shop\", \"line\": 12, \"column\": 10, \"new_name\": \"GetCount\"}'",
    },
    Command {
        path: "lsp query search",
        about: "Find the lines across a place's scripts that match 1 to 16 queries.",
        flags: &[
            QUERY_ARGS,
        ],
        more: &[],
        example: "harness lsp query search --args '{\"queries\": [\"GetStock\"], \"context\": 2}'",
    },
    Command {
        path: "mcp",
        about: "Serve the project tools to agents over stdio.",
        flags: &[
            ("--list", "Print the server instructions and every tool's schemas as JSON."),
        ],
        more: &[],
        example: "harness mcp --list",
    },
];

/// A family as `FAMILIES` holds it: name, purpose and usage lines.
type Family<'a> = (&'a str, &'a str, &'a [&'a str]);

/// One usage entry taken apart. Its first line is the usage; more lines may follow, such as
/// `e.g. harness …`.
struct Row<'a> {
    text: &'a str,
    /// The commands it names. `audit|remove` and `<status|emit>` name several.
    paths: Vec<String>,
    /// The words after the command.
    rest: Vec<&'a str>,
}

/// The words of a usage line. A `<…>` placeholder is one word and each bracket stands alone.
fn words(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut angle) = (0, 0usize);
    for (i, c) in line.char_indices() {
        match c {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            _ => {}
        }
        let bracket = angle == 0 && "[]()".contains(c);
        if bracket || (angle == 0 && c == ' ') {
            if start < i {
                out.push(&line[start..i]);
            }
            if bracket {
                out.push(&line[i..=i]);
            }
            start = i + 1;
        }
    }
    if start < line.len() {
        out.push(&line[start..]);
    }
    out
}

/// The command names a usage word lists, or `None` for a flag, value or placeholder.
fn names(word: &str) -> Option<Vec<&str>> {
    let inner = match word.strip_prefix('<') {
        Some(rest) => rest.strip_suffix('>').filter(|w| w.contains('|'))?,
        None => word,
    };
    let names: Vec<&str> = inner.split('|').collect();
    names
        .iter()
        .all(|name| {
            name.starts_with(|c: char| c.is_ascii_lowercase())
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
        .then_some(names)
}

/// The `--name` of a flag shown with its value.
fn flag_name(flag: &str) -> &str {
    flag.split(' ').next().unwrap_or_default()
}

/// Whether `path` is `prefix` or a command under it.
fn under(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with(' '))
}

/// The group or family that holds `path`.
fn parent(path: &str) -> &str {
    path.rsplit_once(' ').map_or(path, |(parent, _)| parent)
}

impl<'a> Row<'a> {
    fn parse(text: &'a str) -> Self {
        let mut words = words(text.lines().next().unwrap_or_default());
        let mut at = 1;
        if words.get(at) == Some(&"[") {
            at = words.iter().position(|w| *w == "]").map_or(at, |end| end + 1);
        }
        let mut paths = vec![String::new()];
        while let Some(names) = words.get(at).and_then(|word| names(word)) {
            paths = paths
                .iter()
                .flat_map(|path| names.iter().map(move |name| format!("{path} {name}")))
                .map(|path| path.trim_start().to_string())
                .collect();
            at += 1;
        }
        Row {
            text,
            paths,
            rest: words.split_off(at.min(words.len())),
        }
    }

    /// Whether the word after the command stands for a described command, as in
    /// `studio reload <action>` for `studio reload patch`.
    fn stands_for(&self, path: &str) -> bool {
        self.rest.first().is_some_and(|word| word.starts_with('<'))
            && COMMANDS.iter().any(|c| c.path == path)
            && path
                .rsplit_once(' ')
                .is_some_and(|(parent, _)| self.paths.iter().any(|p| p == parent))
    }

    /// Its flags, each with its value.
    fn flags(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (i, word) in self.rest.iter().enumerate() {
            let value = self
                .rest
                .get(i + 1)
                .filter(|next| word.starts_with("--") && !next.starts_with("--"))
                .filter(|next| !["[", "]", "(", ")", "|", "..."].contains(next))
                .map(|next| next.trim_end_matches("..."));
            for name in word.trim_matches(['<', '>']).split('|') {
                if name.starts_with("--") {
                    out.push(value.map_or(name.to_string(), |value| format!("{name} {value}")));
                }
            }
        }
        out
    }

    /// Its own `e.g.` line, without the marker.
    fn example(&self) -> Option<&'a str> {
        self.text
            .lines()
            .skip(1)
            .find_map(|line| line.trim_start().strip_prefix("e.g. "))
    }

    /// The shortest form of `command` in this row: required words, the first of each choice,
    /// and sample values.
    fn shortest(&self, command: &str) -> String {
        let mut out = format!("harness {command}");
        let (mut optional, mut other) = (0usize, false);
        let mut flag = "";
        for word in self.rest.iter().skip(usize::from(self.stands_for(command))) {
            match *word {
                "[" => optional += 1,
                "]" => optional = optional.saturating_sub(1),
                "(" | ")" => other = false,
                "|" => other |= optional == 0,
                _ if optional > 0 || other || *word == "..." => {}
                word if word.starts_with("--") => {
                    flag = word.split('|').next().unwrap_or(word);
                    out.push_str(&format!(" {flag}"));
                }
                word => {
                    out.push_str(&format!(" {}", sample(command, flag, word)));
                    flag = "";
                }
            }
        }
        out
    }
}

/// A value for a placeholder of `command`: the one that the nearest example gives the same flag
/// and placeholder, or the placeholder's own words.
fn sample(command: &str, flag: &str, placeholder: &str) -> String {
    let placeholder = placeholder.trim_end_matches("...");
    let beside = |c: &&Command| under(c.path, parent(command));
    let near = COMMANDS.iter().filter(beside).chain(COMMANDS);
    let used = near.into_iter().find_map(|command| {
        let mut flags = command.flags.iter().chain(command.more);
        flags.find(|(known, _)| *known == format!("{flag} {placeholder}"))?;
        let mut words = command.example.split_whitespace();
        words.find(|word| *word == flag)?;
        words.next()
    });
    if let Some(value) = used {
        return value.to_string();
    }
    let plain = placeholder.replace(['<', '>'], "");
    let first = plain.split('|').next().unwrap_or_default();
    if first.contains(' ') {
        format!("'{first}'")
    } else {
        first.to_string()
    }
}

/// The rows that name `path` or a command under it, else the rows that stand for it.
fn rows_for<'r, 'a>(rows: &'r [Row<'a>], path: &str) -> Vec<&'r Row<'a>> {
    let named: Vec<&Row> = rows
        .iter()
        .filter(|row| row.paths.iter().any(|p| under(p, path)))
        .collect();
    if named.is_empty() {
        rows.iter().filter(|row| row.stands_for(path)).collect()
    } else {
        named
    }
}

/// What this module says about `path`: its entry, or the entry of a parent that the rows name
/// only through its commands, such as `lsp query`.
fn entry(rows: &[Row], path: &str) -> Option<&'static Command> {
    let find = |path: &str| COMMANDS.iter().find(|c| c.path == path);
    let mut parent = path;
    find(path).or_else(|| loop {
        parent = parent.rsplit_once(' ')?.0;
        if let Some(command) = find(parent) {
            let named = rows.iter().any(|row| row.paths.iter().any(|p| p == parent));
            return (!named).then_some(command);
        }
    })
}

/// The commands at or under `path`: first the described ones that a row names or stands for,
/// then the ones that only the rows know.
fn commands_under(rows: &[Row], path: &str) -> Vec<String> {
    let mut out: Vec<String> = COMMANDS
        .iter()
        .filter(|c| under(c.path, path) && !rows_for(rows, c.path).is_empty())
        .map(|c| c.path.to_string())
        .collect();
    for row in rows {
        let stands = out.iter().any(|known| row.stands_for(known));
        for named in row.paths.iter().filter(|p| under(p, path)) {
            if !stands && !out.contains(named) && (named == path || entry(rows, named).is_none()) {
                out.push(named.clone());
            }
        }
    }
    out
}

/// The flags of `command` with their meanings. Its rows decide which described flags still
/// exist. A flag that only a row knows takes the one meaning it has beside the command, else the
/// one it has in the family, and otherwise shows alone.
fn flags_of(rows: &[Row], family: &str, command: &str) -> Vec<(String, &'static str)> {
    let own = entry(rows, command);
    let mut out: Vec<(String, &str)> = Vec::new();
    let mut unknown = Vec::new();
    let has = |c: &Command, flag: &str| {
        let mut all = c.flags.iter().chain(c.more);
        all.any(|(known, _)| flag_name(known) == flag_name(flag))
    };
    for row in rows_for(rows, command) {
        for flag in row.flags() {
            let known = own.and_then(|c| {
                c.flags.iter().find(|(f, _)| flag_name(f) == flag_name(&flag))
            });
            if let Some((flag, about)) = known {
                out.push((flag.to_string(), *about));
            } else if !own.is_some_and(|c| has(c, &flag)) {
                // A row for several commands may hold a flag that only another one takes.
                let other = own.is_some()
                    && COMMANDS.iter().any(|c| {
                        c.path != command
                            && has(c, &flag)
                            && rows_for(rows, c.path).iter().any(|r| std::ptr::eq(*r, row))
                    });
                if !other {
                    unknown.push(flag);
                }
            }
        }
    }
    out.extend(own.into_iter().flat_map(|c| c.more).map(|(flag, about)| (flag.to_string(), *about)));
    for flag in unknown {
        let about = [parent(command), family].iter().find_map(|group| {
            let mut meanings: Vec<&str> = COMMANDS
                .iter()
                .filter(|c| under(c.path, group))
                .flat_map(|c| c.flags.iter().chain(c.more))
                .filter(|(known, _)| *known == flag)
                .map(|(_, about)| *about)
                .collect();
            meanings.sort_unstable();
            meanings.dedup();
            (meanings.len() == 1).then(|| meanings[0])
        });
        out.push((flag, about.unwrap_or_default()));
    }
    let mut seen = std::collections::BTreeSet::new();
    out.retain(|(flag, _)| seen.insert(flag.clone()));
    out
}

/// One example of `command`: the one its row gives, this module's while its flags still exist,
/// or the shortest form of its first row.
fn example(rows: &[Row], family: &str, command: &str) -> String {
    let own_rows = rows_for(rows, command);
    if let Some(example) = own_rows.iter().find_map(|row| row.example()) {
        return example.to_string();
    }
    let flags = flags_of(rows, family, command);
    let start = format!("harness {command}");
    let current = |example: &&str| {
        under(example, &start)
            && example
                .split_whitespace()
                .filter(|word| word.starts_with("--"))
                .all(|word| flags.iter().any(|(flag, _)| flag_name(flag) == word))
    };
    entry(rows, command)
        .map(|c| c.example)
        .filter(current)
        .map(str::to_string)
        .or_else(|| own_rows.first().map(|row| row.shortest(command)))
        .unwrap_or_else(|| format!("harness {command}"))
}

/// The top-level help: the families and how the root is found.
pub(crate) fn overview() -> String {
    let names: Vec<_> = FAMILIES.iter().map(|(name, ..)| *name).collect();
    format!(
        "Roblox domain tools. Native shell, search, editing, and Git remain available.\n\nUsage: harness [--root PROJECT] FAMILY [ACTION] [ARGS...]\n       harness --version\n\nFamilies: {}\n\nWithout --root, or with an empty one, the root is the nearest folder above the shell's folder that holds AGENTS.md and manifest.json.\nRun `harness FAMILY --help` for a family's commands and flags, or add --help to any command.\n",
        names.join(", ")
    )
}

/// Every command the usage lines name.
pub fn commands() -> Vec<String> {
    let mut out = Vec::new();
    for (family, _, usage) in FAMILIES {
        let rows: Vec<Row> = usage.iter().map(|line| Row::parse(line)).collect();
        out.extend(commands_under(&rows, family));
        for path in rows.into_iter().flat_map(|row| row.paths) {
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

/// The deepest command that `args` name, empty when none does. Other words are skipped.
fn named(args: &[OsString]) -> String {
    let commands = commands();
    let mut path = String::new();
    for arg in args {
        let Some(word) = arg.to_str().filter(|w| !w.is_empty() && !w.contains(' ')) else {
            continue;
        };
        let next = format!("{path} {word}");
        let next = next.trim_start();
        if commands.iter().any(|command| under(command, next)) {
            path = next.to_string();
        }
    }
    path
}

/// The help text of one command, group or family of `FAMILIES`; `None` for an unknown path.
pub(crate) fn text(path: &str) -> Option<String> {
    let name = path.split(' ').next()?;
    let family = FAMILIES.iter().find(|(family, ..)| *family == name)?;
    render(*family, path)
}

/// The help text of `path` in a family: its usage lines, one line per flag and one example.
/// `None` when no usage line names it.
pub fn render((family, purpose, usage): Family, path: &str) -> Option<String> {
    let rows: Vec<Row> = usage.iter().map(|line| Row::parse(line)).collect();
    let shown = rows_for(&rows, path);
    if shown.is_empty() {
        return None;
    }
    let about = entry(&rows, path).map_or(purpose, |c| c.about);
    let mut out = format!("{about}\n\nUsage:\n");
    for row in &shown {
        out.push_str(&format!("  {}\n", row.text));
    }
    let commands = commands_under(&rows, path);
    // A flag that means different things in a group's commands keeps one line per meaning.
    let mut flags: Vec<((String, &str), Vec<&str>)> = Vec::new();
    for command in &commands {
        for flag in flags_of(&rows, family, command) {
            match flags.iter_mut().find(|(known, _)| *known == flag) {
                Some((_, users)) => users.push(command),
                None => flags.push((flag, vec![command])),
            }
        }
    }
    if !flags.is_empty() {
        out.push_str("\nFlags:\n");
        let width = flags.iter().map(|((flag, _), _)| flag.len()).max().unwrap_or(0);
        for ((flag, about), users) in &flags {
            let same = |other: &str| flag_name(other) == flag_name(flag);
            let shared = flags.iter().filter(|((f, _), _)| same(f)).count() > 1;
            let users: Vec<&str> = users
                .iter()
                .map(|user| user.strip_prefix(path).unwrap_or(user).trim_start())
                .filter(|user| shared && !user.is_empty())
                .collect();
            let users = if users.is_empty() {
                String::new()
            } else {
                format!(" ({})", users.join(", "))
            };
            let line = format!("  {flag:<width$}  {about}{users}");
            out.push_str(&format!("{}\n", line.trim_end()));
        }
    }
    let first = commands.iter().find(|c| *c == path).or(commands.first());
    out.push_str(&format!(
        "\nExample:\n  {}\n",
        example(&rows, family, first.map_or(path, String::as_str))
    ));
    out.push_str(&format!("\nPut `--root <project>` before `{family}`."));
    if commands.iter().any(|command| command != path) {
        out.push_str(&format!(
            " Run `harness {path} <command> --help` for one command."
        ));
    }
    out.push('\n');
    Some(out)
}

/// The help a command line asks for, given the words after `--root`: `None` when it holds no
/// `-h` or `--help`, or when an `api` verb comes first, whose help the `api` family prints.
pub(crate) fn requested(args: &[OsString]) -> Option<String> {
    let at = args.iter().position(|a| a == "--help" || a == "-h")?;
    let before = &args[..at];
    let flag = |a: &OsString| a.to_string_lossy().starts_with('-');
    if before.first().is_some_and(|a| a == "api") && !before[1..].iter().all(flag) {
        return None;
    }
    Some(text(&named(before)).unwrap_or_else(overview))
}
