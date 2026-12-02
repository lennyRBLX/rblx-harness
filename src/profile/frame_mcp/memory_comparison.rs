use anyhow::{ensure, Result};
use serde_json::{json, Number, Value};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Default)]
pub(super) struct Readings {
    pub(super) metrics: BTreeMap<&'static str, Option<Number>>,
    pub(super) categories: BTreeMap<String, Number>,
}

#[derive(Clone, Copy)]
enum Delta {
    Integer(i128),
    Decimal(f64),
}

impl Delta {
    fn between(baseline: Option<&Number>, candidate: Option<&Number>) -> Option<Self> {
        let (before, after) = baseline.zip(candidate)?;
        if let Some((a, b)) = before.as_u64().zip(after.as_u64()) {
            Some(Self::Integer(i128::from(b) - i128::from(a)))
        } else {
            Some(Self::Decimal(after.as_f64()? - before.as_f64()?))
        }
    }

    fn cmp(self, other: Self) -> Ordering {
        // The integer differences are at most u64::MAX in magnitude. Comparing
        // the integer part first preserves byte precision when a source mixes
        // JSON integers and fractional measurements.
        fn whole_vs_decimal(a: i128, b: f64) -> Ordering {
            a.cmp(&(b as i128))
                .then_with(|| 0f64.partial_cmp(&b.fract()).unwrap())
        }
        match (self, other) {
            (Self::Integer(a), Self::Integer(b)) => a.cmp(&b),
            (Self::Decimal(a), Self::Decimal(b)) => a.partial_cmp(&b).unwrap(),
            (Self::Integer(a), Self::Decimal(b)) => whole_vs_decimal(a, b),
            (Self::Decimal(a), Self::Integer(b)) => whole_vs_decimal(b, a).reverse(),
        }
    }

    fn json(self) -> Value {
        match self {
            Self::Decimal(value) => json!(value),
            // serde_json stores i64/u64. Preserve an even larger negative difference exactly.
            Self::Integer(value) => Number::from_i128(value)
                .map(Value::Number)
                .unwrap_or_else(|| Value::String(value.to_string())),
        }
    }
}

fn compared(before: Option<&Number>, after: Option<&Number>, delta: Option<Delta>) -> Value {
    json!({"baseline":before,"candidate":after,"delta":delta.map(Delta::json)})
}

