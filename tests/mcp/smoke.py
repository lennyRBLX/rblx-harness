"""Exercise all advertised harness tools using either pinned official MCP client."""

import asyncio
import base64
import hashlib
import json
import shutil
import sys
import tempfile
import zlib
from datetime import timedelta
from importlib.metadata import version
from pathlib import Path

from mcp import StdioServerParameters


HERE = Path(__file__).resolve().parent
FAKE_STUDIO = HERE.parent / "fixtures/studio_link/fake_studio.py"
MANIFEST = {"schema": 1, "places": ["Lobby"], "assets": [],
            "services": "shared: Inventory", "controllers": "Lobby: Movement"}
TOOLS = {
    "api_access", "project_inspect", "test_decode", "write_boilerplate",
    "lsp_diagnostics", "lsp_symbols", "lsp_navigate", "lsp_inspect", "lsp_edit",
    "debug_console", "test_compare", "profile_frames",
    "profile_memory", "script_hotspots", "profile_flamegraph", "microprofiler_scopes",
    "studio_stats", "microprofiler_snapshot", "search_scripts", "read_script", "edit_script",
}


async def exercise(client, rpc_error, cache, root, state):
    listed = await client.list_tools()
    names = [tool.name for tool in listed.tools]
    assert len(names) == len(TOOLS) and set(names) == TOOLS, names
    memory_tool = next(tool for tool in listed.tools if tool.name == "profile_memory")
    memory_schema = memory_tool.model_dump(mode="json", by_alias=True)["inputSchema"]
    assert "baseline_path" in memory_schema["properties"] and "baseline_path" not in memory_schema.get("required", []), memory_schema
    print("PASS discovery:", ", ".join(sorted(names)))

    async def call(name, args, expected_error=False):
        reply = await client.call_tool(name, args)
        result = reply.model_dump(mode="json", by_alias=True, exclude_none=True)
        assert result.get("isError", False) == expected_error, (name, args, result)
        assert result["content"] and result["content"][0]["type"] == "text", result
        if "structuredContent" in result:
            assert json.loads(result["content"][0]["text"]) == result["structuredContent"], result
        return result

    query = {"class_name": "SmokeChild", "member": "Locked Value/Mode"}
    unavailable = await call("api_access", query, expected_error=True)
    assert "harness api --sync" in unavailable["content"][0]["text"], unavailable
    print("PASS missing API cache: recovery command returned")
    shutil.copyfile(HERE / "fixtures/API-Dump.json", cache / "API-Dump.json")
    access = await call("api_access", {**query, "context": True})
    context, member = access["structuredContent"]["records"]
    assert context["record"] == "class-context", context
    assert member["schema"] == "roblox-evidence-v1", member
    assert (member["requested_class"], member["declaring_class"]) == ("SmokeChild", "SmokeBase"), member
    write = member["operations"]["write"]
    assert write["security"] == "PluginSecurity" and write["contexts"]["game-client"] == "denied", write
    assert member["runtime"]["replication"] == "unknown", member
    print("PASS api_access: inherited member, write restriction and unknown runtime behavior")

    for run, successes, failures in [("pass", 1, 0), ("fail", 0, 1)]:
        args = {"path": "results.log", "side": "SERVER", "script": "Stock", "run": run}
        decoded = await call("test_decode", args, expected_error=bool(failures))
        (record,) = decoded["structuredContent"]["records"]
        assert (record["side"], record["script"], record["run"]) == ("SERVER", "Stock", run), record
        result = record["result"]
        assert (result["id"], result["status"], result["passed"], result["failed"]) == (
            "quantity", run, successes, failures
        ), result
    print("PASS test_decode: selected run, with decoded evidence for both pass and fail")
    unmatched = await call("test_decode", {**args, "run": "absent"}, expected_error=True)
    assert "saved log" in unmatched["content"][0]["text"], unmatched
    print("PASS test_decode: missing run rejected")

    try:
        invalid = await client.call_tool("test_decode", {**args, "side": "INVALID"})
    except rpc_error as exc:
        assert exc.error.code == -32602, exc
    else:
        bad_args = invalid.model_dump(mode="json", by_alias=True)
        assert bad_args.get("isError") and bad_args["content"], bad_args
    print("PASS schema: invalid side rejected")

    rejected = await call("debug_console", {"path": "../fixtures/API-Dump.json"}, expected_error=True)
    message = rejected["content"][0]["text"]
    assert message.strip() and "SmokeBase" not in message, message
    print("PASS project boundary: outside read rejected")

    try:
        await client.call_tool("missing_harness_tool", {})
    except rpc_error as exc:
        assert exc.error.code == -32602, exc
    else:
        raise AssertionError("unknown tool should produce a JSON-RPC invalid-params error")
    print("PASS unknown tool: JSON-RPC invalid params")

    def project_files():
        return {p.relative_to(root): p.read_bytes() for p in root.rglob("*") if p.is_file()}

    before = project_files()
    inspected = await call("project_inspect", {})
    project = inspected["structuredContent"]
    assert project["project"] == "existing" and project["places"] == ["Lobby"], project
    assert [(s["scope"], s["name"]) for s in project["services"]] == [("shared", "Inventory")], project
    assert [(c["scope"], c["name"]) for c in project["controllers"]] == [("Lobby", "Movement")], project
    assert project_files() == before, "inspection changed project files"
    print("PASS project_inspect: correct scopes, unchanged fixture and healthy session after errors")

    def studio_source(path):
        scripts = json.loads(state.read_text())["scripts"]
        return next((s["source"] for s in scripts if s["path"] == path), None)

    query = {"kind": "service", "name": "Shop", "studio_id": "fake"}
    created = (await call("write_boilerplate", query))["structuredContent"]
    assert created["created"] and created["path"] == "ServerScriptService/Services/Shop", created
    assert "function m:Start()" in studio_source(created["path"]), state.read_text()
    repeated = (await call("write_boilerplate", query))["structuredContent"]
    assert repeated == {**created, "created": False}, repeated
    await call("write_boilerplate", {**query, "name": "../Outside"}, expected_error=True)
    query = {"kind": "module", "name": "Sword", "parent": "ServerScriptService.Services.Shop", "studio_id": "fake"}
    created = (await call("write_boilerplate", query))["structuredContent"]
    assert created == {"path": "ServerScriptService/Services/Shop/Sword", "created": True}, created
    assert "return m" in studio_source(created["path"]), state.read_text()
    await call("write_boilerplate", {**query, "kind": "service"}, expected_error=True)
    assert project_files() == before, "write_boilerplate wrote a project file"
    print("PASS write_boilerplate: creates the service in Studio, supports retries and writes no file")

    await exercise_profiling(call, root)


