mod micro;
pub(crate) use micro::microprofiler_flamegraph;

use anyhow::{ensure, Context, Result};
use font8x8::{UnicodeFonts, BASIC_FONTS, LATIN_FONTS};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{io::Read, path::Path};

const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_NODES: usize = 500_000;
const MAX_LEVELS: usize = 32;
const WIDTH: usize = 1200;
const MARGIN: usize = 24;
const ROW: usize = 24;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Export {
    version: u32,
    session_start_time: Option<u64>,
    session_end_time: Option<u64>,
    categories: Vec<Category>,
    nodes: Vec<Node>,
    functions: Vec<Function>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Category {
    name: String,
    node_id: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Node {
    total_duration: u64,
    function_ids: Option<Vec<usize>>,
    node_ids: Option<Vec<usize>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Function {
    name: Option<String>,
    source: Option<String>,
    line: Option<i64>,
    #[serde(default)]
    flags: u64,
    total_duration: Option<u64>,
}

#[derive(Clone, Copy)]
struct Frame {
    node: usize,
    function: Option<usize>,
    parent: Option<usize>,
    category: usize,
    depth: usize,
    left_us: u64,
    self_us: u64,
}

#[derive(Default)]
struct Aggregate {
    self_us: u64,
    inclusive_us: u64,
    nodes: usize,
    example: Option<usize>,
}

struct Profile {
    data: Export,
    frames: Vec<Frame>,
    totals: Vec<Aggregate>,
    cpu_us: u64,
    category_self_us: u64,
}

fn index(id: usize, count: usize, kind: &str) -> Result<usize> {
    ensure!(
        (1..=count).contains(&id),
        "{kind} id {id} out of range 1..{count}"
    );
    Ok(id - 1)
}

fn add(a: u64, b: u64) -> Result<u64> {
    a.checked_add(b).context("profile CPU duration overflow")
}

fn clip(text: &str, chars: usize) -> String {
    let mut it = text.chars();
    let mut s: String = it.by_ref().take(chars).collect();
    if it.next().is_some() {
        s.push('…')
    }
    s
}

impl Profile {
    fn parse(text: &[u8]) -> Result<Self> {
        // Syntax first: a truncated file reports invalid JSON, not the first missing field.
        let value: serde_json::Value =
            serde_json::from_slice(text).context("invalid profile JSON")?;
        let data: Export = serde_json::from_value(value)
            .context("expected a Roblox Script Profiler v2 JSON export")?;
        ensure!(
            data.version == 2,
            "expected Script Profiler Version 2, found {}",
            data.version
        );
        ensure!(
            data.nodes.len() <= MAX_NODES
                && data.functions.len() <= MAX_NODES
                && data.categories.len() <= MAX_NODES,
            "profile exceeds {MAX_NODES} entries in one table"
        );
        if let (Some(start), Some(end)) = (data.session_start_time, data.session_end_time) {
            ensure!(end >= start, "session end precedes its start");
        }

        let mut seen = vec![false; data.nodes.len()];
        let mut active = vec![0usize; data.functions.len()];
        let mut totals: Vec<Aggregate> = (0..data.functions.len())
            .map(|_| Aggregate::default())
            .collect();
        let mut frames: Vec<Frame> = Vec::with_capacity(data.nodes.len());
        let mut cpu_us = 0;
        let mut category_self_us = 0;
        let mut edges = 0usize;
        enum Visit {
            Enter(Frame),
            Leave(usize),
        }

        for (category, cat) in data.categories.iter().enumerate() {
            let root = index(cat.node_id, data.nodes.len(), "category node")?;
            let mut stack = vec![Visit::Enter(Frame {
                node: root,
                function: None,
                parent: None,
                category,
                depth: 0,
                left_us: cpu_us,
                self_us: 0,
            })];
            cpu_us = add(cpu_us, data.nodes[root].total_duration)?;
            while let Some(next) = stack.pop() {
                let mut frame = match next {
                    Visit::Enter(frame) => frame,
                    Visit::Leave(fid) => {
                        active[fid] -= 1;
                        continue;
                    }
                };
                ensure!(
                    !std::mem::replace(&mut seen[frame.node], true),
                    "node {} has a cycle or more than one parent",
                    frame.node + 1
                );
                let node = &data.nodes[frame.node];
                let children = node.node_ids.as_deref().unwrap_or_default();
                let ids = node.function_ids.as_deref().unwrap_or_default();
                ensure!(
                    node.node_ids.is_some() == node.function_ids.is_some()
                        && children.len() == ids.len(),
                    "node {} has mismatched NodeIds and FunctionIds",
                    frame.node + 1
                );
                edges += children.len();
                ensure!(
                    edges <= data.nodes.len().saturating_sub(data.categories.len()),
                    "too many edges for a category call tree"
                );
                let at = frames.len();
                if let Some(fid) = frame.function {
                    if active[fid] == 0 {
                        // A recursive callee lies inside the outer occurrence's inclusive width.
                        totals[fid].inclusive_us =
                            add(totals[fid].inclusive_us, node.total_duration)?;
                    }
                    active[fid] += 1;
                    stack.push(Visit::Leave(fid));
                }
                let mut used = 0;
                for (&child_id, &function_id) in children.iter().zip(ids) {
                    let child = index(child_id, data.nodes.len(), "child node")?;
                    let fid = index(function_id, data.functions.len(), "function")?;
                    let left_us = add(frame.left_us, used)?;
                    used = add(used, data.nodes[child].total_duration)?;
                    ensure!(
                        used <= node.total_duration,
                        "children exceed node {} inclusive duration",
                        frame.node + 1
                    );
                    stack.push(Visit::Enter(Frame {
                        node: child,
                        function: Some(fid),
                        parent: Some(at),
                        category,
                        depth: frame.depth + 1,
                        left_us,
                        self_us: 0,
                    }));
                }
                frame.self_us = node.total_duration - used;
                if let Some(fid) = frame.function {
                    let a = &mut totals[fid];
                    a.nodes += 1;
                    a.self_us = add(a.self_us, frame.self_us)?;
                    if a.example
                        .is_none_or(|old| frames[old].self_us < frame.self_us)
                    {
                        a.example = Some(at);
                    }
                } else {
                    category_self_us = add(category_self_us, frame.self_us)?;
                }
                frames.push(frame);
            }
        }
        ensure!(
            frames.len() == data.nodes.len(),
            "Nodes contains entries unreachable from Categories"
        );
        Ok(Self {
            data,
            frames,
            totals,
            cpu_us,
            category_self_us,
        })
    }

    fn name(&self, fid: usize) -> String {
        self.data.functions[fid]
            .name
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| clip(s, 96))
            .unwrap_or_else(|| format!("anonymous#{}", fid + 1))
    }

    fn example_stack(&self, mut at: usize) -> Value {
        let leaf = self.frames[at];
        let mut chain = Vec::new();
        while chain.len() < 12 {
            let frame = self.frames[at];
            let Some(fid) = frame.function else { break };
            chain.push(json!({"id":fid+1,"name":self.name(fid)}));
            at = frame.parent.unwrap();
        }
        chain.reverse();
        json!({
            "category": clip(&self.data.categories[leaf.category].name, 96),
            "omitted_outer_frames": leaf.depth - chain.len(),
            "functions": chain,
        })
    }

    fn summary(&self) -> Value {
        let elapsed = self
            .data
            .session_end_time
            .zip(self.data.session_start_time)
            .map(|(e, s)| e - s);
        let categories: Vec<_> = self
            .data
            .categories
            .iter()
            .take(32)
            .map(|category| {
                json!({
                    "name": clip(&category.name, 96),
                    "cpu_us": self.data.nodes[category.node_id - 1].total_duration,
                })
            })
            .collect();
        json!({
            "version": 2,
            "total_cpu_us": self.cpu_us,
            "session_duration_ms": elapsed,
            "category_self_us": self.category_self_us,
            "category_count": self.data.categories.len(),
            "categories": categories,
            "node_count": self.data.nodes.len(),
            "function_count": self.totals.iter().filter(|a| a.nodes > 0).count(),
        })
    }

    fn ranking(&self) -> Vec<usize> {
        let mut ids: Vec<_> = (0..self.totals.len())
            .filter(|&i| self.totals[i].nodes > 0)
            .collect();
        ids.sort_by_key(|&i| {
            (
                std::cmp::Reverse(self.totals[i].self_us),
                std::cmp::Reverse(self.totals[i].inclusive_us),
                i,
            )
        });
        ids
    }
}

fn load(root: &Path, path: &str) -> Result<Profile> {
    let (_, file) = crate::open_project_file(root, path, MAX_BYTES)?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "profile exceeds 64 MiB");
    Profile::parse(&bytes)
}

pub(crate) fn script_hotspots(root: &Path, path: &str, limit: usize) -> Result<Value> {
    ensure!((1..=100).contains(&limit), "hotspot limit must be 1..100");
    let profile = load(root, path)?;
    let ranked = profile.ranking();
    let rows: Vec<_> = ranked
        .iter()
        .take(limit)
        .map(|&i| {
            let function = &profile.data.functions[i];
            let total = &profile.totals[i];
            json!({
                "function_id": i + 1,
                "name": profile.name(i),
                "source": function.source.as_deref().map(|s| clip(s, 384)),
                "line": function.line,
                "flags": function.flags,
                "native": function.flags & 1 != 0,
                "plugin": function.flags & 2 != 0,
                "self_us": total.self_us,
                "inclusive_us": total.inclusive_us,
                "exported_total_us": function.total_duration,
                "call_nodes": total.nodes,
                "example_stack": profile.example_stack(total.example.unwrap())
            })
        })
        .collect();
    let mut out = profile.summary();
    out["hotspots"] = json!(rows);
    out["omitted_functions"] = json!(ranked.len().saturating_sub(limit));
    out["inclusive_basis"] =
        json!("CPU time with this function on the stack; recursive descendants count once");
    Ok(out)
}

const INK: [u8; 3] = [29, 45, 57];
const MUTED: [u8; 3] = [79, 97, 109];
const BG: [u8; 3] = [250, 250, 246];
const CATEGORY: [u8; 3] = [35, 77, 89];
const COLORS: [[u8; 3]; 8] = [
    [244, 184, 116],
    [140, 205, 191],
    [237, 159, 146],
    [167, 186, 220],
    [238, 203, 128],
    [180, 207, 158],
    [204, 180, 213],
    [142, 202, 220],
];

struct Canvas {
    height: usize,
    rgb: Vec<u8>,
}

impl Canvas {
    fn new(height: usize) -> Self {
        Self {
            height,
            rgb: BG.repeat(WIDTH * height),
        }
    }

    fn rectangle(&mut self, x: usize, y: usize, width: usize, height: usize, color: [u8; 3]) {
        for row in y..(y + height).min(self.height) {
            let pixels =
                &mut self.rgb[(row * WIDTH + x) * 3..(row * WIDTH + (x + width).min(WIDTH)) * 3];
            for pixel in pixels.chunks_exact_mut(3) {
                pixel.copy_from_slice(&color);
            }
        }
    }

    fn label(&mut self, x: usize, y: usize, width: usize, text: &str, color: [u8; 3], size: usize) {
        for (col, ch) in text.chars().take(width / size).enumerate() {
            let glyph = BASIC_FONTS
                .get(ch)
                .or_else(|| LATIN_FONTS.get(ch))
                .unwrap_or_else(|| BASIC_FONTS.get('?').unwrap());
            for (row, bits) in glyph.iter().enumerate() {
                for bit in 0..8 {
                    if bits & (1 << bit) != 0 {
                        self.rectangle(
                            x + col * size + bit * size / 8,
                            y + row * size / 8,
                            (bit + 1) * size / 8 - bit * size / 8,
                            (row + 1) * size / 8 - row * size / 8,
                            color,
                        );
                    }
                }
            }
        }
    }

    fn png(self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, WIDTH as u32, self.height as u32);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header()?.write_image_data(&self.rgb)?;
        }
        Ok(bytes)
    }
}

