use super::{frame, safe, BOILER};
use anyhow::{bail, ensure, Context, Result};
use cap_std::fs::{Dir, OpenOptions};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{ErrorKind, Read, Write};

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
    /// A ModuleScript replicated to all clients, under ReplicatedStorage/Modules.
    Module,
    /// A shared-tree server Script under ServerScriptService.
    ServerScript,
    /// A shared-tree LocalScript under StarterPlayerScripts.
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

    fn directory(self, place: Option<&str>) -> String {
        let subtree = match self {
            Self::Service | Self::ToolHandler => "ServerScriptService/Services",
            Self::Controller => "StarterPlayer/StarterPlayerScripts/Controllers",
            Self::Gui => "StarterPlayer/StarterPlayerScripts/Controllers/Gui",
            Self::Update => "ServerScriptService/Services/Updates",
            Self::DataModule => "ReplicatedStorage/Data",
            Self::Module => "ReplicatedStorage/Modules",
            Self::ServerScript => "ServerScriptService",
            Self::ClientScript => "StarterPlayer/StarterPlayerScripts",
        };
        match place {
            Some(name) => format!("places/{name}/src/{subtree}"),
            None => format!("shared/src/{subtree}"),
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

fn existing(dir: &Dir, name: &str) -> Result<Option<cap_std::fs::Metadata>> {
    match dir.symlink_metadata(name) {
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn write_boilerplate(
    root: &Dir,
    kind: BoilerplateKind,
    name: &str,
    place: Option<&str>,
) -> Result<Value> {
    ensure!(safe(name) && name.len() <= 128 && !name.eq_ignore_ascii_case("init"),
        "name must be 1–128 ASCII letters and digits, starting with a letter. The module name init is reserved.");
    ensure!(
        !(kind == BoilerplateKind::ServerScript && name.eq_ignore_ascii_case("Server")
            || kind == BoilerplateKind::ClientScript && name.eq_ignore_ascii_case("Client")),
        "the project scaffold owns the Server and Client bootstrap scripts"
    );
    let mut require_place_dir = false;
    if let Some(place) = place {
        ensure!(
            safe(place) && place.len() <= 128,
            "place must be a name of up to 128 ASCII letters and digits starting with a letter"
        );
        ensure!(
            !kind.shared_only(),
            "this kind has only a shared mount. Omit place."
        );
        require_place_dir = place == "default"
            || !existing(root, &format!("{place}.project.json"))?.is_some_and(|m| m.is_file());
    }
    let directory = kind.directory(place);
    let mut dir = root.try_clone()?;
    for (i, component) in directory.split('/').enumerate() {
        if !require_place_dir || i >= 2 {
            match dir.create_dir(component) {
                Ok(()) => (),
                Err(err) if err.kind() == ErrorKind::AlreadyExists => (),
                Err(err) => {
                    return Err(err)
                        .with_context(|| format!("cannot create {component} in {directory}"))
                }
            }
        }
        ensure!(
            existing(&dir, component)?.is_some_and(|m| m.is_dir() && !m.is_symlink()),
            "missing directory or symlink at {component} in {directory}"
        );
        dir = dir.open_dir(component)?;
    }
    let suffix = match kind {
        BoilerplateKind::ServerScript => ".server.luau",
        BoilerplateKind::ClientScript => ".client.luau",
        _ => ".luau",
    };
    let file = format!("{name}{suffix}");
    for other in [
        "",
        ".lua",
        ".luau",
        ".server.lua",
        ".server.luau",
        ".client.lua",
        ".client.luau",
    ] {
        if other != suffix && existing(&dir, &format!("{name}{other}"))?.is_some() {
            bail!("another source already provides {directory}/{name}{other}");
        }
    }
    let source = kind.render(&chrono::Local::now().format("%Y-%m-%d").to_string());
    let path = format!("{directory}/{file}");
    if existing(&dir, &file)?.is_none() {
        let temp = format!(".rblx-harness-{}.tmp", uuid::Uuid::new_v4());
        let mut staged = dir.open_with(&temp, OpenOptions::new().write(true).create_new(true))?;
        let published = (|| {
            staged.write_all(source.as_bytes())?;
            drop(staged);
            dir.hard_link(&temp, &dir, &file)
        })();
        let cleanup = dir.remove_file(&temp);
        match published {
            Ok(()) => {
                cleanup?;
                return Ok(json!({"path": path, "created": true}));
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => cleanup?,
            Err(err) => return Err(err).with_context(|| format!("cannot create {path}")),
        }
    }
    let meta = dir.symlink_metadata(&file)?;
    ensure!(
        meta.is_file() && !meta.is_symlink() && meta.len() == source.len() as u64,
        "target exists at {path}. Existing content was preserved."
    );
    let mut content = String::new();
    dir.open(&file)?
        .take(meta.len() + 1)
        .read_to_string(&mut content)?;
    ensure!(
        kind.matches_template(&content, &source),
        "target exists at {path}. Existing content was preserved."
    );
    Ok(json!({"path": path, "created": false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn concurrent_calls_publish_one_complete_file_in_the_mapped_place() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("Lobby.project.json"), "{}").unwrap();
        let project = Dir::open_ambient_dir(temp.path(), cap_std::ambient_authority()).unwrap();
        let created = std::thread::scope(|scope| {
            let calls: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        write_boilerplate(
                            &project,
                            BoilerplateKind::Service,
                            "Inventory",
                            Some("Lobby"),
                        )
                        .unwrap()
                    })
                })
                .collect();
            calls
                .into_iter()
                .filter_map(|call| call.join().unwrap()["created"].as_bool())
                .filter(|created| *created)
                .count()
        });
        assert_eq!(created, 1);
        let path = temp
            .path()
            .join("places/Lobby/src/ServerScriptService/Services/Inventory.luau");
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("function m:Start()"));
        fs::write(&path, "return 12\n").unwrap();
        assert!(write_boilerplate(
            &project,
            BoilerplateKind::Service,
            "Inventory",
            Some("Lobby")
        )
        .is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "return 12\n");
    }

    #[cfg(unix)]
    #[test]
    fn boilerplate_rejects_linked_parents_and_targets() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let project = Dir::open_ambient_dir(temp.path(), cap_std::ambient_authority()).unwrap();
        let shared = temp.path().join("shared");
        symlink(outside.path(), &shared).unwrap();
        assert!(write_boilerplate(&project, BoilerplateKind::Module, "Units", None).is_err());
        assert!(outside.path().read_dir().unwrap().next().is_none());
        fs::remove_file(&shared).unwrap();
        let parent = shared.join("src/ReplicatedStorage/Modules");
        fs::create_dir_all(&parent).unwrap();
        let dangling = outside.path().join("missing");
        symlink(&dangling, parent.join("Units.luau")).unwrap();
        assert!(write_boilerplate(&project, BoilerplateKind::Module, "Units", None).is_err());
        assert!(!dangling.exists());
    }
}
