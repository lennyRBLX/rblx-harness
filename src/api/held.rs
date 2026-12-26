//! What the harness itself holds on an engine name or on plain words: house notes, behavior
//! records and lines of the skill references. Lookups print the entries that match, never a file.
use super::{arr, contains, excerpt, line, target, text, Corpus, COMMON_WORDS};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::LazyLock,
};

/// The most reference lines one name prints; a last row places the others.
const MOST_RULES: usize = 3;
/// The most entries a word search prints, and the most members a bare name stands for.
const MOST_FOUND: usize = 5;
/// The share of the searched words' weight an entry must hold.
const SHARE: f64 = 0.6;
/// A bare member name that more classes declare needs its class named in the same line.
const MOST_CLASSES: usize = 4;
/// References that hold rules or formats and no engine facts.
const NO_FACTS: [&str; 6] = [
    "rblx-plan/",
    "rblx-new-game/",
    "/style.md",
    "/engine.md",
    "/probes.md",
    "/buffer.md",
];
/// The skill whose reference lines come first.
const MAIN_SKILL: &str = "rblx-writer/";

/// A name in backticks, such as `Humanoid:Move`, split into its owner and last part.
struct Name {
    owner: Option<String>,
    last: String,
}

/// One line of a skill reference.
pub(super) struct Rule {
    /// `<skill>/references/<file>:<line>`.
    place: String,
    text: String,
    names: Vec<Name>,
}

impl Rule {
    fn names_class(&self, class: &str) -> bool {
        self.names.iter().any(|name| match &name.owner {
            Some(owner) => owner == class,
            None => name.last == class,
        })
    }
    fn row(&self) -> String {
        format!("rule|{}|{}", self.place, self.text)
    }
}

/// An entry a word search found.
struct Found {
    kind: &'static str,
    /// The lookup that prints the entry, or the place of a reference line.
    place: String,
    text: String,
    score: f64,
}

/// The lines of every skill reference that states engine facts, headings and code left out.
pub(super) fn load(root: &Path) -> Vec<Rule> {
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`]+)`").unwrap());
    // A span counts when it is one name or call; a list such as `Health/WalkSpeed` states nothing.
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:([A-Za-z_][\w.]*)[.:])?([A-Za-z_]\w*)(?:\(.*\))?$").unwrap()
    });
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]+)\]\([^)]*\)").unwrap());
    let skills = root.join("shared/skills");
    let mut out = Vec::new();
    for file in walkdir::WalkDir::new(&skills)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
    {
        let path = file.path().strip_prefix(&skills).unwrap_or(file.path());
        let path = path.to_string_lossy().replace('\\', "/");
        if !path.contains("/references/")
            || !path.ends_with(".md")
            || NO_FACTS.iter().any(|part| path.contains(part))
        {
            continue;
        }
        let mut code = false;
        let source = fs::read_to_string(file.path()).unwrap_or_default();
        for (at, raw) in source.lines().enumerate() {
            let raw = raw.trim();
            if raw.starts_with("```") {
                code = !code;
            }
            if code
                || raw.is_empty()
                || ["```", "#", "|---", "| ---"]
                    .iter()
                    .any(|m| raw.starts_with(m))
            {
                continue;
            }
            let names = QUOTED
                .captures_iter(raw)
                .filter_map(|quoted| {
                    let name = NAME.captures(quoted.get(1)?.as_str())?;
                    Some(Name {
                        owner: name.get(1).map(|owner| owner.as_str().to_owned()),
                        last: name[2].to_owned(),
                    })
                })
                .collect();
            let shown = LINK.replace_all(raw.trim_start_matches("- ").trim_matches('|'), "$1");
            out.push(Rule {
                place: format!("{path}:{}", at + 1),
                text: line(&json!(shown)),
                names,
            });
        }
    }
    out
}

/// The lowercase words of a text: letters and digits, split at everything else.
fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The words of a text and the parts of its names, so `SetNetworkOwner` holds `network`.
fn parts(text: &str) -> HashSet<String> {
    static PART: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[A-Z]?[a-z]+|[A-Z]+|[0-9]+").unwrap());
    let parts = PART
        .find_iter(text)
        .map(|part| part.as_str().to_lowercase());
    parts.chain(words(text)).collect()
}

