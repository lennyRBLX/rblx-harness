//! Script templates for new services, controllers, GUIs, updates, modules and scripts, created in
//! Studio in one batch.
use super::{frame, safe, BOILER};
use anyhow::{ensure, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::source::SourceSet;
use crate::studio_link::BatchEntry;
use crate::studio_write::{StudioTarget, StudioWrites};

const SERVER_SCRIPT: &str = r#"--!strict
local function startServer(serverScripts: ServerScriptService)
	-- Require server-owned modules from serverScripts here.
end

startServer(game:GetService("ServerScriptService"))
"#;

const CLIENT_SCRIPT: &str = r#"--!strict
local function startClient(player: Player)
	-- Initialize local input or UI for this player here.
end

startClient(game:GetService("Players").LocalPlayer)
"#;

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum BoilerplateKind {
    Service,
    Controller,
    Gui,
    Update,
    DataModule,
    ToolHandler,
    /// A ModuleScript under ReplicatedStorage/Modules, or under `parent`.
    Module,
    /// A server Script under ServerScriptService, or under `parent`.
    ServerScript,
    /// A LocalScript under StarterPlayerScripts, or under `parent`.
    ClientScript,
}

impl BoilerplateKind {
    fn shared_only(self) -> bool {
        matches!(
            self,
            Self::Update
                | Self::DataModule
                | Self::Module
                | Self::ServerScript
                | Self::ClientScript
        )
    }

    fn takes_parent(self) -> bool {
        matches!(self, Self::Module | Self::ServerScript | Self::ClientScript)
    }

    /// Parent instance path and class in the Studio layout; a place uses its `PlaceServices`,
    /// `PlaceControllers` or `PlaceChildren` folder.
    fn studio_parent(self, place: Option<&str>) -> (&'static str, &'static str) {
        use crate::studio_write::{
            CONTROLLERS, PLACE_CHILDREN_GUI, PLACE_CONTROLLERS, PLACE_SERVICES, SERVICES,
        };
        let shared = place.is_none();
        match self {
            Self::Service | Self::ToolHandler if shared => (SERVICES, "ModuleScript"),
            Self::Service | Self::ToolHandler => (PLACE_SERVICES, "ModuleScript"),
            Self::Controller if shared => (CONTROLLERS, "ModuleScript"),
            Self::Controller => (PLACE_CONTROLLERS, "ModuleScript"),
            Self::Gui if shared => (
                "StarterPlayer/StarterPlayerScripts/Controllers/Gui",
                "ModuleScript",
            ),
            Self::Gui => (PLACE_CHILDREN_GUI, "ModuleScript"),
            Self::Update => ("ServerScriptService/Services/Updates", "ModuleScript"),
            Self::DataModule => ("ReplicatedStorage/Data", "ModuleScript"),
            Self::Module => ("ReplicatedStorage/Modules", "ModuleScript"),
            Self::ServerScript => ("ServerScriptService", "Script"),
            Self::ClientScript => ("StarterPlayer/StarterPlayerScripts", "LocalScript"),
        }
    }

    fn render(self, date: &str) -> String {
        let template = match self {
            Self::Service => "FRAME",
            Self::Controller => "CONTROLLER_FRAME",
            Self::Gui => "GUI_FRAME",
            Self::Update => "UPDATE_FRAME",
            Self::DataModule => "DATA_FRAME",
            Self::ToolHandler => "TOOL_FRAME",
            Self::Module => return "const m = {}\n\nreturn m\n".to_owned(),
            Self::ServerScript => return SERVER_SCRIPT.to_owned(),
            Self::ClientScript => return CLIENT_SCRIPT.to_owned(),
        };
        let text = frame(BOILER, template);
        if self == Self::Update {
            text.replace("{date}", date)
                .replace("{{", "{")
                .replace("}}", "}")
        } else {
            text
        }
    }

    fn matches_template(self, existing: &str, expected: &str) -> bool {
        if existing == expected {
            return true;
        }
        // A retry on a later day must recognize an unchanged update scaffold.
        self == Self::Update
            && existing
                .lines()
                .next()
                .and_then(|line| {
                    line.strip_prefix("const RELEASE_DATE = \"")?
                        .strip_suffix('"')
                })
                .is_some_and(|date| {
                    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
                        && existing == self.render(date)
                })
    }
}

/// Where a script goes: the standard folder of its kind for shared code or one place, or an
/// escaped instance path the caller names.
#[derive(Clone, Copy, Default)]
pub(crate) struct Placement<'a> {
    pub(crate) place: Option<&'a str>,
    pub(crate) parent: Option<&'a str>,
}