struct FlameBar {
    depth: usize,
    start_fraction: f64,
    end_fraction: f64,
    label: String,
    color_id: Option<usize>,
}

fn render_flamegraph(
    title: &str,
    subtitle: &str,
    legend: &str,
    levels: usize,
    empty: Option<&str>,
    bars: impl Iterator<Item = FlameBar>,
) -> Result<(Value, Vec<u8>)> {
    let visible = levels.clamp(1, MAX_LEVELS);
    let top = 80;
    let plot = WIDTH - MARGIN * 2;
    let mut image = Canvas::new(top + visible * ROW + 52);
    image.label(MARGIN, 18, plot, title, INK, 16);
    image.label(MARGIN, 49, plot, subtitle, MUTED, 11);
    if let Some(message) = empty {
        image.label(MARGIN, top, plot, message, MUTED, 12);
    }
    let (mut drawn, mut narrow, mut deep) = (0, 0, 0);
    let pixel = |fraction: f64| (fraction.clamp(0.0, 1.0) * plot as f64) as usize;
    for bar in bars {
        if bar.depth >= MAX_LEVELS {
            deep += 1;
            continue;
        }
        let x = pixel(bar.start_fraction);
        let width = pixel(bar.end_fraction).saturating_sub(x);
        if width == 0 {
            narrow += 1;
            continue;
        }
        drawn += 1;
        let y = top + (visible - 1 - bar.depth) * ROW;
        let (color, ink) = bar.color_id.map_or((CATEGORY, [255, 255, 255]), |id| {
            (COLORS[id % COLORS.len()], INK)
        });
        image.rectangle(
            MARGIN + x,
            y,
            width.saturating_sub(1).max(1),
            ROW - 2,
            color,
        );
        if width >= 18 {
            image.label(MARGIN + x + 4, y + 5, width - 8, &bar.label, ink, 12);
        }
    }
    let footer = top + visible * ROW + 8;
    image.label(MARGIN, footer, plot, legend, MUTED, 11);
    if deep + narrow > 0 {
        let note = format!(
            "{narrow} zero/subpixel frames and {deep} frames beyond the displayed depth omitted."
        );
        image.label(MARGIN, footer + 18, plot, &note, MUTED, 10);
    }
    let layout = json!({
        "width": WIDTH, "height": image.height, "drawn_nodes": drawn,
        "subpixel_or_zero_nodes": narrow, "depth_clipped_nodes": deep,
        "total_levels": levels, "visible_levels": levels.min(MAX_LEVELS),
        "layout": legend
    });
    Ok((layout, image.png()?))
}