pub(super) fn compare(
    before: &Value,
    after: &Value,
    baseline: Readings,
    candidate: Readings,
    limit: usize,
) -> Result<Value> {
    ensure!(
        before["source"] == after["source"] && before["unit"] == after["unit"],
        "memory captures must have the same source and unit"
    );
    ensure!(
        before["side"] == after["side"],
        "Stats captures have different sides"
    );
    if let (Some(a), Some(b)) = (before["place_id"].as_str(), after["place_id"].as_str()) {
        ensure!(
            a.trim_start_matches('0') == b.trim_start_matches('0'),
            "memory captures have different PlaceIds"
        );
    }
    let mut metrics = serde_json::Map::new();
    for (name, candidate) in &candidate.metrics {
        let before = baseline.metrics.get(name).and_then(Option::as_ref);
        let after = candidate.as_ref();
        metrics.insert(
            (*name).to_owned(),
            compared(before, after, Delta::between(before, after)),
        );
    }
    let names: BTreeSet<_> = baseline
        .categories
        .keys()
        .chain(candidate.categories.keys())
        .collect();
    let count = names.len();
    let mut matched = 0;
    let mut rows: Vec<_> = names
        .into_iter()
        .map(|name| {
            let before = baseline.categories.get(name);
            let after = candidate.categories.get(name);
            let delta = Delta::between(before, after);
            matched += usize::from(delta.is_some());
            (name, before, after, delta)
        })
        .collect();
    rows.sort_unstable_by(|a, b| {
        let by_growth = match (a.3, b.3) {
            (Some(x), Some(y)) => y.cmp(x),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        by_growth.then_with(|| a.0.cmp(b.0))
    });
    let categories: Vec<_> = rows
        .into_iter()
        .take(limit)
        .map(|(name, before, after, delta)| {
            let mut row = compared(before, after, delta);
            row["name"] = json!(name);
            row
        })
        .collect();
    Ok(
        json!({"baseline_path":before["path"],"candidate_path":after["path"],"source":after["source"],"unit":after["unit"],
        "baseline_place_id":before["place_id"],"candidate_place_id":after["place_id"],"side":after["side"],
        "basis":"last observed value of each metric in each capture","metrics":metrics,
        "category_count":count,"matched_categories":matched,"omitted_categories":count-categories.len(),"categories":categories}),
    )
}

#[cfg(test)]
mod tests {
    use super::super::{memory, MemoryArgs};
    use super::*;
    use std::{fs, path::Path};

    fn run(root: &Path, baseline: &str, candidate: &str, limit: usize) -> Result<Value> {
        memory(
            root,
            &MemoryArgs {
                path: candidate.into(),
                baseline_path: Some(baseline.into()),
                limit: Some(limit),
            },
        )
    }

    fn save(root: &Path, name: &str, data: &Value) {
        fs::write(root.join(name), serde_json::to_vec(data).unwrap()).unwrap();
    }

    #[test]
    fn stats_compares_last_observed_tags_before_limiting_and_rejects_mismatched_identity() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let mut data = json!({"schema":"roblox-stats-memory-v1","side":"CLIENT","place_id":"00123","samples":[
            {"elapsed_s":0,"total_mb":102,"instance_count":4,"tags_mb":{"Growing":1.5,"Gone":4}},
            {"elapsed_s":1,"total_mb":101,"tags_mb":{"Steady":1000}}]});
        save(&root, "before.json", &data);
        data["place_id"] = json!("123");
        data["samples"] = json!([
            {"elapsed_s":0,"total_mb":99,"instance_count":2,"tags_mb":{"Growing":8.5,"New":18}},
            {"elapsed_s":1,"total_mb":97,"tags_mb":{"Steady":999}}
        ]);
        save(&root, "after.json", &data);
        let out = run(&root, "before.json", "after.json", 1).unwrap();
        assert_eq!(out["tags"][0]["name"], "Steady"); // existing single-capture peak ranking
        assert!(out["instance_count"]["latest"].is_null()); // sparse final sample
        let cmp = &out["comparison"];
        assert_eq!(
            cmp["metrics"]["total_mb"],
            json!({"baseline":101,"candidate":97,"delta":-4})
        );
        assert_eq!(
            cmp["metrics"]["instance_count"],
            json!({"baseline":4,"candidate":2,"delta":-2})
        );
        assert_eq!(
            cmp["categories"][0],
            json!({"name":"Growing","baseline":1.5,"candidate":8.5,"delta":7.})
        );
        assert_eq!(cmp["category_count"], 4);
        assert_eq!(cmp["omitted_categories"], 3);
        assert_eq!(cmp["baseline_place_id"], "00123");
        assert_eq!(cmp["candidate_place_id"], "123");
        assert_eq!(cmp["side"], "CLIENT");
        let all = run(&root, "before.json", "after.json", 4).unwrap();
        let rows = &all["comparison"]["categories"];
        assert_eq!(rows[1]["delta"], -1);
        assert_eq!(
            rows[2],
            json!({"name":"Gone","baseline":4,"candidate":null,"delta":null})
        );
        assert_eq!(
            rows[3],
            json!({"name":"New","baseline":null,"candidate":18,"delta":null})
        );
        data["side"] = json!("SERVER");
        save(&root, "after.json", &data);
        assert!(run(&root, "before.json", "after.json", 1)
            .unwrap_err()
            .to_string()
            .contains("sides"));
        data["side"] = json!("CLIENT");
        data["place_id"] = json!("124");
        save(&root, "after.json", &data);
        assert!(run(&root, "before.json", "after.json", 1)
            .unwrap_err()
            .to_string()
            .contains("PlaceIds"));
        assert!(run(&root, "../before.json", "after.json", 1).is_err());
    }

    #[test]
    fn microprofiler_reports_observed_metrics_and_exact_full_path_counter_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for (name, free) in [("a", None), ("b", Some(27))] {
            let known_place = if name == "a" { None } else { Some(1) };
            let data = json!({"GeneralInfo":{"PlaceId":known_place},"Frames":[{"framestart":0,"frameend":1,"usedmemorymb":15,"freememorymb":free},
                {"framestart":1,"frameend":2,"usedmemorymb":16}]});
            save(&root, &format!("{name}.json"), &data);
        }
        let r = run(&root, "a.json", "b.json", 2).unwrap();
        assert_eq!(
            r["comparison"]["metrics"]["free_mb"],
            json!({"baseline":null,"candidate":27,"delta":null})
        );
        assert!(r["comparison"]["baseline_place_id"].is_null());
        assert_eq!(r["comparison"]["candidate_place_id"], "1");
        let huge = (1u64 << 54) + 64;
        for (name, value) in [("x", huge), ("y", huge - 1)] {
            let data = json!({"LibMP":true,"Frames":[{"framestart":0,"frameend":1,"used_memory_bytes":value}],
                "LibMPCounters":[{"name":"/memory/root/heap","value_bytes":value,"frame_id":9},{"name":"/memory/root/heap","value_bytes":0,"frame_id":1}]});
            save(&root, &format!("{name}.json"), &data);
            fs::write(
                root.join(format!("{name}.csv")),
                format!(
                    "Name, Value, Limit\n/memory/root/heap,{value},0\n/memory/other/heap,90,0\n"
                ),
            )
            .unwrap();
        }
        let r = run(&root, "x.json", "y.json", 1).unwrap();
        assert_eq!(
            r["comparison"]["metrics"]["used_bytes"],
            json!({"baseline":huge,"candidate":huge-1,"delta":-1})
        );
        assert_eq!(r["comparison"]["categories"][0]["delta"], -1);
        let r = run(&root, "x.csv", "y.csv", 2).unwrap();
        assert_eq!(r["comparison"]["metrics"], json!({}));
        assert_eq!(
            r["comparison"]["categories"][0]["name"],
            "/memory/other/heap"
        );
        assert_eq!(
            r["comparison"]["categories"][1],
            json!({"name":"/memory/root/heap","baseline":huge,"candidate":huge-1,"delta":-1})
        );
        assert!(run(&root, "a.json", "x.json", 1)
            .unwrap_err()
            .to_string()
            .contains("source"));
        assert!(run(&root, "x.json", "x.csv", 1)
            .unwrap_err()
            .to_string()
            .contains("source"));
    }
}
