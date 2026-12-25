//! Decodes test buffers, summarizes their results and compares their timings.
use anyhow::{anyhow, bail, Context, Result};
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::LazyLock,
};

pub const LIMIT: usize = 65536;
const V1_CHUNK: usize = 512;
const V2_CHUNK: usize = 8192;
const MAX_INTEGER: u64 = (1u64 << 53) - 1;
const FAILURE_LIMIT: usize = 32;
const CASE_LIMIT: usize = 64;
/// Sources a compile note names before it counts the rest.
const NOTE_SOURCES: usize = 4;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Metric {
    pub method: String,
    pub workload: String,
    pub kind: String,
    pub count: u64,
    pub total_us: u64,
    pub max_us: u64,
    pub threshold_us: u64,
    pub spike_count: u64,
    pub overflow: u64,
    pub window_us: u64,
    /// Operations each observation repeats, when the metric declares them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operations: Option<u64>,
    pub spikes: Vec<(u64, u64)>,
}
/// The directives a source was compiled under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compile {
    /// The `--!optimize` level; `None` without the directive.
    pub optimize: Option<u8>,
    /// Whether the source starts with `--!native`.
    pub native: bool,
}
/// One spec or subject source recorded with a run: escaped instance path and digest.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceDigest {
    pub instance: String,
    pub digest: String,
    /// The module ran from an editor draft that differed from its stored text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub draft: bool,
    /// `None` when the run did not record it.
    #[serde(default)]
    pub compile: Option<Compile>,
}
/// One recorded failure. `name` is a Jest test's full name or a suite's path.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Failure {
    pub id: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}