async def exercise_profiling(call, root):
    async def report(tool, args):
        return (await call(tool, args))["structuredContent"]

    frames = {"path": "microprofiler-viewer-data.json"}
    frame = await report("profile_frames", frames)
    assert frame["frame_count"] == 3 and 17 < frame["frame_interval_ms"]["max"] < 18, frame
    assert any(m["name"] == "Spatial/B08/box" for m in frame["markers"]), frame
    selected = await report("profile_frames", {**frames, "marker": "Spatial/B08/box"})
    assert selected["window"]["frames"] == 3, selected
    print("PASS profile_frames: frame intervals, timer discovery and selected window")

    scopes = await report("microprofiler_scopes", {"scopes": ["worldStep", "Heartbeat", "CustomTimer"]})
    physics, container, unknown = scopes["scopes"]
    assert physics["category"] == "Physics Group" and container["known"] and not unknown["known"], scopes
    print("PASS microprofiler_scopes: vendored engine scopes and unknown label")

    capture = {
        "schema": "roblox-stats-memory-v1", "side": "CLIENT", "place_id": "42",
        "samples": [
            {"elapsed_s": 0, "total_mb": 128, "tags_mb": {"LuaHeap": 8}, "instance_count": 100},
            {"elapsed_s": 1, "total_mb": 136, "tags_mb": {"LuaHeap": 12}, "instance_count": 105},
        ],
    }
    (root / "memory.json").write_text(json.dumps(capture))
    memory = await report("profile_memory", {"path": "memory.json"})
    assert memory["unit"] == "MB" and memory["total_mb"]["delta"] == 8, memory
    assert memory["tags"][0]["latest"] == 12 and memory["instance_count"]["delta"] == 5, memory
    baseline = {**capture, "samples": [
        {"elapsed_s": 0, "total_mb": 112, "instance_count": 90,
         "tags_mb": {"GraphicsTexture": 70, "LuaHeap": 4, "Signals": 2}},
        {"elapsed_s": 1, "total_mb": 120, "instance_count": 95,
         "tags_mb": {"GraphicsTexture": 70}},
    ]}
    candidate = {**capture, "samples": [
        {**sample, "tags_mb": {**sample["tags_mb"], "GraphicsTexture": 70, "PhysicsParts": 3}}
        for sample in capture["samples"]
    ]}
    (root / "memory-baseline.json").write_text(json.dumps(baseline))
    (root / "memory-candidate.json").write_text(json.dumps(candidate))
    pair = {"path": "memory-candidate.json", "baseline_path": "memory-baseline.json"}
    candidate_report = await report("profile_memory", {**pair, "limit": 1})
    comparison = candidate_report["comparison"]
    assert candidate_report["total_mb"]["delta"] == 8, candidate_report
    assert comparison["metrics"]["total_mb"] == {"baseline": 120, "candidate": 136, "delta": 16}, comparison
    assert comparison["metrics"]["instance_count"] == {"baseline": 95, "candidate": 105, "delta": 10}, comparison
    assert comparison["category_count"] == 4 and comparison["omitted_categories"] == 3, comparison
    assert comparison["categories"] == [{"name": "LuaHeap", "baseline": 4, "candidate": 12, "delta": 8}], comparison
    all_categories = (await report("profile_memory", pair))["comparison"]["categories"]
    by_name = {tag["name"]: tag for tag in all_categories}
    assert by_name["PhysicsParts"]["baseline"] is None and by_name["PhysicsParts"]["delta"] is None, by_name
    assert by_name["Signals"]["candidate"] is None and by_name["Signals"]["delta"] is None, by_name
    (root / "memory-server.json").write_text(json.dumps({**baseline, "side": "SERVER"}))
    await call("profile_memory", {**pair, "baseline_path": "memory-server.json"}, expected_error=True)
    print("PASS profile_memory comparison: cross-capture growth, sparse tags, ranked limit and target mismatch")

    (root / "counters.csv").write_text(
        "Name, Value, Limit\n/memory/example, 1024, 0\n/memory/example/textures, 256, 512\n"
    )
    snapshot = await report("profile_memory", {"path": "counters.csv", "limit": 1})
    assert snapshot["coverage"] == "snapshot" and snapshot["unit"] == "bytes", snapshot
    assert snapshot["counter_count"] == 1 and snapshot["counters"][0]["value_bytes"] == 256, snapshot
    print("PASS profile_memory: sampled total, tag and instance changes, plus native counter bytes")

    samples = {"path": "script-profiler-v2.json"}
    hot = await report("script_hotspots", {**samples, "limit": 2})
    assert hot["total_cpu_us"] == 1500 and hot["hotspots"][0]["self_us"] == 750, hot
    assert hot["hotspots"][1]["inclusive_us"] == 700, hot
    print("PASS script_hotspots: sampled self and inclusive CPU time")

    async def flamegraph(args):
        reply = await call("profile_flamegraph", args)
        image = reply["content"][1]
        assert (image["type"], image["mimeType"]) == ("image", "image/png"), image.keys()
        assert base64.b64decode(image["data"], validate=True).startswith(b"\x89PNG\r\n\x1a\n")
        return reply["structuredContent"]

    script = await flamegraph({**samples, "format": "script"})
    assert script["image"]["drawn_nodes"] == 7, script
    micro = await flamegraph({**frames, "format": "microprofiler", "thread": 0})
    assert micro["selected_thread"] == 0 and micro["completed_scope_count"] == 3, micro
    await call("profile_flamegraph", {**samples, "format": "script", "thread": 0}, expected_error=True)
    print("PASS profile_flamegraph: PNGs from sampled script stacks and engine scopes")

    (root / "console.log").write_text(
        "[Error] Bad inventory\nStack Begin\n"
        "Script 'ServerScriptService.Shop', Line 12 - function buy\nStack End\n[Warning] slow purchase\n"
    )
    page = await report("debug_console", {"path": "console.log", "limit": 1})
    event = page["events"][0]
    assert event["severity"] == "error" and event["frames"][0] == "ServerScriptService/Shop:12 buy", page
    tail = await report("debug_console", {"path": "console.log", "start_line": page["next_line"]})
    assert tail["events"][0]["severity"] == "warning", tail
    print("PASS debug_console: error, attached stack frame and next warning")

    raw = (b"HTB1\nR\tcompare\tpass\t1\t0\t0\t-\n"
           b"M\tbefore\tloop\tscript\t2\t100\t50\t200\t0\t0\t100\n"
           b"M\tafter\tloop\tscript\t2\t60\t30\t200\t0\t0\t60\n")
    checksum = zlib.adler32(b"SERVER|Bench|timing\0" + raw)
    (root / "timing.log").write_text(f"SERVER|Bench|BUF|1|timing|1|1|{len(raw)}|{checksum:08x}|{raw.hex()}\n")
    timing = await report("test_compare", {
        "path": "timing.log", "side": "SERVER", "script": "Bench",
        "run": "timing", "baseline": "before", "candidate": "after",
    })
    group = timing["groups"][0]
    assert group["delta_us"] == -20 and group["delta_percent"] == -40, timing
    print("PASS test_compare: paired workload timing and percentage delta")

    await call("script_hotspots", {"path": "../fixtures/API-Dump.json"}, expected_error=True)
    await call("studio_stats", {"studio_id": "", "side": "CLIENT"}, expected_error=True)
    await call("microprofiler_snapshot", {"studio_id": "", "datamodel": "Edit"}, expected_error=True)
    print("PASS project boundaries and Studio target validation")