pub(crate) fn script_flamegraph(root: &Path, path: &str) -> Result<(Value, Vec<u8>)> {
    let profile = load(root, path)?;
    let levels = profile
        .frames
        .iter()
        .map(|f| f.depth + 1)
        .max()
        .unwrap_or(0);
    let subtitle = format!(
        "{:.3} ms sampled CPU   |   {} categories   |   {} call-tree nodes",
        profile.cpu_us as f64 / 1000.,
        profile.data.categories.len(),
        profile.frames.len()
    );
    let scale = profile.cpu_us.max(1) as f64;
    let bars = profile.frames.iter().map(|frame| {
        let label = match frame.function {
            Some(fid) => {
                let f = &profile.data.functions[fid];
                match (&f.name, &f.source) {
                    (name, Some(source)) if name.as_deref().unwrap_or("").is_empty() => {
                        let mut label =
                            clip(source.rsplit(['.', '/', '\\']).next().unwrap_or(source), 80);
                        if let Some(line) = f.line {
                            label.push_str(&format!(":{line}"));
                        }
                        label
                    }
                    _ => profile.name(fid),
                }
            }
            None => clip(&profile.data.categories[frame.category].name, 96),
        };
        FlameBar {
            depth: frame.depth,
            start_fraction: frame.left_us as f64 / scale,
            end_fraction: (frame.left_us + profile.data.nodes[frame.node].total_duration) as f64
                / scale,
            label,
            color_id: frame.function,
        }
    });
    let (layout, png) = render_flamegraph(
        "Script Profiler flamegraph",
        &subtitle,
        "Read upward from each category. Frame width shows inclusive sampled CPU time.",
        levels,
        (profile.cpu_us == 0).then_some("No sampled CPU time in this capture"),
        bars,
    )?;
    let mut meta = profile.summary();
    meta["image"] = layout;
    Ok((meta, png))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Cursor};

    const FIXTURE: &[u8] = include_bytes!("../../tests/fixtures/script-profiler-v2.json");

    #[test]
    fn aggregates_sampled_cpu_and_preserves_recursive_call_sites() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("capture.json"), FIXTURE).unwrap();
        let root = root.path().canonicalize().unwrap();
        let out = script_hotspots(&root, "capture.json", 2).unwrap();
        assert_eq!(out["total_cpu_us"], 1500);
        assert_eq!(out["category_self_us"], 100);
        assert_eq!(out["session_duration_ms"], 10);
        assert_eq!(out["omitted_functions"], 1);
        let first = &out["hotspots"][0];
        assert_eq!(first["function_id"], 3);
        assert_eq!(first["self_us"], 750);
        assert_eq!(first["inclusive_us"], 750);
        assert_eq!(first["native"], true);
        assert_eq!(first["line"], 12);
        assert_eq!(first["example_stack"]["category"], "Parallel Luau");
        assert_eq!(out["hotspots"][1]["self_us"], 450);
        assert_eq!(out["hotspots"][1]["inclusive_us"], 700);
        let p = Profile::parse(FIXTURE).unwrap();
        let nested = p.frames.iter().position(|f| f.node == 3).unwrap();
        let stack = p.example_stack(nested);
        let ids: Vec<_> = stack["functions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["id"].as_u64().unwrap())
            .collect();
        assert_eq!(ids, vec![1, 1, 3]);
        assert!(script_hotspots(&root, "../outside.json", 1).is_err());
        assert!(script_hotspots(&root, "capture.json", 101).is_err());
    }

    #[test]
    fn flamegraph_png_encodes_category_widths_and_nested_frames() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("capture.json"), FIXTURE).unwrap();
        let (meta, png) =
            script_flamegraph(&dir.path().canonicalize().unwrap(), "capture.json").unwrap();
        assert_eq!(meta["image"]["drawn_nodes"], 7);
        let mut reader = png::Decoder::new(Cursor::new(&png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!(info.width as usize, WIDTH);
        assert_eq!(info.color_type, png::ColorType::Rgb);
        let pixel = |x, y| &pixels[(y * WIDTH + x) * 3..(y * WIDTH + x) * 3 + 3];
        assert_eq!(pixel(MARGIN, 80 + 3 * ROW), CATEGORY);
        assert_eq!(pixel(MARGIN + 769, 80 + 3 * ROW), CATEGORY);
        assert_eq!(pixel(MARGIN, 80 + 2 * ROW), COLORS[0]);
        assert_eq!(pixel(MARGIN + 769, 80 + 2 * ROW), COLORS[2]);
        assert_eq!(pixel(MARGIN, 80), COLORS[2]);
        assert_eq!(pixel(MARGIN + 600, 80 + 2 * ROW), COLORS[1]);
        assert_eq!(pixel(MARGIN + 750, 80 + 2 * ROW), BG);
    }

    #[test]
    fn rejects_inconsistent_call_trees_and_accepts_empty_capture() {
        let original: Value = serde_json::from_slice(FIXTURE).unwrap();
        for (field, value) in [
            ("FunctionIds", json!([1])),
            ("NodeIds", json!([9, 2])),
            ("NodeIds", json!([1, 2])),
            ("NodeIds", json!([5, 5])),
            ("TotalDuration", json!(12)),
        ] {
            let mut bad = original.clone();
            bad["Nodes"][0][field] = value;
            assert!(
                Profile::parse(&serde_json::to_vec(&bad).unwrap()).is_err(),
                "{field}"
            );
        }
        let empty = br#"{"Version":2,"Nodes":[],"Functions":[],"Categories":[]}"#;
        assert_eq!(Profile::parse(empty).unwrap().cpu_us, 0);
    }
}