/// One Runner case: the rates it ran at, its frame-rate target and its check counts. Checks of
/// an `unrun` case are not in the run's totals.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Case {
    pub id: String,
    pub status: String,
    pub frame_rate: Option<f64>,
    pub worst_rate: Option<f64>,
    pub physics_rate: Option<f64>,
    pub ping_ms: Option<f64>,
    pub target: Option<f64>,
    pub tolerance: Option<f64>,
    pub passed: u64,
    pub failed: u64,
}
fn stored_text() -> String {
    "stored".into()
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BufferResult {
    pub id: String,
    pub status: String,
    pub passed: u64,
    pub failed: u64,
    pub skipped: u64,
    pub reason: String,
    /// Which text the run loaded: `stored`, or `editor` when drafts were on.
    #[serde(default = "stored_text")]
    pub text: String,
    pub metrics: Vec<Metric>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<Failure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cases: Vec<Case>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceDigest>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub side: String,
    pub script: String,
    pub run: String,
    pub result: BufferResult,
}

fn token(s: &str) -> Result<&str> {
    if s.is_empty()
        || s.len() > 96
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:/-".contains(&b))
    {
        bail!("invalid identity")
    }
    Ok(s)
}
fn integer(s: &str, min: u64) -> Result<u64> {
    if s.is_empty() || (s.len() > 1 && s.starts_with('0')) || !s.bytes().all(|b| b.is_ascii_digit())
    {
        bail!("invalid integer")
    }
    let n = s
        .parse::<u64>()
        .map_err(|_| anyhow!("integer out of range"))?;
    if n < min || n > MAX_INTEGER {
        bail!("integer out of range")
    }
    Ok(n)
}
/// A `C` row rate: up to six digits and one decimal, or `-` when the run could not read it.
fn rate(s: &str) -> Result<Option<f64>> {
    if s == "-" {
        return Ok(None);
    }
    let (whole, tenth) = s.split_once('.').ok_or_else(|| anyhow!("invalid rate"))?;
    if whole.len() > 6 || tenth.len() != 1 {
        bail!("invalid rate")
    }
    integer(whole, 0)?;
    integer(tenth, 0)?;
    Ok(Some(s.parse()?))
}
/// An `S` row's compile field: `o`, a level or `-`, then `n` under `--!native`.
fn compile(s: &str) -> Option<Compile> {
    let level = s.strip_prefix('o')?;
    let (level, native) = level.strip_suffix('n').map_or((level, false), |l| (l, true));
    let optimize = match level {
        "-" => None,
        "0" => Some(0),
        "1" => Some(1),
        "2" => Some(2),
        _ => return None,
    };
    Some(Compile { optimize, native })
}
fn reason(s: &str) -> Result<&str> {
    if s.len() > 160 || s.chars().any(|c| c.is_control() || c == '|') {
        bail!("invalid reason")
    }
    Ok(s)
}

pub fn decode(raw: &[u8]) -> Result<BufferResult> {
    if raw.is_empty() || raw.len() > LIMIT {
        bail!("payload limit")
    }
    let v2 = raw.starts_with(b"HTB2\n");
    if let Some((i, b)) = raw.iter().enumerate().find(|(_, b)| !v2 && !b.is_ascii()) {
        bail!(
            "'ascii' codec can't decode byte 0x{b:02x} in position {i}: ordinal not in range(128)"
        )
    }
    let text = std::str::from_utf8(raw)?;
    let rows: Vec<_> = if v2 {
        text.split_terminator('\n').collect()
    } else {
        // Legacy buffers accept Python splitlines separators.
        let mut rows = Vec::new();
        let mut previous_cr = false;
        let mut start = 0;
        for (i, c) in text.char_indices() {
            if matches!(c, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e') {
                if c == '\n' && previous_cr {
                    start = i + 1;
                    previous_cr = false;
                    continue;
                }
                rows.push(&text[start..i]);
                start = i + 1;
                previous_cr = c == '\r';
            } else {
                previous_cr = false;
            }
        }
        if start < text.len() {
            rows.push(&text[start..]);
        }
        rows
    };
    if !text.ends_with('\n') || (!v2 && rows.first() != Some(&"HTB1")) {
        bail!("unsupported or truncated buffer")
    }
    if rows.len() < 2 {
        bail!("missing result")
    }
    let r: Vec<_> = rows[1].split('\t').collect();
    if r.len() != 7
        || r[0] != "R"
        || !["pass", "fail", "cancelled", "timeout", "unrun"].contains(&r[2])
    {
        bail!("invalid result")
    }
    let mut result = BufferResult {
        id: token(r[1])?.into(),
        status: r[2].into(),
        passed: integer(r[3], 0)?,
        failed: integer(r[4], 0)?,
        skipped: integer(r[5], 0)?,
        reason: reason(r[6])?.into(),
        text: stored_text(),
        metrics: Vec::new(),
        failures: Vec::new(),
        cases: Vec::new(),
        sources: Vec::new(),
    };
    if result.status == "pass" && (result.failed != 0 || result.passed == 0) {
        bail!("empty or failed pass")
    }
    if result.status != "pass" && result.reason == "-" {
        bail!("missing failure reason")
    }
    let mut groups: HashMap<(String, String, String), usize> = HashMap::new();
    for line in &rows[2..] {
        let r: Vec<_> = line.split('\t').collect();
        if r[0] == "F" && v2 && matches!(r.len(), 3 | 4) {
            if result.status == "pass"
                || result.failures.len() >= FAILURE_LIMIT
                || result.failures.len() as u64 >= result.failed
            {
                bail!("invalid failure detail count")
            }
            result.failures.push(Failure {
                id: token(r[1])?.into(),
                reason: reason(r[2])?.into(),
                name: r.get(3).map(|n| reason(n)).transpose()?.map(str::to_string),
            });
        } else if v2 && r == ["T", "editor"] {
            result.text = "editor".into();
        } else if r[0] == "C" && v2 && r.len() == 11 {
            let case = Case {
                id: token(r[1])?.into(),
                status: r[2].into(),
                frame_rate: rate(r[3])?,
                worst_rate: rate(r[4])?,
                physics_rate: rate(r[5])?,
                ping_ms: rate(r[6])?,
                target: rate(r[7])?,
                tolerance: rate(r[8])?,
                passed: integer(r[9], 0)?,
                failed: integer(r[10], 0)?,
            };
            let consistent = match case.status.as_str() {
                "pass" => case.failed == 0,
                "fail" => case.failed > 0 && result.status != "pass",
                "unrun" => result.status != "pass",
                _ => false,
            };
            if !consistent || case.target.is_some() != case.tolerance.is_some() {
                bail!("invalid case")
            }
            if result.cases.len() >= CASE_LIMIT {
                bail!("case limit")
            }
            result.cases.push(case);
        } else if r[0] == "M" && (r.len() == 11 || v2 && r.len() == 12) {
            let method = token(r[1])?;
            let workload = token(r[2])?;
            let kind = r[3];
            let key = (method.to_owned(), workload.to_owned(), kind.to_owned());
            if !["script", "scheduling", "setup", "teardown"].contains(&kind)
                || groups.contains_key(&key)
                || groups.len() >= 32
            {
                bail!("conflicting metric")
            }
            let operations = r.get(11).map(|v| integer(v, 1)).transpose()?;
            let n: Vec<u64> = r[4..11]
                .iter()
                .map(|v| integer(v, 0))
                .collect::<Result<_>>()?;
            let (count, total, max, threshold, spikes, overflow, window) =
                (n[0], n[1], n[2], n[3], n[4], n[5], n[6]);
            let (c, t, m, h, s) = (
                count as u128,
                total as u128,
                max as u128,
                threshold as u128,
                spikes as u128,
            );
            if count == 0
                || threshold == 0
                || max > total
                || t > m * c
                || spikes > count
                || overflow > spikes
            {
                bail!("invalid metric totals")
            }
            if (max > threshold) != (spikes > 0)
                || (spikes > 0 && t < m + (s - 1) * (h + 1))
                || t > s * m + (c - s) * m.min(h)
            {
                bail!("inconsistent spike totals")
            }
            groups.insert(key, result.metrics.len());
            result.metrics.push(Metric {
                method: method.into(),
                workload: workload.into(),
                kind: kind.into(),
                count,
                total_us: total,
                max_us: max,
                threshold_us: threshold,
                spike_count: spikes,
                overflow,
                window_us: window,
                operations,
                spikes: Vec::new(),
            });
        } else if r[0] == "P" && r.len() == 6 {
            let key = (r[1].to_owned(), r[2].to_owned(), r[3].to_owned());
            let idx = *groups
                .get(&key)
                .ok_or_else(|| anyhow!("spike before metric"))?;
            let g = &mut result.metrics[idx];
            let index = integer(r[4], 1)?;
            let duration = integer(r[5], 0)?;
            if index > g.count
                || duration <= g.threshold_us
                || duration > g.max_us
                || g.spikes.iter().any(|p| p.0 == index)
            {
                bail!("invalid spike")
            }
            g.spikes.push((index, duration));
            if g.spikes.len() > 256 {
                bail!("spike storage limit")
            }
        } else if r[0] == "S" {
            use crate::source_digest::{valid_digest, valid_digest_body, DIGEST_TAG};
            let mut fields = &r[..];
            let compile = r[1..].last().filter(|_| v2 && r.len() > 4).and_then(|s| compile(s));
            if compile.is_some() {
                fields = &fields[..fields.len() - 1];
            }
            let draft = v2 && fields.len() == 5 && fields[4] == "draft" && result.text == "editor";
            if draft {
                fields = &fields[..4];
            }
            let (instance, digest) = match fields {
                ["S", path, digest] if !v2 && valid_digest(digest) => {
                    (path.to_string(), digest.to_string())
                }
                ["S", prefix, suffix, digest] if v2 && valid_digest_body(digest) => {
                    let previous = result.sources.last().map_or("", |s| s.instance.as_str());
                    let prefix = integer(prefix, 0)? as usize;
                    let head = previous
                        .get(..prefix)
                        .ok_or_else(|| anyhow!("invalid source prefix"))?;
                    let instance = format!("{head}{suffix}");
                    if instance.as_str() <= previous {
                        bail!("unsorted source paths")
                    }
                    (instance, format!("{DIGEST_TAG}{digest}"))
                }
                _ => bail!("invalid source digest"),
            };
            if instance.is_empty()
                || instance.len() > 400
                || !instance
                    .bytes()
                    .all(|b| (32..=126).contains(&b) && b != b'|')
                || (!v2 && result.sources.iter().any(|s| s.instance == instance))
            {
                bail!("invalid source digest")
            }
            if result.sources.len() >= 128 {
                bail!("source digest limit")
            }
            result.sources.push(SourceDigest {
                instance,
                digest,
                draft,
                compile,
            });
        } else {
            bail!("unsupported payload row")
        }
    }
    for g in &result.metrics {
        if g.spikes.iter().map(|p| p.1 as u128).sum::<u128>() > g.total_us as u128 {
            bail!("spike durations exceed total")
        }
        if g.spikes.len() as u64 + g.overflow != g.spike_count {
            bail!("incomplete spikes")
        }
    }
    Ok(result)
}
fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &v in data {
        a = (a + v as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}
fn checksum(side: &str, script: &str, run: &str, raw: &[u8]) -> u32 {
    let mut v = format!("{side}|{script}|{run}\0").into_bytes();
    v.extend_from_slice(raw);
    adler32(&v)
}
pub fn encode_records(raw: &[u8], side: &str, script: &str, run: &str) -> Result<Vec<String>> {
    decode(raw)?;
    if side != "SERVER" && side != "CLIENT" {
        bail!("invalid side")
    }
    token(script)?;
    token(run)?;
    let sum = checksum(side, script, run, raw);
    let v2 = raw.starts_with(b"HTB2\n");
    let encoded: Vec<String> = if v2 {
        let mut plain = std::str::from_utf8(raw)?.replace('\n', "|");
        let mut chunks = Vec::new();
        while plain.len() > V2_CHUNK {
            let mut end = V2_CHUNK;
            while !plain.is_char_boundary(end) {
                end -= 1;
            }
            let rest = plain.split_off(end);
            chunks.push(format!("{plain}|END"));
            plain = rest;
        }
        chunks.push(format!("{plain}|END"));
        chunks
    } else {
        raw.chunks(V1_CHUNK).map(hex::encode).collect()
    };
    let count = encoded.len();
    let version = if v2 { 2 } else { 1 };
    Ok(encoded
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            format!(
                "{side}|{script}|BUF|{version}|{run}|{}|{count}|{}|{sum:08x}|{c}",
                i + 1,
                raw.len()
            )
        })
        .collect())
}
#[derive(Clone)]
struct Group {
    side: String,
    script: String,
    run: String,
    version: String,
    count: usize,
    size: usize,
    checksum: String,
    chunks: BTreeMap<usize, Vec<u8>>,
}

static TRANSPORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(SERVER|CLIENT)\|([^|\s]+)\|BUF\|([^|\s]+)\|").unwrap());

/// Keep the whole v2 record when saving a console snapshot, including embedded tabs and spaces.
pub(crate) fn transport_record(line: &str) -> Option<&str> {
    let found = TRANSPORT.captures(line)?;
    let record = &line[found.get(0)?.start()..];
    if &found[3] == "2" {
        Some(
            record
                .rfind("|END")
                .map_or(record, |end| &record[..end + 4]),
        )
    } else {
        record.split_whitespace().next()
    }
}

/// The console text a saved file stands for: its own text, the text of a console snapshot, or for
/// the printed result of `studio output` the snapshot that its `OUTPUT|` line names.
pub(crate) fn saved_console(text: String) -> Result<String> {
    if let Some(console) = snapshot_console(&text) {
        return Ok(console);
    }
    let named = text
        .lines()
        .rev()
        .filter(|line| line.starts_with("OUTPUT|"))
        .find_map(|line| line.split_once("|artifact="))
        .map(|(_, path)| PathBuf::from(path.trim()));
    let folder = dirs::home_dir().map(|home| home.join(".cache/harness/console"));
    let Some(path) = named.filter(|p| p.parent() == folder.as_deref()) else {
        return Ok(text);
    };
    if text.lines().any(|line| transport_record(line).is_some()) {
        return Ok(text);
    }
    let saved = std::fs::read_to_string(&path)
        .with_context(|| format!("the console snapshot {} is gone", path.display()))?;
    snapshot_console(&saved).ok_or_else(|| anyhow!("{} is not a console snapshot", path.display()))
}

