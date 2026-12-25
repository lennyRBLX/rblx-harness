//! Count a MicroProfiler capture's FastCluster work and tell geometry rebuilds from checks.

use super::physics::EDGE_MS;
use super::{captured, interval, is_measured, thread_events, timer_names, Window};
use crate::profile::num;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{collections::HashMap, mem};

/// Key and scope of each row, in reply order.
const ROWS: [(&str, &str); 8] = [
    ("entity", "FastCluster::updateEntity"),
    ("instance", "updateInstanceData"),
    ("materials", "updateCompositeTextureMaterials"),
    ("geometry", "FastCluster::updateGeometry"),
    ("rebuild", "FastCluster::finalizeSkinningAndEntities"),
    ("finish", "FastCluster::finishUpdatingGeometry"),
    ("prepare", "updateInvalidatedFastClusters"),
    ("instanced", "updateInstancedClusters2"),
];
const ENTITY: usize = 0;
const INSTANCE: usize = 1;
const MATERIALS: usize = 2;
const GEOMETRY: usize = 3;
const REBUILD: usize = 4;
const PREPARE: usize = 6;
/// The leading rows that count cluster work; `prepare` and `instanced` also run in quiet frames.
const WORK_ROWS: usize = 6;
const MAX_PASSES: usize = 5;
const METRIC: &str = "Scope entries and inclusive milliseconds on CPU threads in the measured \
frames. calls counts entries; total_ms and worst_ms come from calls that closed in a measured \
frame. A geometry pass is one FastCluster::updateGeometry call; rebuilt is true when \
FastCluster::finalizeSkinningAndEntities entered on its thread since that thread's previous pass. \
control counts the frames before the marker window; when it is not quiet, the window holds work \
the marker did not cause. Saved captures hold no scope labels, so a pass does not name its \
cluster.";

#[derive(Clone, Copy, Default)]
struct Tally {
    calls: usize,
    total_ms: f64,
    worst_ms: f64,
}

struct Pass {
    index: usize,
    thread: usize,
    ms: f64,
    rebuilt: bool,
}

enum Edge {
    Entered,
    Closed { ms: f64, rebuilt: bool },
}

/// One thread's open rows as timer ID and enter time, and whether a rebuild entered since its
/// last geometry exit.
#[derive(Default)]
struct Lane {
    open: Vec<(u64, f64)>,
    rebuild: bool,
}

impl Lane {
    /// Read one event of `row`. An exit closes the innermost open call of its timer, and gives
    /// nothing when the capture missed the enter.
    fn event(&mut self, row: usize, kind: u64, id: u64, time: f64) -> Option<Edge> {
        if kind == 1 {
            self.open.push((id, time));
            self.rebuild |= row == REBUILD;
            return Some(Edge::Entered);
        }
        let rebuilt = row == GEOMETRY && mem::take(&mut self.rebuild);
        let at = self.open.iter().rposition(|call| call.0 == id)?;
        let ms = time - self.open[at].1;
        self.open.truncate(at);
        Some(Edge::Closed { ms, rebuilt })
    }
}

fn row_of(name: &str) -> Option<usize> {
    ROWS.iter().position(|(_, scope)| {
        name.strip_suffix(scope)
            .is_some_and(|outer| outer.is_empty() || outer.ends_with("::"))
    })
}

fn rounded(ms: f64) -> f64 {
    (ms * 1000.).round() / 1000.
}

fn verdict(tallies: &[Tally]) -> String {
    let calls = |row: usize| tallies[row].calls;
    let some = |row: usize, noun: &str| {
        let n = calls(row);
        format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
    };
    if calls(REBUILD) > 0 {
        some(REBUILD, "full geometry rebuild")
    } else if calls(GEOMETRY) > 0 {
        some(GEOMETRY, "geometry check") + " that did not rebuild"
    } else if calls(INSTANCE) > 0 || calls(MATERIALS) > 0 {
        "Cached update only: instance data or materials, no geometry work".into()
    } else if calls(ENTITY) > 0 {
        some(ENTITY, "entity update") + " with no geometry work"
    } else {
        "No FastCluster work".into()
    }
}