async def main(binary, profiles):
    with tempfile.TemporaryDirectory(prefix="harness-mcp-") as tmp:
        root = Path(tmp) / "project"
        root.mkdir()
        (root / "manifest.json").write_text(json.dumps(MANIFEST))
        shutil.copyfile(HERE / "fixtures/results.log", root / "results.log")
        state = Path(tmp) / "studio.json"
        state.write_text(json.dumps({"place_id": 4242, "scripts": []}))
        launcher = Path(tmp) / "studio-mcp"
        launcher.write_text(f"#!/bin/sh\nexec /usr/bin/python3 '{FAKE_STUDIO}' '{state}'\n")
        launcher.chmod(0o755)
        for name in ["microprofiler-viewer-data.json", "script-profiler-v2.json"]:
            shutil.copyfile(profiles / name, root / name)
        (Path(tmp) / "fixtures").mkdir()
        shutil.copyfile(HERE / "fixtures/API-Dump.json", Path(tmp) / "fixtures/API-Dump.json")
        cache = Path(tmp) / ".cache" / "harness"
        cache.mkdir(parents=True)
        server = StdioServerParameters(
            command=str(Path(binary).resolve(strict=True)),
            args=["--root", str(root), "mcp"],
            cwd=HERE,
            env={"HOME": tmp, "USERPROFILE": tmp, "ROBLOX_STUDIO_MCP": str(launcher),
                 "RBLX_HARNESS_TESTING": "1"},
        )
        sdk = version("mcp")
        if sdk.startswith("1."):
            from mcp import ClientSession, McpError
            from mcp.client.stdio import stdio_client

            async with stdio_client(server) as (read, write):
                async with ClientSession(read, write, read_timeout_seconds=timedelta(seconds=15)) as client:
                    info = await client.initialize()
                    assert info.protocolVersion == "2025-11-25" and info.capabilities.tools is not None, info
                    print(f"PASS SDK {sdk} initialized {info.protocolVersion}")
                    await exercise(client, McpError, cache, root, state)
        else:
            from mcp import Client, MCPError

            async with Client(server, mode="auto", read_timeout_seconds=15) as client:
                assert client.protocol_version == "2026-07-28", client.protocol_version
                assert client.server_capabilities.tools is not None, client.server_capabilities
                print(f"PASS SDK {sdk} discovered {client.protocol_version}")
                await exercise(client, MCPError, cache, root, state)


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3):
        raise SystemExit("usage: python smoke.py /path/to/harness [profile-fixture-directory]")
    asyncio.run(main(sys.argv[1], Path(sys.argv[2]) if len(sys.argv) == 3 else HERE.parent / "fixtures"))