/// Whether two words differ only by an ending of up to 4 letters: `owner` and `ownership`.
fn akin(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
    short.len() >= 4 && long.starts_with(short) && long.len() - short.len() <= 4
}

impl Corpus {
    fn rules(&self) -> &[Rule] {
        self.rules.get_or_init(|| load(&self.root))
    }
    /// The reference lines that name a class or a member of it, the closest first.
    fn rules_on(&self, class: &str, member: Option<&str>) -> Vec<&Rule> {
        let chain = match self.chain(class) {
            chain if chain.is_empty() => vec![class.to_owned()],
            chain => chain,
        };
        let Some(member) = member else {
            let mut found: Vec<&Rule> = self
                .rules()
                .iter()
                .filter(|r| r.names_class(class))
                .collect();
            found.sort_by_key(|rule| (!rule.place.starts_with(MAIN_SKILL), rule.names.len()));
            return found;
        };
        let declared = |c: &&Value| {
            arr(&c["Members"])
                .iter()
                .any(|m| text(&m["Name"]) == member)
        };
        let common = ["Instance", "Object"].contains(&class)
            || self.classes().iter().filter(declared).count() > MOST_CLASSES;
        let mut found: Vec<((bool, bool, usize), &Rule)> = Vec::new();
        for rule in self.rules() {
            let of_class = |name: &Name| {
                name.last == member
                    && name
                        .owner
                        .as_ref()
                        .is_some_and(|owner| chain.contains(owner))
            };
            let bare = |name: &Name| name.last == member && name.owner.is_none();
            let qualified = rule.names.iter().any(of_class);
            if qualified
                || rule.names.iter().any(bare)
                    && (!common || chain.iter().any(|class| rule.names_class(class)))
            {
                let aside = !rule.place.starts_with(MAIN_SKILL);
                found.push(((!qualified, aside, rule.names.len()), rule));
            }
        }
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, rule)| rule).collect()
    }
    /// The reference lines on a name to print, and those to place. A line of another skill
    /// prints only when no house note or line of the main skill answers the name.
    fn rules_split(&self, class: &str, member: Option<&str>) -> (Vec<&Rule>, Vec<String>) {
        let main = |rule: &Rule| rule.place.starts_with(MAIN_SKILL);
        let found = self.rules_on(class, member);
        let answered =
            self.house_on(class, member).is_some() || found.iter().any(|rule| main(rule));
        let (mut shown, mut left): (Vec<&Rule>, Vec<&Rule>) =
            found.into_iter().partition(|rule| main(rule) || !answered);
        left.splice(0..0, shown.split_off(shown.len().min(MOST_RULES)));
        (shown, left.iter().map(|rule| rule.place.clone()).collect())
    }
    /// The reference lines on a name as rows, then the places of those left out.
    pub(super) fn rule_rows(&self, class: &str, member: Option<&str>) -> Vec<String> {
        let (shown, left) = self.rules_split(class, member);
        let mut rows: Vec<String> = shown.iter().map(|rule| rule.row()).collect();
        if !left.is_empty() {
            rows.push(format!("rules|also in|{}", left.join(", ")));
        }
        rows
    }
    /// Adds the reference lines on a name to its record: `rules` in full, `rules_at` by place.
    fn add_rules(&self, record: &mut Value, class: &str, member: Option<&str>) {
        let (shown, left) = self.rules_split(class, member);
        if !shown.is_empty() {
            let rows = shown.iter().map(|r| json!({"place":r.place,"text":r.text}));
            record["rules"] = rows.collect();
        }
        if !left.is_empty() {
            record["rules_at"] = json!(left);
        }
    }
    /// A member's access record with its reference lines.
    pub(super) fn with_rules(&self, mut record: Value, class: &str, member: &str) -> Value {
        self.add_rules(&mut record, class, Some(member));
        record
    }
    /// The members of a class that have a house note or a behavior record.
    fn noted_members(&self, class: &str) -> Vec<String> {
        let records = arr(&self.behavior["records"])
            .iter()
            .flat_map(|r| arr(&r["apis"]));
        let mut names: Vec<String> = self
            .overlay
            .keys()
            .map(String::as_str)
            .chain(records.filter_map(Value::as_str))
            .filter_map(|key| key.split_once([':', '.']))
            .filter(|(owner, _)| *owner == class)
            .map(|(_, member)| member.to_owned())
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }
    /// The row that names a class's members with notes.
    pub(super) fn noted_row(&self, class: &str) -> Option<String> {
        let names = self.noted_members(class);
        (!names.is_empty()).then(|| {
            format!(
                "members|{class}|house notes or records on {}: harness api behavior {class}.<member>",
                names.join(", ")
            )
        })
    }
    fn house_on(&self, class: &str, member: Option<&str>) -> Option<&String> {
        match member {
            Some(member) => self.house(class, member),
            None => self.overlay.get(class),
        }
    }
    /// The house note on a name as a row.
    pub(super) fn house_row(&self, class: &str, member: Option<&str>) -> Option<String> {
        let house = self.house_on(class, member)?;
        Some(format!(
            "house|{}|{}",
            api_name(class, member),
            line(&json!(house))
        ))
    }
    /// The rows `doc` prints above a class's or member's docs text.
    pub(super) fn held_rows(&self, class: &str, member: Option<&str>) -> Vec<String> {
        let api = api_name(class, member);
        let records = arr(&self.behavior["records"]).iter();
        let mut rows: Vec<String> = self.house_row(class, member).into_iter().collect();
        rows.extend(
            records
                .filter(|r| contains(&r["apis"], &api))
                .map(|r| format!("see|harness api behavior {}", text(&r["id"]))),
        );
        rows.extend(self.rule_rows(class, member));
        if member.is_none() {
            rows.extend(self.noted_row(class));
        }
        rows
    }
    /// The API names a behavior query stands for: a class, a member with the class that declares
    /// it, a library or datatype function the references name, or each member of a bare name, in
    /// any case, that the harness holds something on.
    pub(super) fn named(&self, query: &str) -> Vec<(String, Option<String>)> {
        let topic = |r: &Value| contains(&r["topics"], query);
        if arr(&self.behavior["records"]).iter().any(topic) {
            return Vec::new();
        }
        let Some((class, member)) = target(query) else {
            return Vec::new();
        };
        if let Some(member) = member {
            if let Some((declaring, _)) = self.member(&class, &member) {
                return vec![(declaring, Some(member))];
            }
            let outside = self.class(&class).is_none() && !query.contains(char::is_whitespace);
            return if outside && !self.rules_on(&class, Some(&member)).is_empty() {
                vec![(class, Some(member))]
            } else {
                Vec::new()
            };
        }
        if self.class(&class).is_some() {
            return vec![(class, None)];
        }
        let mut noted = Vec::new();
        let mut ruled = Vec::new();
        for c in self.classes() {
            let owner = text(&c["Name"]);
            for m in arr(&c["Members"]) {
                let name = text(&m["Name"]);
                if !name.eq_ignore_ascii_case(query) {
                    continue;
                }
                let api = (owner.to_owned(), Some(name.to_owned()));
                if self.house(owner, name).is_some() || self.has_record(&format!("{owner}.{name}"))
                {
                    noted.push(api);
                } else if !self.rules_on(owner, Some(name)).is_empty() {
                    ruled.push(api);
                }
            }
        }
        noted.extend(ruled);
        noted.truncate(MOST_FOUND);
        noted
    }
    /// Whether a behavior record has this ID, topic or API.
    pub(super) fn has_record(&self, name: &str) -> bool {
        arr(&self.behavior["records"]).iter().any(|r| {
            text(&r["id"]) == name || contains(&r["topics"], name) || contains(&r["apis"], name)
        })
    }
    /// One JSON record per name that has a house note, reference lines or noted members.
    pub(super) fn note_records(&self, names: &[(String, Option<String>)]) -> Vec<Value> {
        let mut out = Vec::new();
        for (class, member) in names {
            let member = member.as_deref();
            let mut record = json!({"record":"notes","api":api_name(class, member)});
            if let Some(house) = self.house_on(class, member) {
                record["house"] = json!(house);
            }
            self.add_rules(&mut record, class, member);
            let members = if member.is_none() {
                self.noted_members(class)
            } else {
                Vec::new()
            };
            if !members.is_empty() {
                record["members"] = json!(members);
            }
            if record.as_object().is_some_and(|r| r.len() > 2) {
                out.push(record);
            }
        }
        out
    }
    /// The harness entries that hold most of the searched words, best first.
    fn search_held(&self, query: &str) -> Vec<Found> {
        let mut wanted: Vec<String> = Vec::new();
        for word in words(query) {
            if !wanted.contains(&word) {
                wanted.push(word);
            }
        }
        if wanted.iter().any(|w| !COMMON_WORDS.contains(&w.as_str())) {
            wanted.retain(|w| !COMMON_WORDS.contains(&w.as_str()));
        }
        // Each entry: its kind, place, text and the names that count as its subject.
        let mut entries: Vec<(&'static str, String, String, HashSet<String>)> = Vec::new();
        for (key, house) in &self.overlay {
            let name = key.replacen(':', ".", 1);
            let subject = parts(key);
            entries.push((
                "house",
                format!("harness api access {name}"),
                house.clone(),
                subject,
            ));
        }
        for r in arr(&self.behavior["records"]) {
            let id = text(&r["id"]);
            let apis = arr(&r["apis"])
                .iter()
                .filter_map(Value::as_str)
                .flat_map(parts);
            entries.push((
                "record",
                format!("harness api behavior {id}"),
                format!("{} {}", line(&r["fact"]), line(&r["action"])),
                words(id).into_iter().chain(apis).collect(),
            ));
        }
        for rule in self.rules() {
            let subject = rule
                .names
                .iter()
                .map(|name| name.last.to_lowercase())
                .collect();
            entries.push(("rule", rule.place.clone(), rule.text.clone(), subject));
        }
        let held: Vec<HashSet<String>> = entries
            .iter()
            .map(|(_, _, text, subject)| parts(text).into_iter().chain(subject.clone()).collect())
            .collect();
        // A word in fewer entries weighs more.
        let weights: HashMap<&str, f64> = wanted
            .iter()
            .map(|word| {
                let on = held
                    .iter()
                    .filter(|have| have.iter().any(|h| h == word || akin(h, word)));
                (
                    word.as_str(),
                    1.0 + (held.len() as f64 / on.count().max(1) as f64).ln(),
                )
            })
            .collect();
        let total: f64 = weights.values().sum();
        let mut found: Vec<Found> = Vec::new();
        for ((kind, place, text, subject), have) in entries.into_iter().zip(&held) {
            let (mut share, mut score) = (0.0, 0.0);
            for (word, weight) in &weights {
                let exact = have.contains(*word);
                if !exact && !have.iter().any(|h| akin(h, word)) {
                    continue;
                }
                share += weight;
                score += weight
                    * (1.0
                        + if exact { 0.5 } else { 0.0 }
                        + if subject.contains(*word) { 1.0 } else { 0.0 });
            }
            if total > 0.0 && share >= SHARE * total {
                found.push(Found {
                    kind,
                    place,
                    text,
                    score,
                });
            }
        }
        found.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then(a.text.len().cmp(&b.text.len()))
                .then(a.place.cmp(&b.place))
        });
        found
    }
    /// The best harness entries for plain words, as records with the lookup that prints each.
    pub(super) fn held_records(&self, query: &str) -> Vec<Value> {
        let wanted = words(query);
        self.search_held(query)
            .into_iter()
            .take(MOST_FOUND)
            .map(|found| {
                let shown = if found.kind == "rule" {
                    found.text
                } else {
                    excerpt(&found.text, &wanted)
                };
                json!({"kind":found.kind,"place":found.place,"text":shown})
            })
            .collect()
    }
}

/// `Class` or `Class.Member`.
fn api_name(class: &str, member: Option<&str>) -> String {
    member.map_or(class.to_owned(), |member| format!("{class}.{member}"))
}

/// A held record as a text row.
pub(super) fn held_row(held: &Value) -> String {
    format!(
        "{}|{}|{}",
        text(&held["kind"]),
        text(&held["place"]),
        text(&held["text"])
    )
}