fn unavailable(reason: &str, measured: usize, skipped: usize) -> Value {
    json!({
        "status": "unavailable", "reason": reason,
        "frames": measured, "skipped_frames": skipped,
    })
}

/// FastCluster calls, times and geometry passes over frames `window`, or every frame. The frames
/// before a window are its control.
pub(super) fn count(data: &Value, window: Window) -> Result<Value> {
    let frames = captured(data)?;
    let timers: HashMap<u64, Option<usize>> = timer_names(data)?
        .into_iter()
        .map(|(id, name)| (id, row_of(name)))
        .collect();
    let gpu = data["ThreadGpu"]
        .as_array()
        .context("missing viewer thread table")?;
    let (first, last) = window.unwrap_or((0, frames.len() - 1));
    let mut lanes: Vec<_> = gpu.iter().map(|_| Lane::default()).collect();
    let mut previous_end: Option<f64> = None;
    let (mut measured, mut control_frames) = (0, 0);
    let mut tallies = [Tally::default(); ROWS.len()];
    let mut control = [0; ROWS.len()];
    let mut worst: Option<(usize, f64)> = None;
    let mut passes = Vec::new();
    for (index, frame) in frames.iter().enumerate().take(last + 1) {
        let (start, end) = interval(frame, index)?;
        if !is_measured(frame) {
            previous_end = None;
            continue;
        }
        if previous_end.is_none_or(|edge| (edge - start).abs() > EDGE_MS) {
            lanes.fill_with(Lane::default);
        }
        previous_end = Some(end);
        let in_window = index >= first;
        if in_window {
            measured += 1;
        } else {
            control_frames += 1;
        }
        let mut prepare_ms = 0.;
        for (thread, lane) in lanes.iter_mut().enumerate() {
            if gpu[thread] == true {
                continue;
            }
            let [kinds, ids, times] = thread_events(frame, thread)?;
            for ((kind, id), time) in kinds.iter().zip(ids).zip(times) {
                let kind = kind.as_u64().context("invalid event kind")?;
                if kind > 1 {
                    continue;
                }
                let id = id.as_u64().context("invalid timer ID")?;
                let Some(row) = *timers
                    .get(&id)
                    .context("frame event references unknown timer")?
                else {
                    continue;
                };
                match lane.event(row, kind, id, num(time)?) {
                    Some(Edge::Entered) if in_window => tallies[row].calls += 1,
                    Some(Edge::Entered) => control[row] += 1,
                    Some(Edge::Closed { ms, rebuilt }) if in_window => {
                        let tally = &mut tallies[row];
                        tally.total_ms += ms;
                        tally.worst_ms = tally.worst_ms.max(ms);
                        if row == PREPARE {
                            prepare_ms += ms;
                        } else if row == GEOMETRY {
                            passes.push(Pass {
                                index,
                                thread,
                                ms: rounded(ms),
                                rebuilt,
                            });
                        }
                    }
                    _ => (),
                }
            }
        }
        if prepare_ms > 0. && worst.is_none_or(|(_, most)| rounded(prepare_ms) > most) {
            worst = Some((index, rounded(prepare_ms)));
        }
    }
    let skipped = last - first + 1 - measured;
    if measured == 0 {
        let reason = "no frame in the window has complete CPU events";
        return Ok(unavailable(reason, 0, skipped));
    }
    let registered = |row: usize| timers.values().any(|found| *found == Some(row));
    if !(0..ROWS.len()).any(registered) {
        let reason = "the capture holds no FastCluster timers; capture a rendering client or an \
                      Edit window";
        return Ok(unavailable(reason, measured, skipped));
    }
    let scopes: Vec<_> = ROWS
        .iter()
        .zip(tallies)
        .enumerate()
        .map(|(row, (&(key, scope), tally))| {
            json!({
                "key": key, "scope": scope, "registered": registered(row), "calls": tally.calls,
                "total_ms": rounded(tally.total_ms), "worst_ms": rounded(tally.worst_ms),
            })
        })
        .collect();
    let worst_frame = worst.map(|(index, ms)| {
        json!({
            "index": index, "frame_id": frames[index]["frame_id"],
            "absolute_frame_id": frames[index]["absolute_frame_id"], "prepare_ms": ms,
        })
    });
    let pass_count = passes.len();
    // Passes arrive by frame, then thread, and the stable sort keeps that order for ties.
    passes.sort_by(|a, b| b.ms.total_cmp(&a.ms));
    let passes: Vec<_> = passes
        .into_iter()
        .take(MAX_PASSES)
        .map(|pass| {
            let frame = &frames[pass.index];
            json!({
                "index": pass.index, "frame_id": frame["frame_id"],
                "absolute_frame_id": frame["absolute_frame_id"],
                "thread": data["ThreadNames"][pass.thread], "ms": pass.ms,
                "rebuilt": pass.rebuilt,
            })
        })
        .collect();
    let control = (control_frames > 0).then(|| {
        let mut block = json!({"frames": control_frames});
        for ((key, _), calls) in ROWS.iter().zip(control).take(WORK_ROWS) {
            block[*key] = json!(calls);
        }
        block["quiet"] = json!(control[..WORK_ROWS].iter().all(|calls| *calls == 0));
        block
    });
    Ok(json!({
        "status": "available", "unit": "ms", "metric": METRIC, "verdict": verdict(&tallies),
        "frames": measured, "skipped_frames": skipped, "scopes": scopes,
        "worst_frame": worst_frame, "geometry_pass_count": pass_count, "geometry_passes": passes,
        "control": control,
    }))
}

