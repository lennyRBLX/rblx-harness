//! Split a MicroProfiler capture's physics step into engine time and script time.

use super::{captured, interval, normalize_viewer, thread_events, timer_names};
use crate::profile::num;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};

const ENGINE_STEP: &str = "physicsSteppedTotal";
const STEPPED: &str = "RunService.Stepped";
const PRE_SIMULATION: &str = "RunService.PreSimulation";
const POST_SIMULATION: &str = "RunService.PostSimulation";
/// Fires PreAnimation, Stepped and PreSimulation, and drains their deferred handlers.
const FRAME_EVENTS: &str = "gameStepped";
const DEFERRED: &str = "deferredThreads";
const REQUIRED: [&str; 3] = [ENGINE_STEP, PRE_SIMULATION, POST_SIMULATION];
/// Largest gap between two frames that still counts as one continuous event stream.
const EDGE_MS: f64 = 1e-6;
const METRIC: &str = "Scope time per frame, added over CPU threads and physics steps. engine_ms \
is physicsSteppedTotal without the scripts that run inside it; those are step_script_ms, null \
when none ran. pre_simulation_script_ms holds Stepped and PreSimulation handlers, which share one \
deferredThreads scope when signals are deferred. PreAnimation handlers and handlers connected in \
parallel are not counted.";

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Engine,
    StepScript,
    PreSimulation,
    PostSimulation,
}

#[derive(Clone)]
struct Open<'a> {
    id: u64,
    name: &'a str,
    part: Option<Part>,
    /// The part of the last RunService event that closed in this scope. Deferred handlers run
    /// in the scope after their event.
    event: Option<Option<Part>>,
}

#[derive(Default)]
struct Tally<'a> {
    ms: [f64; 4],
    seen: BTreeSet<&'a str>,
    step_script: bool,
}

impl<'a> Tally<'a> {
    fn note(&mut self, scope: &Open<'a>) {
        if REQUIRED.contains(&scope.name) {
            self.seen.insert(scope.name);
        }
        self.step_script |= scope.part == Some(Part::StepScript);
    }

    fn spend(&mut self, scope: Option<&Open>, ms: f64) {
        if let Some(part) = scope.and_then(|scope| scope.part) {
            self.ms[part as usize] += ms.max(0.);
        }
    }
}

fn runs_scripts(name: &str) -> bool {
    matches!(
        name,
        DEFERRED
            | "FixedAnimationCallbacks"
            | "FixedSimulationCallbacks"
            | "FixedSimulationCallbacksParallel"
    ) || name.starts_with("RunService.")
        || name.starts_with("Script_")
}

/// The part a scope's own time belongs to, or an error value when it drains handlers of an
/// event that was not recorded.
fn part_of(name: &str, parent: Option<&Open>) -> Result<Option<Part>, ()> {
    let outer = parent.and_then(|scope| scope.part);
    Ok(match (name, parent) {
        (STEPPED | PRE_SIMULATION, _) => Some(Part::PreSimulation),
        (POST_SIMULATION, _) => Some(Part::PostSimulation),
        (ENGINE_STEP, _) => outer.or(Some(Part::Engine)),
        _ if !matches!(outer, None | Some(Part::Engine)) => outer,
        (
            DEFERRED,
            Some(&Open {
                event: Some(event), ..
            }),
        ) => event,
        (
            DEFERRED,
            Some(&Open {
                name: FRAME_EVENTS, ..
            }),
        ) => return Err(()),
        _ if outer.is_some() && runs_scripts(name) => Some(Part::StepScript),
        _ => outer,
    })
}

