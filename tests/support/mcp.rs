use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
};

fn send(stream: &mut impl Write, message: Value) {
    writeln!(stream, "{message}").unwrap();
    stream.flush().unwrap();
}

fn reply(stream: &mut impl BufRead, id: u32) -> Value {
    loop {
        let mut line = String::new();
        assert!(
            stream.read_line(&mut line).unwrap() > 0,
            "MCP closed before reply {id}"
        );
        let message: Value = serde_json::from_str(&line).unwrap();
        if message["id"] == id {
            assert!(message.get("error").is_none(), "{message}");
            return message["result"].clone();
        }
    }
}

#[allow(dead_code)]
pub fn call(root: &Path, home: &Path, name: &str, arguments: Value) -> Value {
    call_env(root, home, &[], name, arguments)
}

/// `call` with extra environment variables for the server.
#[allow(dead_code)]
pub fn call_env(
    root: &Path,
    home: &Path,
    envs: &[(&str, &str)],
    name: &str,
    arguments: Value,
) -> Value {
    let mut server = Command::new(env!("CARGO_BIN_EXE_harness"))
        .envs(envs.iter().copied())
        .env("HOME", home)
        .env("USERPROFILE", home)
        .arg("--root")
        .arg(root)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut writer = server.stdin.take().unwrap();
    let mut reader = BufReader::new(server.stdout.take().unwrap());
    send(
        &mut writer,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-11-25","clientInfo":{"name":"harness-test","version":"1"},"capabilities":{}
        }}),
    );
    assert!(reply(&mut reader, 1)["capabilities"]["tools"].is_object());
    send(
        &mut writer,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    );
    send(
        &mut writer,
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":name,"arguments":arguments}}),
    );
    let result = reply(&mut reader, 2);
    drop(writer);
    assert!(server.wait().unwrap().success());
    result
}

/// The server's `tools/list` result: every tool with its schemas and hints.
#[allow(dead_code)]
pub fn list_tools(root: &Path, home: &Path) -> Value {
    let mut server = Command::new(env!("CARGO_BIN_EXE_harness"))
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("RBLX_HARNESS_TESTING", "1")
        .arg("--root")
        .arg(root)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut writer = server.stdin.take().unwrap();
    let mut reader = BufReader::new(server.stdout.take().unwrap());
    send(
        &mut writer,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-11-25","clientInfo":{"name":"harness-test","version":"1"},"capabilities":{}
        }}),
    );
    let info = reply(&mut reader, 1);
    send(
        &mut writer,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    );
    send(
        &mut writer,
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
    );
    let mut result = reply(&mut reader, 2);
    result["instructions"] = info["instructions"].clone();
    drop(writer);
    assert!(server.wait().unwrap().success());
    result
}

/// Errors from checking `value` against `schema`, resolving `$ref` in `root`. Covers the
/// keywords schemars emits; annotation keywords are ignored.
#[allow(dead_code)]
pub fn schema_errors(schema: &Value, value: &Value, root: &Value, at: &str) -> Vec<String> {
    let mut errors = Vec::new();
    if schema == &json!(true) || schema.as_object().is_some_and(|o| o.is_empty()) {
        return errors;
    }
    if schema == &json!(false) {
        return vec![format!("{at}: no value is allowed")];
    }
    if let Some(reference) = schema["$ref"].as_str() {
        let pointer = reference.trim_start_matches('#');
        match root.pointer(pointer) {
            Some(target) => errors.extend(schema_errors(target, value, root, at)),
            None => errors.push(format!("{at}: unresolved $ref {reference}")),
        }
    }
    if let Some(types) = schema.get("type") {
        let allowed: Vec<&str> = match types {
            Value::String(t) => vec![t.as_str()],
            Value::Array(ts) => ts.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        let matches = |t: &str| match t {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "null" => value.is_null(),
            "number" => value.is_number(),
            "integer" => value.is_i64() || value.is_u64(),
            _ => false,
        };
        if !allowed.iter().any(|t| matches(t)) {
            errors.push(format!("{at}: {value} is not {allowed:?}"));
            return errors;
        }
    }
    if let Some(options) = schema["enum"].as_array() {
        if !options.contains(value) {
            errors.push(format!("{at}: {value} is not one of {options:?}"));
        }
    }
    if let Some(expected) = schema.get("const") {
        if expected != value {
            errors.push(format!("{at}: {value} is not {expected}"));
        }
    }
    for (key, min) in [("minimum", true), ("maximum", false)] {
        if let (Some(bound), Some(number)) = (schema[key].as_f64(), value.as_f64()) {
            if (min && number < bound) || (!min && number > bound) {
                errors.push(format!("{at}: {number} breaks {key} {bound}"));
            }
        }
    }
    if let Some(all) = schema["allOf"].as_array() {
        for part in all {
            errors.extend(schema_errors(part, value, root, at));
        }
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(options) = schema[key].as_array() {
            let passing = options
                .iter()
                .filter(|o| schema_errors(o, value, root, at).is_empty())
                .count();
            if passing == 0 || (key == "oneOf" && passing > 1) {
                errors.push(format!("{at}: {passing} of the {key} options match"));
            }
        }
    }
    if let Some(object) = value.as_object() {
        for name in schema["required"].as_array().into_iter().flatten() {
            let name = name.as_str().unwrap();
            if !object.contains_key(name) {
                errors.push(format!("{at}: {name} is required"));
            }
        }
        let properties = schema["properties"].as_object();
        for (name, item) in object {
            let path = format!("{at}.{name}");
            match properties.and_then(|p| p.get(name)) {
                Some(sub) => errors.extend(schema_errors(sub, item, root, &path)),
                None => match schema.get("additionalProperties") {
                    Some(Value::Bool(false)) => errors.push(format!("{path}: not allowed")),
                    Some(sub) if sub.is_object() => {
                        errors.extend(schema_errors(sub, item, root, &path))
                    }
                    _ => {}
                },
            }
        }
    }
    if let (Some(items), Some(array)) = (schema.get("items"), value.as_array()) {
        for (index, item) in array.iter().enumerate() {
            errors.extend(schema_errors(items, item, root, &format!("{at}[{index}]")));
        }
    }
    errors
}
