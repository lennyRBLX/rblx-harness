use anyhow::{anyhow, bail, Result};
use clap::Parser;
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    fs,
    path::PathBuf,
    sync::LazyLock,
};

pub const LIMIT: usize = 65536;
const V1_CHUNK: usize = 512;
const V2_CHUNK: usize = 8192;
const MAX_INTEGER: u64 = (1u64 << 53) - 1;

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
    pub spikes: Vec<(u64, u64)>,
}
/// One spec or subject source recorded with a run: escaped instance path and digest.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceDigest {
    pub instance: String,
    pub digest: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Failure {
    pub id: String,
    pub reason: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BufferResult {
    pub id: String,
    pub status: String,
    pub passed: u64,
    pub failed: u64,
    pub skipped: u64,
    pub reason: String,
    pub metrics: Vec<Metric>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<Failure>,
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
        metrics: Vec::new(),
        failures: Vec::new(),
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
        if r[0] == "F" && v2 && r.len() == 3 {
            if result.status == "pass"
                || result.failures.len() >= 16
                || result.failures.len() as u64 >= result.failed
            {
                bail!("invalid failure detail count")
            }
            result.failures.push(Failure {
                id: token(r[1])?.into(),
                reason: reason(r[2])?.into(),
            });
        } else if r[0] == "M" && r.len() == 11 {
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
            let n: Vec<u64> = r[4..]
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
            let (instance, digest) = match r.as_slice() {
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
            result.sources.push(SourceDigest { instance, digest });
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
            if (a.count, a.threshold_us) != (b.count, b.threshold_us) {
                bail!("comparison count/threshold mismatch")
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
                if (arm[k].count, arm[k].threshold_us) != (b.count, b.threshold_us) {
                    bail!("control {control} count/threshold mismatch")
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
            groups.push(serde_json::json!({
                "workload": workload, "kind": kind, "count": b.count, "threshold_us": b.threshold_us,
                "base_us": f(&base), "candidate_us": candidate_us, "delta_us": f(&change),
                "delta_percent": delta_percent, "max_delta_us": max_delta_us, "spike_delta": spike_delta,
                "noise_us": noise_us, "within_noise": within_noise,
            }));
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
    Ok(serde_json::json!({"groups": groups, "noise": noise, "timing_models": models, "limits": limits}))
}

pub fn historical(text: &str) -> Result<Vec<Value>> {
    let stripped = text.trim();
    let rows: Vec<Value> = if stripped.starts_with('{') {
        vec![serde_json::from_str(stripped)?]
    } else {
        text.lines()
            .filter_map(|line| line.split_once("TEST|").map(|(_, v)| v))
            .map(|v| serde_json::from_str(v).map_err(Into::into))
            .collect::<Result<_>>()?
    };
    if rows.len() > 64 {
        bail!("historical result limit")
    }
    for value in &rows {
        let obj = value
            .as_object()
            .ok_or_else(|| anyhow!("unsupported historical result"))?;
        let status = obj.get("status").and_then(Value::as_str).unwrap_or("");
        if !["pass", "fail", "unrun"].contains(&status) {
            bail!("unsupported historical result")
        }
        let mut counts = [0u64; 3];
        for (i, key) in ["passed", "failed", "skipped"].iter().enumerate() {
            let v = obj.get(*key).ok_or_else(|| anyhow!("'{key}'"))?;
            let s = match v {
                Value::String(s) => s.clone(),
                _ => v.to_string(),
            };
            counts[i] = integer(&s, 0)?;
        }
        if status == "pass" && (counts[0] == 0 || counts[1] != 0) {
            bail!("invalid historical pass")
        }
    }
    if rows.is_empty() {
        bail!("missing historical results")
    }
    Ok(rows)
}

#[derive(Parser)]
#[command(about = "Summarize historical TEST JSON.")]
struct Args {
    input: PathBuf,
    #[arg(long, required = true)]
    historical: bool,
}
pub fn run(args: &[OsString]) -> Result<i32> {
    let mut argv = vec![OsString::from("harness profile results")];
    argv.extend_from_slice(args);
    let a = match Args::try_parse_from(argv) {
        Ok(a) => a,
        Err(e) => {
            let code = if e.use_stderr() { 2 } else { 0 };
            e.print()?;
            return Ok(code);
        }
    };
    let action = (|| -> Result<i32> {
        let text = fs::read_to_string(&a.input)?;
        let rows = historical(&text)?;
        for r in &rows {
            let repr = |key: &str| match &r[key] {
                Value::String(s) => s.clone(),
                v => v.to_string(),
            };
            let suffix = match r.get("reason") {
                Some(Value::String(s)) if !s.is_empty() => format!("|{}", reason(s)?),
                _ => String::new(),
            };
            println!(
                "HISTORICAL|legacy-status={}|passed={} failed={} skipped={}{}",
                repr("status"),
                repr("passed"),
                repr("failed"),
                repr("skipped"),
                suffix
            );
        }
        Ok(if rows.iter().all(|r| r["status"] == "pass") {
            0
        } else {
            2
        })
    })();
    match action {
        Ok(code) => Ok(code),
        Err(e) => {
            println!("RESULT|rejected|{e}");
            Ok(2)
        }
    }
}