/// Add one thread's events in a frame to `tally`, giving each instant to its innermost scope.
/// `stack` holds the scopes open across the frame edge. Returns whether every scope that decides
/// the split had both of its events.
fn sweep<'a>(
    stack: &mut Vec<Open<'a>>,
    (start, end): (f64, f64),
    [kinds, ids, times]: [&[Value]; 3],
    timers: &HashMap<u64, &'a str>,
    tally: &mut Tally<'a>,
) -> Result<bool> {
    let mut intact = true;
    let mut now = start;
    for scope in stack.iter() {
        tally.note(scope);
    }
    for ((kind, id), time) in kinds.iter().zip(ids).zip(times) {
        let kind = kind.as_u64().context("invalid event kind")?;
        if kind > 1 {
            continue;
        }
        let id = id.as_u64().context("invalid timer ID")?;
        let name = *timers
            .get(&id)
            .context("frame event references unknown timer")?;
        let time = num(time)?.clamp(start, end);
        tally.spend(stack.last(), time - now);
        now = now.max(time);
        if kind == 1 {
            let part = part_of(name, stack.last());
            intact &= part.is_ok();
            let scope = Open {
                id,
                name,
                part: part.unwrap_or(None),
                event: None,
            };
            tally.note(&scope);
            stack.push(scope);
        } else if let Some(closed) = stack.pop_if(|scope| scope.id == id) {
            if let Some(parent) = stack
                .last_mut()
                .filter(|_| closed.name.starts_with("RunService."))
            {
                parent.event = Some(closed.part);
            }
        } else {
            intact &= name != FRAME_EVENTS
                && name != STEPPED
                && !REQUIRED.contains(&name)
                && stack
                    .iter()
                    .all(|scope| scope.part.is_none() && scope.name != FRAME_EVENTS);
            stack.clear();
        }
    }
    tally.spend(stack.last(), end - now);
    Ok(intact)
}

fn unavailable(reason: String, missing: &[&str], measured: usize, skipped: usize) -> Value {
    json!({
        "status": "unavailable", "reason": reason, "missing_scopes": missing,
        "frames": measured, "skipped_frames": skipped,
    })
}

/// Engine, script and total physics-step milliseconds over frames `window`, or every frame.
pub(super) fn split(data: &Value, window: Option<(usize, usize)>) -> Result<Value> {
    let frames = captured(data)?;
    let timers = timer_names(data)?;
    let gpu = data["ThreadGpu"]
        .as_array()
        .context("missing viewer thread table")?;
    let (first, last) = window.unwrap_or((0, frames.len() - 1));
    let mut stacks = vec![Vec::new(); gpu.len()];
    let mut previous_end: Option<f64> = None;
    let mut rows = Vec::new();
    for (index, frame) in frames.iter().enumerate() {
        let (start, end) = interval(frame, index)?;
        if ["incomplete", "paused", "cpu_partial"]
            .iter()
            .any(|flag| frame[*flag] == true)
        {
            previous_end = None;
            continue;
        }
        if previous_end.is_none_or(|edge| (edge - start).abs() > EDGE_MS) {
            stacks.iter_mut().for_each(Vec::clear);
        }
        previous_end = Some(end);
        let mut tally = Tally::default();
        let mut intact = true;
        for (thread, stack) in stacks.iter_mut().enumerate() {
            if gpu[thread] != true {
                let events = thread_events(frame, thread)?;
                intact &= sweep(stack, (start, end), events, &timers, &mut tally)?;
            }
        }
        if intact && (first..=last).contains(&index) {
            rows.push((index, tally));
        }
    }
    let skipped = last - first + 1 - rows.len();
    if rows.is_empty() {
        let reason = "no frame in the window has complete CPU events".to_owned();
        return Ok(unavailable(reason, &[], 0, skipped));
    }
    let missing: Vec<_> = REQUIRED
        .into_iter()
        .filter(|name| !rows.iter().any(|(_, tally)| tally.seen.contains(name)))
        .collect();
    if !missing.is_empty() {
        let reason = format!("scopes absent from the capture: {}", missing.join(", "));
        return Ok(unavailable(reason, &missing, rows.len(), skipped));
    }
    let step_script = rows.iter().any(|(_, tally)| tally.step_script);
    let times = |ms: [f64; 4]| {
        json!({
            "engine_ms": ms[Part::Engine as usize],
            "step_script_ms": step_script.then_some(ms[Part::StepScript as usize]),
            "pre_simulation_script_ms": ms[Part::PreSimulation as usize],
            "post_simulation_script_ms": ms[Part::PostSimulation as usize],
            "total_ms": ms.iter().sum::<f64>(),
        })
    };
    let mut mean = [0.; 4];
    let mut worst = &rows[0];
    for row in &rows {
        for (sum, ms) in mean.iter_mut().zip(row.1.ms) {
            *sum += ms / rows.len() as f64;
        }
        if row.1.ms.iter().sum::<f64>() > worst.1.ms.iter().sum::<f64>() {
            worst = row;
        }
    }
    let mut worst_frame = times(worst.1.ms);
    worst_frame["index"] = json!(worst.0);
    for key in ["frame_id", "absolute_frame_id"] {
        worst_frame[key] = frames[worst.0][key].clone();
    }
    Ok(json!({
        "status": "available", "unit": "ms", "metric": METRIC,
        "frames": rows.len(), "skipped_frames": skipped,
        "mean": times(mean), "worst": worst_frame,
    }))
}