/// The console and buffer lines of a `harness-console-v1` snapshot. The console may have lost
/// buffer lines that an earlier snapshot of the same run kept.
fn snapshot_console(text: &str) -> Option<String> {
    if !text.trim_start().starts_with('{') {
        return None;
    }
    let saved: Value = serde_json::from_str(text).ok()?;
    if saved["schema"] != "harness-console-v1" {
        return None;
    }
    let kept = saved["transport"].as_array().into_iter().flatten().filter_map(Value::as_str);
    Some(saved["console"].as_str().into_iter().chain(kept).collect::<Vec<_>>().join("\n"))
}

fn lower_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn transport_chunk(
    version: &str,
    text: &str,
    seq: usize,
    count: usize,
    size: usize,
) -> Result<Vec<u8>> {
    if version == "1" {
        if count != size.div_ceil(V1_CHUNK) {
            bail!("invalid chunk bounds")
        }
        if !lower_hex(text) || text.len() % 2 != 0 || text.len() > V1_CHUNK * 2 {
            bail!("invalid transport encoding")
        }
        let chunk = hex::decode(text)?;
        if chunk.len() != V1_CHUNK.min(size - (seq - 1) * V1_CHUNK) {
            bail!("truncated chunk")
        }
        return Ok(chunk);
    }

    let plain = text
        .strip_suffix("|END")
        .ok_or_else(|| anyhow!("truncated chunk"))?;
    if !(size.div_ceil(V2_CHUNK)..=size.div_ceil(V2_CHUNK - 3)).contains(&count)
        || plain.is_empty()
        || plain.len() > V2_CHUNK
        || (seq < count && plain.len() < V2_CHUNK - 3)
        || plain.chars().any(|c| c.is_control() && c != '\t')
    {
        bail!("invalid chunk bounds or encoding")
    }
    Ok(plain.replace('|', "\n").into_bytes())
}