#[cfg(test)]
mod tests {
    use crate::profile::frame_mcp::{
        blocks, frames,
        physics::fixture::{viewer, Scope},
    };
    use serde_json::{json, Value};
    use std::fs;

    const ENTITY: &str = "FastCluster::updateEntity";
    const INSTANCE: &str = "FastCluster::updateInstanceData";
    const MATERIALS: &str = "updateCompositeTextureMaterials";
    const GEOMETRY: &str = "FastCluster::updateGeometry";
    const REBUILD: &str = "FastCluster::finalizeSkinningAndEntities";
    const PREPARE: &str = "updateInvalidatedFastClusters";
    const CASE: &str = "Case";

    fn report(data: &Value, args: Value) -> Value {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::write(root.join("dump.json"), data.to_string()).unwrap();
        let mut query = json!({"path": "dump.json"});
        query
            .as_object_mut()
            .unwrap()
            .extend(args.as_object().unwrap().clone());
        frames(&root, &serde_json::from_value(query).unwrap()).unwrap()["fast_clusters"].clone()
    }

    fn block(edges: &[f64], scopes: &[Scope]) -> Value {
        report(&viewer(edges, scopes), json!({}))
    }

    fn row<'a>(block: &'a Value, key: &str) -> &'a Value {
        block["scopes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["key"] == key)
            .unwrap()
    }

    fn rebuilt(block: &Value) -> Vec<bool> {
        block["geometry_passes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pass| pass["rebuilt"].as_bool().unwrap())
            .collect()
    }

    fn keys(value: &Value) -> Vec<&str> {
        value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn fast_clusters_verdict_names_the_deepest_work() {
        let entity = (0, ENTITY, 1., 2.);
        let instance = (0, INSTANCE, 3., 4.);
        let geometry = (0, GEOMETRY, 5., 6.);
        let rebuild = (0, REBUILD, 5.25, 5.5);
        let cached = "Cached update only: instance data or materials, no geometry work";
        for (scopes, verdict) in [
            (&[(0, PREPARE, 1., 2.)][..], "No FastCluster work"),
            (&[entity], "1 entity update with no geometry work"),
            (
                &[entity, (1, ENTITY, 1., 2.)],
                "2 entity updates with no geometry work",
            ),
            (&[entity, instance], cached),
            (&[entity, (0, MATERIALS, 3., 4.)], cached),
            (
                &[entity, instance, geometry],
                "1 geometry check that did not rebuild",
            ),
            (
                &[geometry, (0, GEOMETRY, 7., 8.)],
                "2 geometry checks that did not rebuild",
            ),
            (
                &[entity, instance, geometry, rebuild],
                "1 full geometry rebuild",
            ),
            (
                &[geometry, rebuild, (0, REBUILD, 5.5, 5.75)],
                "2 full geometry rebuilds",
            ),
        ] {
            let block = block(&[0., 16.], scopes);
            assert_eq!(block["verdict"], verdict, "{block}");
        }
    }

    #[test]
    fn fast_clusters_match_a_whole_name_or_its_last_segment() {
        let scopes = [
            (0, "updateInstanceData", 1., 1.25),
            (0, "FastCluster::updateInstanceData", 2., 2.5),
            (0, "preupdateInstanceData", 3., 4.),
            (0, "updateInstanceData::Upload", 5., 6.),
            (0, "SceneUpdater::updateInstancedClusters2", 7., 8.),
            (0, "SceneUpdater::updateInstancedClusters", 9., 10.),
        ];
        let block = block(&[0., 16.], &scopes);
        assert_eq!(
            row(&block, "instance"),
            &json!({
                "key": "instance", "scope": "updateInstanceData", "registered": true, "calls": 2,
                "total_ms": 0.75, "worst_ms": 0.5,
            })
        );
        let instanced = row(&block, "instanced");
        assert_eq!(instanced["registered"], true, "{instanced}");
        assert_eq!(instanced["calls"], 1, "{instanced}");
        let materials = row(&block, "materials");
        assert_eq!(materials["registered"], false, "{materials}");
        assert_eq!(materials["calls"], 0, "{materials}");
        assert_eq!(materials["total_ms"].to_string(), "0.0");
        assert_eq!(materials["worst_ms"].to_string(), "0.0");
    }

    #[test]
    fn fast_clusters_time_a_call_in_the_frame_that_closes_it() {
        let scopes = [
            (0, PREPARE, 14., 18.),
            (0, GEOMETRY, 15., 17.),
            (0, REBUILD, 15.5, 15.75),
            (0, CASE, 20., 21.),
        ];
        let data = viewer(&[0., 16., 32.], &scopes);
        let whole = report(&data, json!({}));
        assert_eq!(row(&whole, "geometry")["calls"], 1);
        assert_eq!(row(&whole, "geometry")["total_ms"], 2.);
        assert_eq!(whole["worst_frame"]["index"], 1);
        assert_eq!(whole["worst_frame"]["prepare_ms"], 4.);
        assert_eq!(whole["geometry_passes"][0]["index"], 1);
        assert_eq!(rebuilt(&whole), [true]);

        // The entries lie before the window and the exits inside it.
        let window = report(&data, json!({"marker": CASE}));
        assert_eq!(row(&window, "geometry")["calls"], 0);
        assert_eq!(row(&window, "geometry")["total_ms"], 2.);
        assert_eq!(window["geometry_pass_count"], 1);
        assert_eq!(rebuilt(&window), [true]);
        assert_eq!(window["verdict"], "No FastCluster work");
        assert_eq!(window["control"]["geometry"], 1);
    }

    #[test]
    fn fast_clusters_skip_partial_frames_and_drop_their_open_scopes() {
        let scopes = [
            // Open into the partial frame; its exit is not seen until the third.
            (0, PREPARE, 14., 40.),
            (0, GEOMETRY, 15., 36.),
            (0, REBUILD, 15.5, 35.),
            (0, GEOMETRY, 37., 38.),
            (1, REBUILD, 20., 21.),
            (1, GEOMETRY, 41., 42.),
        ];
        let mut data = viewer(&[0., 16., 32., 48.], &scopes);
        assert_eq!(rebuilt(&report(&data, json!({}))), [true, false, true]);

        data["Harness"]["Frames"][1]["CpuPartial"] = json!(true);
        let block = report(&data, json!({}));
        assert_eq!(block["frames"], 2);
        assert_eq!(block["skipped_frames"], 1);
        assert_eq!(row(&block, "geometry")["calls"], 3);
        assert_eq!(row(&block, "geometry")["total_ms"], 2.);
        assert_eq!(row(&block, "rebuild")["calls"], 1);
        assert_eq!(row(&block, "prepare")["total_ms"], 0.);
        assert!(block["worst_frame"].is_null(), "{block}");
        assert_eq!(block["geometry_pass_count"], 2);
        assert_eq!(rebuilt(&block), [false, false]);
    }

    #[test]
    fn fast_clusters_tie_a_rebuild_to_the_next_pass_on_its_thread() {
        let scopes = [
            (0, GEOMETRY, 1., 5.),
            (0, REBUILD, 2., 3.),
            (0, GEOMETRY, 6., 9.),
            (0, REBUILD, 9.5, 9.75),
            (0, GEOMETRY, 10., 12.),
            (1, GEOMETRY, 1., 2.),
            (1, REBUILD, 6.5, 7.),
        ];
        let block = block(&[0., 16.], &scopes);
        assert_eq!(rebuilt(&block), [true, false, true, false], "{block}");
        assert_eq!(block["geometry_passes"][3]["thread"], "Worker B");
        assert_eq!(row(&block, "rebuild")["calls"], 3);
    }

    #[test]
    fn fast_clusters_list_the_five_slowest_passes() {
        let mut scopes: Vec<Scope> = (0..11)
            .map(|n| {
                let start = f64::from(n) * 16. + 1.;
                (0, GEOMETRY, start, start + 1. + f64::from(n) * 0.125)
            })
            .collect();
        // Equal times in one frame, so thread order decides.
        scopes.push((0, GEOMETRY, 185., 188.));
        scopes.push((1, GEOMETRY, 185., 188.));
        let edges: Vec<_> = (0..=12).map(|n| f64::from(n) * 16.).collect();
        let block = block(&edges, &scopes);
        assert_eq!(block["geometry_pass_count"], 13);
        let rows: Vec<_> = block["geometry_passes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pass| {
                (
                    pass["index"].as_u64().unwrap(),
                    pass["thread"].as_str().unwrap(),
                    pass["ms"].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                (11, "Worker A", 3.),
                (11, "Worker B", 3.),
                (10, "Worker A", 2.25),
                (9, "Worker A", 2.125),
                (8, "Worker A", 2.),
            ]
        );
    }

    #[test]
    fn fast_clusters_break_ties_by_the_earliest_frame() {
        // In floating point 16.4 - 16.3 is under 32.4 - 32.3, so raw times would pick the later.
        let (early, late) = ((16.3, 16.4), (32.3, 32.4));
        assert!(early.1 - early.0 < late.1 - late.0);
        let scopes = [
            (0, PREPARE, 1., 1.05),
            (0, PREPARE, early.0, early.1),
            (0, GEOMETRY, early.0, early.1),
            (0, PREPARE, late.0, late.1),
            (0, GEOMETRY, late.0, late.1),
        ];
        let block = block(&[0., 16., 32., 48.], &scopes);
        assert_eq!(
            block["worst_frame"],
            json!({"index": 1, "frame_id": 2, "absolute_frame_id": 901, "prepare_ms": 0.1})
        );
        assert_eq!(block["geometry_passes"][0]["index"], 1);
        assert_eq!(block["geometry_passes"][1]["index"], 2);
    }

    #[test]
    fn fast_clusters_order_times_as_printed() {
        let scopes = [
            (0, PREPARE, 1., 1.5001),
            (0, GEOMETRY, 1., 1.5001),
            (0, PREPARE, 17., 17.5004),
            (0, GEOMETRY, 17., 17.5004),
        ];
        let block = block(&[0., 16., 32.], &scopes);
        assert_eq!(
            block["worst_frame"],
            json!({"index": 0, "frame_id": 1, "absolute_frame_id": 900, "prepare_ms": 0.5})
        );
        let passes = &block["geometry_passes"];
        assert_eq!(
            [&passes[0]["index"], &passes[0]["ms"]],
            [&json!(0), &json!(0.5)]
        );
        assert_eq!(
            [&passes[1]["index"], &passes[1]["ms"]],
            [&json!(1), &json!(0.5)]
        );
    }

    #[test]
    fn fast_clusters_control_counts_the_frames_before_the_window() {
        let mut scopes = vec![
            (0, PREPARE, 1., 2.),
            (0, CASE, 33., 34.),
            (0, ENTITY, 35., 36.),
            (0, ENTITY, 49., 50.),
        ];
        let edges = [0., 16., 32., 48., 64.];
        let data = viewer(&edges, &scopes);
        assert!(report(&data, json!({}))["control"].is_null());
        let quiet = report(&data, json!({"marker": CASE}));
        assert_eq!(quiet["frames"], 1);
        assert_eq!(quiet["skipped_frames"], 0);
        assert_eq!(row(&quiet, "entity")["calls"], 1);
        assert_eq!(
            quiet["control"],
            json!({
                "frames": 2, "entity": 0, "instance": 0, "materials": 0, "geometry": 0,
                "rebuild": 0, "finish": 0, "quiet": true,
            })
        );

        scopes.insert(1, (0, ENTITY, 17., 18.));
        let mut data = viewer(&edges, &scopes);
        let busy = report(&data, json!({"marker": CASE}));
        assert_eq!(busy["control"]["entity"], 1);
        assert_eq!(busy["control"]["quiet"], false);

        for frame in 0..2 {
            data["Harness"]["Frames"][frame]["CpuPartial"] = json!(true);
        }
        let unmeasured = report(&data, json!({"marker": CASE}));
        assert!(unmeasured["control"].is_null(), "{unmeasured}");
    }

    #[test]
    fn fast_clusters_say_why_they_are_unavailable() {
        let mut data = viewer(&[0., 16., 32.], &[(0, "Simulation", 1., 2.)]);
        assert_eq!(
            report(&data, json!({})).to_string(),
            json!({
                "status": "unavailable",
                "reason": "the capture holds no FastCluster timers; capture a rendering client or an Edit window",
                "frames": 2, "skipped_frames": 0,
            })
            .to_string()
        );
        for frame in 0..2 {
            data["Harness"]["Frames"][frame]["CpuPartial"] = json!(true);
        }
        assert_eq!(
            report(&data, json!({})).to_string(),
            json!({
                "status": "unavailable",
                "reason": "no frame in the window has complete CPU events",
                "frames": 0, "skipped_frames": 2,
            })
            .to_string()
        );
        assert_eq!(
            blocks(json!({}))["fast_clusters"].to_string(),
            json!({"status": "unavailable", "reason": "expected package viewer-data JSON"})
                .to_string()
        );
    }

    #[test]
    fn fast_clusters_round_to_microseconds() {
        let scopes = [
            (0, PREPARE, 1., 1.0014),
            (0, GEOMETRY, 1., 1.0006),
            (0, PREPARE, 2., 2.0014),
        ];
        let block = block(&[0., 16.], &scopes);
        assert_eq!(row(&block, "prepare")["total_ms"], 0.003);
        assert_eq!(row(&block, "prepare")["worst_ms"], 0.001);
        assert_eq!(block["worst_frame"]["prepare_ms"], 0.003);
        assert_eq!(block["geometry_passes"][0]["ms"], 0.001);
    }

    #[test]
    fn fast_clusters_keep_their_key_order() {
        let scopes = [
            (0, PREPARE, 1., 2.),
            (0, CASE, 17., 18.),
            (0, PREPARE, 19., 21.),
            (0, GEOMETRY, 19.5, 20.),
        ];
        let block = report(&viewer(&[0., 16., 32.], &scopes), json!({"marker": CASE}));
        assert_eq!(
            keys(&block),
            [
                "status",
                "unit",
                "metric",
                "verdict",
                "frames",
                "skipped_frames",
                "scopes",
                "worst_frame",
                "geometry_pass_count",
                "geometry_passes",
                "control",
            ]
        );
        let rows = block["scopes"].as_array().unwrap();
        assert_eq!(
            rows.iter().map(|row| &row["key"]).collect::<Vec<_>>(),
            [
                "entity",
                "instance",
                "materials",
                "geometry",
                "rebuild",
                "finish",
                "prepare",
                "instanced"
            ]
        );
        for row in rows {
            assert_eq!(
                keys(row),
                [
                    "key",
                    "scope",
                    "registered",
                    "calls",
                    "total_ms",
                    "worst_ms"
                ]
            );
        }
        assert_eq!(
            keys(&block["worst_frame"]),
            ["index", "frame_id", "absolute_frame_id", "prepare_ms"]
        );
        assert_eq!(
            keys(&block["geometry_passes"][0]),
            [
                "index",
                "frame_id",
                "absolute_frame_id",
                "thread",
                "ms",
                "rebuilt"
            ]
        );
        assert_eq!(
            keys(&block["control"]),
            [
                "frames",
                "entity",
                "instance",
                "materials",
                "geometry",
                "rebuild",
                "finish",
                "quiet"
            ]
        );
    }

    #[test]
    fn fast_clusters_without_a_marker_stay_under_2500_characters() {
        // Every row runs in all 106 frames. The last five are slowest, so their indexes have three
        // digits, and rebuilds run on the other thread, so each pass reads the longer `false`.
        let scopes: Vec<Scope> = (0..106)
            .flat_map(|frame| {
                let ms = if frame > 100 { 123.456 } else { 100.001 };
                (0..).zip(super::ROWS).map(move |(slot, (key, scope))| {
                    let start = f64::from(frame * 1000 + slot * 124);
                    (usize::from(key == "rebuild"), scope, start, start + ms)
                })
            })
            .collect();
        let edges: Vec<_> = (0..=106).map(|n| f64::from(n) * 1000.).collect();
        let mut data = viewer(&edges, &scopes);
        for (index, name) in ["RBX Worker Thread 01", "RBX Worker Thread 02"]
            .into_iter()
            .enumerate()
        {
            data["Threads"][index]["Name"] = json!(name);
        }
        for index in 0..106 {
            data["Frames"][index]["Id"] = json!(1_000_000 + index);
            data["Harness"]["Frames"][index]["AbsoluteFrameId"] = json!(2_000_000 + index);
        }
        let block = report(&data, json!({}));
        for row in block["scopes"].as_array().unwrap() {
            assert_eq!(row["calls"], 106, "{row}");
            assert_eq!(row["total_ms"], 10717.381, "{row}");
            assert_eq!(row["worst_ms"], 123.456, "{row}");
        }
        assert_eq!(
            block["worst_frame"],
            json!({
                "index": 101, "frame_id": 1_000_101, "absolute_frame_id": 2_000_101,
                "prepare_ms": 123.456,
            })
        );
        let passes: Vec<_> = (101..106)
            .map(|index| {
                json!({
                    "index": index, "frame_id": 1_000_000 + index,
                    "absolute_frame_id": 2_000_000 + index, "thread": "RBX Worker Thread 01",
                    "ms": 123.456, "rebuilt": false,
                })
            })
            .collect();
        assert_eq!(block["geometry_passes"], json!(passes));
        assert_eq!(block["control"], Value::Null);
        let size = block.to_string().len();
        assert!(size < 2500, "{size} characters: {block}");
    }
}