fn validate(kind: BoilerplateKind, name: &str, at: Placement) -> Result<()> {
    ensure!(safe(name) && name.len() <= 128 && !name.eq_ignore_ascii_case("init"),
        "name must be 1–128 ASCII letters and digits, starting with a letter. The module name init is reserved.");
    ensure!(
        at.parent.is_none() || kind.takes_parent(),
        "parent goes with the module, server-script and client-script kinds only"
    );
    ensure!(
        at.parent.is_some_and(|parent| parent != kind.studio_parent(None).0)
            || !(kind == BoilerplateKind::ServerScript && name.eq_ignore_ascii_case("Server")
            || kind == BoilerplateKind::ClientScript && name.eq_ignore_ascii_case("Client")),
        "the project scaffold owns the Server and Client bootstrap scripts"
    );
    if let Some(place) = at.place {
        ensure!(
            safe(place) && place.len() <= 128,
            "place must be a name of up to 128 ASCII letters and digits starting with a letter"
        );
        ensure!(
            !kind.shared_only(),
            "this kind has only a shared mount. Omit place."
        );
    }
    Ok(())
}

/// Plans a boilerplate script in Studio scripts read into `set`: a create batch, an empty batch
/// when the same template is already there, or an error when other text holds the name.
/// Returns the instance path, whether it is created, and the batch.
pub(crate) fn plan_boilerplate_studio(
    set: &SourceSet,
    kind: BoilerplateKind,
    name: &str,
    at: Placement,
    date: &str,
) -> Result<(Value, Vec<BatchEntry>)> {
    validate(kind, name, at)?;
    let (standard, class_name) = kind.studio_parent(at.place);
    let path = crate::studio_write::child(at.parent.unwrap_or(standard), name);
    let source = kind.render(date);
    let mut writes = StudioWrites::new(set);
    if let Some(existing) = writes.read(&path)? {
        ensure!(
            kind.matches_template(&existing, &source),
            "target exists at {path}. Existing content was preserved."
        );
        return Ok((json!({"path": path, "created": false}), Vec::new()));
    }
    writes.put(&path, source, class_name)?;
    Ok((json!({"path": path, "created": true}), writes.batch()?))
}