/// The error for records of the expected script and run that carry the other side. Stopped
/// Edit is not a server, so the Jest driver prints CLIENT records there.
fn side_hint(found: &str) -> String {
    let jest = if found == "CLIENT" {
        "; Jest in stopped Edit emits CLIENT"
    } else {
        ""
    };
    format!("incorrect runtime prefix: this script and run printed {found} records{jest}; collect with side {found}")
}

/// Appended to `missing output` when a SERVER collection may be waiting on CLIENT records.
pub fn missing_hint(side: &str) -> &'static str {
    if side == "SERVER" {
        "; Jest in stopped Edit emits CLIENT, so collect a JestDriver run with side CLIENT"
    } else {
        ""
    }
}

pub struct Collector {
    expected: Option<(String, String, String)>,
    groups: Vec<Group>,
    pub errors: Vec<String>,
}
impl Collector {
    pub fn new(expected: Option<(String, String, String)>) -> Self {
        Self {
            expected,
            groups: Vec::new(),
            errors: Vec::new(),
        }
    }
    pub fn feed(&mut self, console: &str) {
        for line in console.lines() {
            if let Some(record) = transport_record(line) {
                let mut names = record.splitn(4, '|');
                let side = names.next().unwrap();
                let script = names.next().unwrap();
                let body = names.nth(1).unwrap();
                let outcome = (|| -> Result<()> {
                    let f: Vec<_> = body.splitn(7, '|').collect();
                    if f.len() != 7 {
                        bail!("truncated transport")
                    }
                    let (version, run) = (f[0], f[1]);
                    if let Some((expected_side, expected_script, expected_run)) = &self.expected {
                        if script != expected_script || run != expected_run {
                            return Ok(());
                        }
                        if side != expected_side {
                            bail!("{}", side_hint(side))
                        }
                    }
                    if !matches!(version, "1" | "2") {
                        bail!("unsupported transport")
                    }
                    token(script)?;
                    token(run)?;
                    let seq = integer(f[2], 1)? as usize;
                    let count = integer(f[3], 1)? as usize;
                    let size = integer(f[4], 1)? as usize;
                    if size > LIMIT || seq > count {
                        bail!("invalid chunk bounds")
                    }
                    if f[5].len() != 8 || !lower_hex(f[5]) {
                        bail!("invalid transport encoding")
                    }
                    let chunk = transport_chunk(version, f[6], seq, count, size)?;
                    let pos = self
                        .groups
                        .iter()
                        .position(|g| g.side == side && g.script == script && g.run == run);
                    let idx = match pos {
                        Some(i) => i,
                        None => {
                            if self.groups.len() >= 64 {
                                bail!("record limit")
                            }
                            self.groups.push(Group {
                                side: side.into(),
                                script: script.into(),
                                run: run.into(),
                                version: version.into(),
                                count,
                                size,
                                checksum: f[5].into(),
                                chunks: BTreeMap::new(),
                            });
                            self.groups.len() - 1
                        }
                    };
                    let g = &mut self.groups[idx];
                    if (g.version.as_str(), g.count, g.size, g.checksum.as_str())
                        != (version, count, size, f[5])
                        || g.chunks.get(&seq).is_some_and(|v| v != &chunk)
                    {
                        bail!("conflicting transport")
                    }
                    g.chunks.insert(seq, chunk);
                    Ok(())
                })();
                if let Err(e) = outcome {
                    let e = e.to_string();
                    if !self.errors.contains(&e) && self.errors.len() < 20 {
                        self.errors.push(e)
                    }
                }
            } else if line.contains("|BUF|")
                && !self
                    .errors
                    .iter()
                    .any(|e| e == "malformed transport record")
                && self.errors.len() < 20
            {
                self.errors.push("malformed transport record".into())
            }
        }
    }
    pub fn finish(&self) -> Result<Vec<Record>> {
        if !self.errors.is_empty() {
            bail!("{}", self.errors.join("; "))
        }
        if self.groups.is_empty() {
            bail!("missing output")
        }
        let mut out = Vec::new();
        for g in &self.groups {
            if g.chunks.len() != g.count {
                bail!("incomplete buffer")
            }
            let mut raw = Vec::with_capacity(g.size);
            for i in 1..=g.count {
                raw.extend_from_slice(
                    g.chunks
                        .get(&i)
                        .ok_or_else(|| anyhow!("incomplete buffer"))?,
                )
            }
            if raw.len() != g.size
                || (g.version == "2") != raw.starts_with(b"HTB2\n")
                || format!("{:08x}", checksum(&g.side, &g.script, &g.run, &raw)) != g.checksum
            {
                bail!("buffer integrity failure")
            }
            out.push(Record {
                side: g.side.clone(),
                script: g.script.clone(),
                run: g.run.clone(),
                result: decode(&raw)?,
            });
        }
        Ok(out)
    }
}
/// Compare the decoded runs' recorded digests with Studio, using editor text for a run that
/// loaded it.
pub fn freshness(
    rpc: &mut crate::studio_link::StudioRpc,
    records: &[Record],
) -> Result<Value> {
    let recorded: Vec<(String, String)> = records
        .iter()
        .flat_map(|r| r.result.sources.iter())
        .map(|s| (s.instance.clone(), s.digest.clone()))
        .collect();
    if records.iter().any(|r| r.result.text == "editor") {
        crate::source_digest::editor_freshness(rpc, &recorded)
    } else {
        crate::source_digest::studio_freshness(rpc, &recorded)
    }
}
/// One `CASE|` display row; rates the run could not read are left out.
fn case_row(case: &Case) -> String {
    let mut row = format!("CASE|{}|{}", case.id, case.status);
    for (name, value, unit) in [
        ("frame_rate", case.frame_rate, ""),
        ("worst_second", case.worst_rate, ""),
        ("target", case.target, ""),
        ("tolerance", case.tolerance, ""),
        ("physics_rate", case.physics_rate, ""),
        ("ping", case.ping_ms, "ms"),
    ] {
        if let Some(value) = value {
            row.push_str(&format!("|{name}={value}{unit}"));
        }
    }
    row.push_str(&format!("|passed={} failed={}", case.passed, case.failed));
    row
}
pub fn summary(records: &[Record]) -> String {
    use std::fmt::Write;

    let mut out = Vec::new();
    for r in records {
        let v = &r.result;
        let mut header = format!("{}|{}|{}|{}", r.side, r.script, v.id, v.status);
        for (name, value) in [
            ("passed", v.passed),
            ("failed", v.failed),
            ("skipped", v.skipped),
        ] {
            if value > 0 {
                write!(header, " {name}={value}").unwrap();
            }
        }
        if v.reason != "-" {
            write!(header, "|{}", v.reason).unwrap();
        }
        out.push(header);
        if v.text != "stored" {
            let drafts: Vec<_> = v
                .sources
                .iter()
                .filter(|s| s.draft)
                .map(|s| s.instance.as_str())
                .collect();
            let mut row = format!("TEXT|{}|drafts={}", v.text, drafts.len());
            if !drafts.is_empty() {
                write!(row, "|{}", drafts.join(",")).unwrap();
            }
            out.push(row);
        }
        for failure in &v.failures {
            let name = failure.name.as_deref().unwrap_or(&failure.id);
            out.push(format!("FAILED|{name}|{}", failure.reason));
        }
        let listed = v.failures.len() as u64;
        if listed > 0 && v.failed > listed {
            out.push(format!("FAILED|{} more not listed", v.failed - listed));
        }
        for case in &v.cases {
            out.push(case_row(case));
        }
        for m in &v.metrics {
            let mut row = format!(
                "{}/{}|{}|average={:.3}ms|count={}|max={:.3}ms",
                m.method,
                m.workload,
                m.kind,
                m.total_us as f64 / m.count as f64 / 1000.0,
                m.count,
                m.max_us as f64 / 1000.0
            );
            if m.window_us > 0 {
                write!(row, "|window={:.3}ms", m.window_us as f64 / 1000.0).unwrap();
            }
            if m.spike_count > 0 {
                write!(row, "|spikes={}", m.spike_count).unwrap();
            }
            if m.overflow > 0 {
                write!(row, "|overflow={}", m.overflow).unwrap();
            }
            out.push(row);
        }
    }
    out.join("\n")
}
fn avg(m: &Metric) -> BigRational {
    BigRational::new(BigInt::from(m.total_us), BigInt::from(m.count))
}
/// Nanoseconds per operation of a metric that declares its operations.
fn per_operation(m: &Metric) -> Option<f64> {
    let operations = BigInt::from(m.count) * m.operations?;
    Some(f(&BigRational::new(BigInt::from(m.total_us) * 1000, operations)))
}
/// How the compiler settings of the sources `record` timed can make its timings differ from a
/// live game. Those are its subjects, or its driver when it lists none.
fn compile_notes(record: &Record) -> Vec<String> {
    let driver = format!("/{}", crate::studio_write::escape_segment(&record.script));
    let (drivers, subjects): (Vec<_>, Vec<_>) = record
        .result
        .sources
        .iter()
        .partition(|s| s.instance.ends_with(&driver));
    let timed = if subjects.is_empty() { drivers } else { subjects };
    // Stopped Edit prints CLIENT too, but code under these services is live only on servers.
    let server = |path: &str| {
        path.starts_with("ServerScriptService/") || path.starts_with("ServerStorage/")
    };
    let note = |why: &str, applies: &dyn Fn(&SourceDigest, Compile) -> bool| {
        let named: Vec<&str> = timed
            .iter()
            .filter(|s| s.compile.is_some_and(|c| applies(s, c)))
            .map(|s| s.instance.as_str())
            .collect();
        let more = match named.len().saturating_sub(NOTE_SOURCES) {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        let listed = named[..named.len().min(NOTE_SOURCES)].join(", ");
        (!named.is_empty()).then(|| format!("{listed}{more}: {why}"))
    };
    [
        note(
            "no --!optimize 2. Studio compiles at level 1 and live games at level 2, so a local function helper can look slower here than it is live.",
            &|_, c| c.optimize != Some(2),
        ),
        note(
            "--!native on the client. Studio runs it natively and PC, console and iOS do not, so it looks faster here than it is there.",
            &|s, c| record.side == "CLIENT" && c.native && !server(&s.instance),
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}
fn f(v: &BigRational) -> f64 {
    v.to_f64().unwrap_or(if v.is_negative() {
        f64::NEG_INFINITY
    } else {
        f64::INFINITY
    })
}
pub(crate) fn compare_evidence(
    records: &[Record],
    baseline: &str,
    candidate: &str,
    controls: &[String],
) -> Result<Value> {
    token(baseline)?;
    token(candidate)?;
    if baseline == candidate {
        bail!("comparison methods must differ")
    }
    if controls.len() > 8 {
        bail!("at most 8 control methods")
    }
    for (i, c) in controls.iter().enumerate() {
        token(c)?;
        if c == baseline || c == candidate || controls[..i].contains(c) {
            bail!("control methods must differ from each other, the baseline and the candidate")
        }
    }
    let mut groups = Vec::new();
    let mut models = Vec::new();
    for r in records {
        let v = &r.result;
        if v.status != "pass" || v.failed != 0 || v.skipped != 0 {
            bail!("comparison requires complete passing results")
        }
        let before: BTreeMap<_, _> = v
            .metrics
            .iter()
            .filter(|m| m.method == baseline)
            .map(|m| ((m.workload.as_str(), m.kind.as_str()), m))
            .collect();
        let after: BTreeMap<_, _> = v
            .metrics
            .iter()
            .filter(|m| m.method == candidate)
            .map(|m| ((m.workload.as_str(), m.kind.as_str()), m))
            .collect();
        if before.is_empty() || !before.keys().eq(after.keys()) {
            bail!("comparison requires matching workload/kind groups")
        }
        for (k, b) in &before {
            let a = after[k];
            if (a.count, a.threshold_us, a.operations) != (b.count, b.threshold_us, b.operations) {
                bail!("comparison count/threshold/operations mismatch")
            }
        }
        let mut arms = Vec::new();
        for control in controls {
            let arm: BTreeMap<_, _> = v
                .metrics
                .iter()
                .filter(|m| &m.method == control)
                .map(|m| ((m.workload.as_str(), m.kind.as_str()), m))
                .collect();
            if !before.keys().eq(arm.keys()) {
                bail!("control {control} requires the baseline's workload/kind groups")
            }
            for (k, b) in &before {
                let c = arm[k];
                if (c.count, c.threshold_us, c.operations)
                    != (b.count, b.threshold_us, b.operations)
                {
                    bail!("control {control} count/threshold/operations mismatch")
                }
            }
            arms.push(arm);
        }
        for ((workload, kind), b) in &before {
            let a = after[&(*workload, *kind)];
            let base = avg(b);
            let change = avg(a) - &base;
            let delta_percent =
                (!base.is_zero()).then(|| f(&(&change / &base * BigInt::from(100))));
            let candidate_us = f(&avg(a));
            let max_delta_us = a.max_us as i64 - b.max_us as i64;
            let spike_delta = a.spike_count as i64 - b.spike_count as i64;
            let (noise_us, within_noise) = if arms.is_empty() {
                (None, None)
            } else {
                let averages: Vec<BigRational> = std::iter::once(base.clone())
                    .chain(arms.iter().map(|arm| avg(arm[&(*workload, *kind)])))
                    .collect();
                let low = averages.iter().min().unwrap();
                let high = averages.iter().max().unwrap();
                let spread = high - low;
                (Some(f(&spread)), Some(change.abs() <= spread))
            };
            let mut group = serde_json::json!({
                "workload": workload, "kind": kind, "count": b.count, "threshold_us": b.threshold_us,
                "base_us": f(&base), "candidate_us": candidate_us, "delta_us": f(&change),
                "delta_percent": delta_percent, "max_delta_us": max_delta_us, "spike_delta": spike_delta,
                "noise_us": noise_us, "within_noise": within_noise,
            });
            if let (Some(base), Some(candidate)) = (per_operation(b), per_operation(a)) {
                group["operations"] = b.operations.into();
                group["base_ns_per_operation"] = base.into();
                group["candidate_ns_per_operation"] = candidate.into();
            }
            groups.push(group);
        }
        let workloads: std::collections::BTreeSet<_> = before.keys().map(|(w, _)| *w).collect();
        for workload in workloads {
            if !["setup", "script", "teardown"]
                .iter()
                .all(|k| before.contains_key(&(workload, *k)))
            {
                models.push(serde_json::json!({"workload":workload,"status":"unavailable","requires":"paired setup/script/teardown and production reuse"}));
                continue;
            }
            let delta = |kind| avg(after[&(workload, kind)]) - avg(before[&(workload, kind)]);
            let fixed = delta("setup") + delta("teardown");
            let per = delta("script");
            let crossover = if per.is_negative() {
                let x = &fixed / (-&per);
                let mut n = x.numer() / x.denom();
                if x.is_positive() && x.numer() % x.denom() != BigInt::zero() {
                    n += 1
                }
                n.max(BigInt::one()).to_string()
            } else if per.is_zero() && !fixed.is_positive() {
                "1".into()
            } else {
                "none".into()
            };
            models.push(serde_json::json!({"workload":workload,"status":"conditional-estimate","fixed_delta_us":f(&fixed),"per_use_delta_us":f(&per),"late_break_even_uses":crossover,"requires":"one-time setup/teardown and equal work per script sample; CPU claims also require non-yielding regions"}));
        }
    }
    if groups.is_empty() {
        bail!("missing comparison results")
    }
    let limits = "Timing arithmetic only; require equivalent results or accepted error, comparable data/environment/batching, production frequency/reuse, memory/GC, bytes, and actual consuming-path evidence before selecting a representation";
    let noise = if controls.is_empty() {
        serde_json::json!({"status": "unavailable", "requires": "a no-change control arm in the same run"})
    } else {
        serde_json::json!({"status": "measured", "controls": controls, "band": "max minus min of the baseline and control averages; a delta inside it is within noise"})
    };
    let mut out = serde_json::json!({"groups": groups, "noise": noise, "timing_models": models, "limits": limits});
    let notes: Vec<String> = records.iter().flat_map(compile_notes).collect();
    if !notes.is_empty() {
        out["notes"] = notes.into();
    }
    Ok(out)
}