/// The same block for a viewer export that has not been normalized. A capture that cannot be
/// split keeps its other results.
pub(crate) fn report(viewer: Value) -> Value {
    normalize_viewer(viewer)
        .and_then(|data| split(&data, None))
        .unwrap_or_else(|error| {
            json!({
                "status": "unavailable", "reason": format!("{error:#}"), "missing_scopes": [],
            })
        })
}

#[cfg(test)]
pub(crate) mod fixture {
    use serde_json::{json, Value};
    use std::collections::BTreeSet;

    /// Thread, name, start and end in milliseconds, listed in the order the scopes open.
    pub(crate) type Scope = (usize, &'static str, f64, f64);

    /// One frame's simulation with deferred signals, as Studio records it: 3 ms of engine time
    /// over two physics steps on two threads, 2 ms before the step and 1 ms after it.
    pub(crate) const STEP: &[Scope] = &[
        (0, "Simulation", 1.0, 5.0),
        (0, "gameStepped", 1.0, 3.5),
        (0, "RunService.PreAnimation", 1.0, 1.125),
        (0, "deferredThreads", 1.125, 1.5),
        (0, "Script_Rig", 1.25, 1.5),
        (0, "RunService.Stepped", 1.5, 1.625),
        (0, "RunService.PreSimulation", 1.625, 1.75),
        (0, "deferredThreads", 1.75, 3.5),
        (0, "Script_Move", 2.0, 3.0),
        (0, "physicsSteppedTotal", 3.5, 5.0),
        (0, "physicsStepped", 3.5, 5.0),
        (0, "worldStep", 3.5, 4.5),
        (1, "Simulation", 5.25, 8.0),
        (1, "physicsSteppedTotal", 5.25, 6.75),
        (1, "physicsStepped", 5.25, 6.75),
        (1, "worldStep", 5.5, 6.5),
        (1, "RunService.PostSimulation", 7.0, 8.0),
        (1, "deferredThreads", 7.25, 8.0),
    ];

    /// Viewer data on two CPU threads, with a frame between each pair of `edges`.
    pub(crate) fn viewer(edges: &[f64], scopes: &[Scope]) -> Value {
        let names: Vec<_> = scopes
            .iter()
            .map(|scope| scope.1)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut events = [Vec::new(), Vec::new()];
        for (thread, events) in events.iter_mut().enumerate() {
            let mut open: Vec<(usize, f64)> = Vec::new();
            for &(_, name, start, end) in scopes.iter().filter(|scope| scope.0 == thread) {
                while let Some((id, end)) = open.pop_if(|scope| scope.1 <= start) {
                    events.push((0, id, end));
                }
                let id = names.iter().position(|known| *known == name).unwrap();
                events.push((1, id, start));
                open.push((id, end));
            }
            while let Some((id, end)) = open.pop() {
                events.push((0, id, end));
            }
        }
        let last = edges.len() - 2;
        let frames: Vec<_> = (0..=last)
            .map(|index| {
                let (start, end) = (edges[index], edges[index + 1]);
                let held = events.each_ref().map(|events| {
                    events
                        .iter()
                        .filter(|event| {
                            event.2 >= start && (event.2 < end || index == last)
                        })
                        .collect::<Vec<_>>()
                });
                json!({
                    "Id": index + 1, "FrameStart": start, "FrameEnd": end,
                    "Types": held.each_ref().map(|rows| rows.iter().map(|e| e.0).collect::<Vec<_>>()),
                    "TimerIds": held.each_ref().map(|rows| rows.iter().map(|e| e.1).collect::<Vec<_>>()),
                    "Times": held.each_ref().map(|rows| rows.iter().map(|e| e.2).collect::<Vec<_>>()),
                    "Paused": false, "Incomplete": false, "GpuIncomplete": false,
                })
            })
            .collect();
        json!({
            "Format": "RobloxMicroProfiler.InitData.v1", "PlaceId": 123,
            "Timers": names.iter().enumerate()
                .map(|(id, name)| json!({"Id": id, "Name": name})).collect::<Vec<_>>(),
            "Threads": [{"Name": "Worker A", "IsGpu": false}, {"Name": "Worker B", "IsGpu": false}],
            "Harness": {"Side": "Server", "Frames": (0..=last).map(|index| json!({
                "AbsoluteFrameId": 900 + index, "CpuPartial": false, "GpuPartial": false,
            })).collect::<Vec<_>>()},
            "Frames": frames,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{viewer, Scope, STEP};
    use crate::profile::frame_mcp::frames;
    use serde_json::{json, Value};
    use std::fs;

    const ENGINE: &str = "engine_ms";
    const PRE: &str = "pre_simulation_script_ms";
    const POST: &str = "post_simulation_script_ms";
    const STEP_SCRIPT: &str = "step_script_ms";
    const TOTAL: &str = "total_ms";

    fn report(data: &Value, args: Value) -> Value {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::write(root.join("dump.json"), data.to_string()).unwrap();
        let mut query = json!({"path": "dump.json"});
        query
            .as_object_mut()
            .unwrap()
            .extend(args.as_object().unwrap().clone());
        frames(&root, &serde_json::from_value(query).unwrap()).unwrap()["physics"].clone()
    }

    fn physics(edges: &[f64], scopes: &[Scope]) -> Value {
        report(&viewer(edges, scopes), json!({}))
    }

    fn without(names: &[&str]) -> Vec<Scope> {
        STEP.iter()
            .filter(|scope| !names.contains(&scope.1))
            .copied()
            .collect()
    }

    fn later(scopes: &[Scope], by: f64) -> Vec<Scope> {
        scopes
            .iter()
            .map(|&(thread, name, start, end)| (thread, name, start + by, end + by))
            .collect()
    }

    #[test]
    fn physics_split_adds_steps_and_counts_no_time_twice() {
        let block = physics(&[0., 16.], STEP);
        assert_eq!(block["status"], "available", "{block}");
        assert_eq!(block["frames"], 1);
        assert_eq!(block["skipped_frames"], 0);
        for row in ["mean", "worst"] {
            assert_eq!(block[row][ENGINE], 3., "{block}");
            assert_eq!(block[row][PRE], 2., "{block}");
            assert_eq!(block[row][POST], 1., "{block}");
            assert_eq!(block[row][TOTAL], 6., "{block}");
            assert!(block[row][STEP_SCRIPT].is_null(), "{block}");
        }
        assert_eq!(block["worst"]["index"], 0);
        assert_eq!(block["worst"]["frame_id"], 1);
        assert_eq!(block["worst"]["absolute_frame_id"], 900);
    }

    #[test]
    fn physics_split_ignores_heartbeat_time() {
        let heartbeat = [
            (0, "Heartbeat", 9., 12.5),
            (0, "RunService.Heartbeat", 9., 9.5),
            (0, "deferredThreads", 9.5, 12.5),
            (0, "Script_Move", 9.5, 12.5),
        ];
        let added = [STEP, &heartbeat].concat();
        assert_eq!(physics(&[0., 16.], &added), physics(&[0., 16.], STEP));

        let moved = [
            (0, "Simulation", 1., 6.),
            (0, "gameStepped", 1., 1.5),
            (0, "RunService.PreSimulation", 1.25, 1.25),
            (0, "physicsSteppedTotal", 2., 5.),
            (0, "physicsStepped", 2., 5.),
            (0, "RunService.PostSimulation", 5.5, 5.5),
        ];
        let block = physics(&[0., 16.], &[&moved[..], &heartbeat].concat());
        assert_eq!(block["mean"][ENGINE], 3., "{block}");
        assert_eq!(block["mean"][PRE], 0., "{block}");
        assert_eq!(block["mean"][POST], 0., "{block}");
        assert_eq!(block["mean"][TOTAL], 3., "{block}");
    }

    #[test]
    fn physics_split_names_missing_scopes() {
        for (removed, missing) in [
            (
                &["RunService.PreSimulation", "RunService.PostSimulation"][..],
                json!(["RunService.PreSimulation", "RunService.PostSimulation"]),
            ),
            (&["physicsSteppedTotal"][..], json!(["physicsSteppedTotal"])),
        ] {
            let block = physics(&[0., 16.], &without(removed));
            assert_eq!(block["status"], "unavailable", "{block}");
            assert_eq!(block["missing_scopes"], missing, "{block}");
            let reason = block["reason"].as_str().unwrap();
            assert!(removed.iter().all(|name| reason.contains(name)), "{block}");
            assert!(block.get("mean").is_none() && block.get("worst").is_none());
        }
    }

    #[test]
    fn physics_split_takes_scripts_inside_the_step_out_of_engine_time() {
        let inside = [
            (1, "FixedSimulationCallbacks", 5.5, 6.),
            (1, "Script_Move", 5.5, 6.),
            (1, "deferredThreads", 6., 6.25),
        ];
        let mut scopes = without(&["worldStep"]);
        let at = scopes
            .iter()
            .rposition(|s| s.1 == "physicsStepped")
            .unwrap()
            + 1;
        scopes.splice(at..at, inside);
        let block = physics(&[0., 16.], &scopes);
        assert_eq!(block["mean"][ENGINE], 2.25, "{block}");
        assert_eq!(block["mean"][STEP_SCRIPT], 0.75, "{block}");
        assert_eq!(block["mean"][TOTAL], 6., "{block}");
    }

    #[test]
    fn physics_split_reads_handlers_that_run_inside_their_event() {
        let immediate = [
            (0, "Simulation", 1., 7.),
            (0, "gameStepped", 1., 3.),
            (0, "RunService.PreSimulation", 1., 3.),
            (0, "Script_Move", 1., 3.),
            (0, "physicsSteppedTotal", 3., 6.),
            (0, "RunService.PostSimulation", 6., 7.),
            (0, "Script_Move", 6., 7.),
        ];
        let block = physics(&[0., 16.], &immediate);
        assert_eq!(block["mean"][ENGINE], 3., "{block}");
        assert_eq!(block["mean"][PRE], 2., "{block}");
        assert_eq!(block["mean"][POST], 1., "{block}");
    }

    #[test]
    fn physics_split_divides_a_scope_at_the_frame_edge() {
        let block = physics(&[0., 4., 16.], STEP);
        assert_eq!(block["frames"], 2, "{block}");
        assert_eq!(block["mean"][ENGINE], 1.5, "{block}");
        assert_eq!(block["mean"][TOTAL], 3., "{block}");
        assert_eq!(block["worst"]["frame_id"], 2, "{block}");
        assert_eq!(block["worst"][ENGINE], 2.5, "{block}");
        assert_eq!(block["worst"][POST], 1., "{block}");
    }

    #[test]
    fn physics_split_skips_frames_it_cannot_measure() {
        let scopes = [STEP, &later(STEP, 16.), &later(STEP, 32.)].concat();
        let mut data = viewer(&[0., 16., 32., 48.], &scopes);
        data["Harness"]["Frames"][0]["CpuPartial"] = json!(true);
        for key in ["Types", "TimerIds", "Times"] {
            data["Frames"][1][key][0].as_array_mut().unwrap().drain(..2);
        }
        let block = report(&data, json!({}));
        assert_eq!(block["frames"], 1, "{block}");
        assert_eq!(block["skipped_frames"], 2, "{block}");
        assert_eq!(block["worst"]["absolute_frame_id"], 902, "{block}");

        data["Harness"]["Frames"][2]["CpuPartial"] = json!(true);
        let block = report(&data, json!({}));
        assert_eq!(block["status"], "unavailable", "{block}");
        assert_eq!(block["skipped_frames"], 3, "{block}");
    }

    #[test]
    fn physics_split_reports_an_unreadable_export_without_counts() {
        let block = super::report(json!({}));
        assert_eq!(block["status"], "unavailable", "{block}");
        assert_eq!(block["reason"], "expected package viewer-data JSON");
        assert!(block.get("frames").is_none() && block.get("skipped_frames").is_none());
    }

    #[test]
    fn physics_split_covers_the_marker_window() {
        let marked = [(1, "Case", 17., 17.5)];
        let mut heavy = later(STEP, 0.);
        heavy.push((0, "physicsSteppedTotal", 10., 14.));
        let scopes = [&heavy[..], &marked, &later(STEP, 17.)].concat();
        let data = viewer(&[0., 16., 32.], &scopes);
        let whole = report(&data, json!({}));
        assert_eq!(whole["worst"]["frame_id"], 1, "{whole}");
        assert_eq!(whole["mean"][TOTAL], 8., "{whole}");
        let window = report(&data, json!({"marker": "Case"}));
        assert_eq!(window["frames"], 1, "{window}");
        assert_eq!(window["worst"]["frame_id"], 2, "{window}");
        assert_eq!(window["mean"][TOTAL], 6., "{window}");
    }
}
