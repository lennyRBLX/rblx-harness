//! Result pages: the rows that fit one tool result, with a cursor to the rest.
use anyhow::{ensure, Result};
use serde_json::{json, Value};

/// Longest result, in characters of its JSON. A client saves longer ones to disk, where script
/// text must never be.
pub const PAGE_CHARS: usize = 12_000;

/// Characters of `value` as JSON.
pub fn chars(value: &Value) -> usize {
    value.to_string().chars().count()
}

/// How many rows and characters one page may hold.
pub struct Page {
    pub rows: usize,
    /// Characters of the whole result, the fields already in it included.
    pub room: usize,
}

/// Adds `total` and, as `out[key]`, the rows from `args.cursor` on that fit `page`. When rows
/// are left, `next_cursor` is the first of them. A page holds at least one row.
pub fn fill(
    out: &mut Value,
    key: &str,
    total: usize,
    args: &Value,
    page: Page,
    mut row: impl FnMut(usize) -> Result<Value>,
) -> Result<()> {
    let start = args["cursor"].as_u64().unwrap_or(0) as usize;
    ensure!(
        start == 0 || start < total,
        "bad-cursor: {start} is past the last of {total} rows; start again without a cursor"
    );
    out["total"] = json!(total);
    // Room for `key` with its brackets and for `next_cursor`.
    let mut used = chars(out) + key.len() + 40;
    let mut rows = Vec::new();
    for index in start..total.min(start.saturating_add(page.rows)) {
        let next = row(index)?;
        used += chars(&next) + 1;
        if used > page.room && !rows.is_empty() {
            break;
        }
        rows.push(next);
    }
    let next = start + rows.len();
    out[key] = json!(rows);
    if next < total {
        out["next_cursor"] = json!(next);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_join_up_within_the_room() {
        let row = |n: usize| Ok(json!({"row": n, "text": "é\"".repeat(n)}));
        let (mut cursor, mut seen, mut pages) = (json!(0), Vec::new(), 0);
        while !cursor.is_null() {
            let mut out = json!({"place": "Game"});
            let page = Page { rows: 500, room: 600 };
            fill(&mut out, "items", 40, &json!({"cursor": cursor}), page, row).unwrap();
            assert!(chars(&out) <= 600, "{}", chars(&out));
            assert_eq!(out["total"], 40);
            seen.extend(out["items"].as_array().unwrap().iter().map(|r| r["row"].as_u64().unwrap()));
            cursor = out["next_cursor"].clone();
            pages += 1;
        }
        assert_eq!(seen, (0..40).collect::<Vec<u64>>());
        assert!(pages > 3, "{pages}");
        let mut out = json!({});
        let past = fill(&mut out, "items", 3, &json!({"cursor": 3}), Page { rows: 1, room: 9 }, row);
        assert!(past.unwrap_err().to_string().starts_with("bad-cursor:"));
        // A row longer than a page still comes back, alone.
        fill(&mut out, "items", 40, &json!({"cursor": 30}), Page { rows: 9, room: 9 }, row).unwrap();
        assert_eq!((out["items"].as_array().unwrap().len(), &out["next_cursor"]), (1, &json!(31)));
    }
}