/// `write_boilerplate` with a Studio target: reads the place and commits one create batch.
/// `parent` takes any container path.
pub(crate) fn write_boilerplate_studio(
    target: &StudioTarget,
    kind: BoilerplateKind,
    name: &str,
    place: Option<&str>,
    parent: Option<&str>,
) -> Result<Value> {
    let parent = parent.map(crate::studio_write::container_path).transpose()?;
    let at = Placement {
        place,
        parent: parent.as_deref(),
    };
    validate(kind, name, at)?;
    let mut rpc = target.connect()?;
    let set = crate::studio_write::read_write_roots(&mut rpc, at.parent)?;
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    let (result, batch) = plan_boilerplate_studio(&set, kind, name, at, &date)?;
    crate::studio_write::commit(&mut rpc, &batch)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn studio_boilerplate_plans_one_create_and_recognizes_its_template() {
        use crate::source::SourceEntry;
        use crate::source_digest::digest;
        let date = "2026-12-03";
        let frame = BoilerplateKind::Service.render(date);
        let entry = |path: &str, text: &str| SourceEntry {
            instance_path: path.into(),
            class_name: "ModuleScript".into(),
            run_context: None,
            digest: digest(text.as_bytes()),
            text: text.into(),
        };
        let set = SourceSet {
            place_id: 1,
            entries: vec![
                entry("ServerScriptService/Services/Shop", &frame),
                entry("ServerScriptService/PlaceServices/Queue", "return 1\n"),
            ],
        };
        let plan_at = |kind, name, at| plan_boilerplate_studio(&set, kind, name, at, date);
        let plan = |kind, name, place| {
            let parent = None;
            plan_at(kind, name, Placement { place, parent })
        };
        let (result, batch) = plan(BoilerplateKind::Service, "Inventory", None).unwrap();
        assert_eq!(result["path"], "ServerScriptService/Services/Inventory");
        assert_eq!(result["created"], true);
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].new_text, frame);
        let create = batch[0].create.as_ref().unwrap();
        assert_eq!(create.parent, "ServerScriptService/Services");
        let (result, batch) = plan(BoilerplateKind::ClientScript, "Input", None).unwrap();
        assert_eq!(result["path"], "StarterPlayer/StarterPlayerScripts/Input");
        assert_eq!(batch[0].create.as_ref().unwrap().class_name, "LocalScript");
        let (result, batch) = plan(BoilerplateKind::Controller, "Hud", Some("Lobby")).unwrap();
        assert_eq!(
            result["path"],
            "StarterPlayer/StarterPlayerScripts/PlaceControllers/Hud"
        );
        assert_eq!(batch.len(), 1);
        let (result, batch) = plan(BoilerplateKind::Service, "Shop", None).unwrap();
        assert_eq!(result["created"], false);
        assert!(batch.is_empty());
        let error = plan(BoilerplateKind::Service, "Queue", Some("Lobby"))
            .err()
            .unwrap();
        assert!(error.to_string().contains("target exists"), "{error}");
        assert!(plan(BoilerplateKind::Module, "Units", Some("Lobby")).is_err());

        let under = |kind, name, parent| {
            let place = None;
            plan_at(kind, name, Placement { place, parent: Some(parent) })
        };
        let (result, batch) =
            under(BoilerplateKind::ClientScript, "Client", "ReplicatedStorage/Sword").unwrap();
        assert_eq!(result["path"], "ReplicatedStorage/Sword/Client");
        assert_eq!(batch[0].create.as_ref().unwrap().parent, "ReplicatedStorage/Sword");
        for (kind, name, parent, cause) in [
            (BoilerplateKind::Service, "Shop", "ServerStorage", "parent goes with"),
            (BoilerplateKind::ServerScript, "Server", "ServerScriptService", "bootstrap"),
        ] {
            let error = under(kind, name, parent).err().unwrap();
            assert!(error.to_string().contains(cause), "{error}");
        }
    }

    #[test]
    fn studio_boilerplate_commits_through_the_fake_studio() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("studio.json");
        fs::write(&state, r#"{"place_id": 1, "scripts": []}"#).unwrap();
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/studio_link/fake_studio.py");
        let target = StudioTarget {
            studio_id: "fake".into(),
            mcp_cmd: Some(format!(
                "/usr/bin/python3 '{}' '{}'",
                script.display(),
                state.display()
            )),
        };
        let result =
            write_boilerplate_studio(&target, BoilerplateKind::Module, "Units", None, None)
                .unwrap();
        assert_eq!(result["path"], "ReplicatedStorage/Modules/Units");
        let again =
            write_boilerplate_studio(&target, BoilerplateKind::Module, "Units", None, None)
                .unwrap();
        assert_eq!(again["created"], false);
        let value: Value = serde_json::from_str(&fs::read_to_string(&state).unwrap()).unwrap();
        assert_eq!(value["scripts"][0]["source"], "const m = {}\n\nreturn m\n");
        assert_eq!(value["scripts"][0]["class"], "ModuleScript");
        let commits = value["calls"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| *c == "commit:commit")
            .count();
        assert_eq!(commits, 1);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
