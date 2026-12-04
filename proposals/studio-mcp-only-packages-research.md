# Roblox Packages as a replacement for filesystem sharing (research, 2026-12-03)

Confidence key: [D] stated in official docs, [F] DevForum, [I] inference, [U] unconfirmed.
Sources fetched this session. Docs: https://create.roblox.com/docs/projects/assets/packages.md ,
PackageLink https://create.roblox.com/docs/reference/engine/classes/PackageLink.md ,
AssetService https://create.roblox.com/docs/reference/engine/classes/AssetService.md ,
Open Cloud https://create.roblox.com/docs/cloud/reference/features/assets.md ,
usage guide https://create.roblox.com/docs/cloud/guides/usage-assets.md ,
ScriptEditorService https://create.roblox.com/docs/reference/engine/classes/ScriptEditorService.md

## Corrections to pre-verified facts
- PackageLink.Status is also RobloxScriptSecurity (read/write), not only AutoUpdate. [D PackageLink.md]
- PackageLink is NotCreatable: "Scripts cannot create it. Studio is the only way to add one." Always first child. Parentable only to instances publishable independently of the DataModel. [D]
- GetAssetIdsForPackageAsync(packageAssetId) returns the asset IDs CONTAINED in the package (Security None, capability AssetRead). Docs do not say it lists places that use the package. [D AssetService.md] Treat "which places use this package" as unavailable via API. [U]
- Packages are not a distinct asset type for CreateAssetAsync: they are Models with option IsPackage (default TRUE). [D AssetService.md]

## Q1 Lifecycle
- Create: Studio Explorer/viewport "Convert to Package" (user or group owner; ownership cannot be transferred later). Adds PackageLink. [D packages.md]
  Alternative: AssetService:CreateAssetAsync(instance, Model, {Name, IsPackage=true, CreatorId/Type}) from a LOCAL PLUGIN, no prompt. [D AssetService.md] Creates the asset, but a placed copy still needs a PackageLink, which only Studio's Convert/Insert flow adds. [I]
- Publish new version: Studio right-click "Publish to Package", or AssetService:CreateAssetVersionAsync(instance, Model, assetId, {IsPackage}) (plugin only, no UI prompt). [D] Open Cloud PATCH /assets/v1/assets/{id} (asset:write, universe-places:write, universe:publish) creates a version; docs say content update supports Models and Places; usage guide lists .rbxm/.rbxmx under Model but one guide version says only .fbx updates are supported. Docs conflict. [D/U] https://create.roblox.com/docs/cloud/guides/usage-assets.md ; DevForum "Open Cloud Upload Support for More Asset Types" https://devforum.roblox.com/t/open-cloud-upload-support-for-more-asset-types/4022082 (date not shown).
- Version list / rollback: Open Cloud GET .../versions (page size 1-50), POST .../versions:rollback (body assetVersion=assets/{id}/versions/{n}). In Studio: Package Details > Versions checkmark. [D]
- Does a no-UI publish reach other places? Instances pick it up only via AutoUpdate on place open in Studio, Get Latest Package, or Update All. No live push. [D packages.md; F https://devforum.roblox.com/t/improved-visibility-of-package-state-and-actions/3065472 (Jul 12 2024, re-rolled Aug 7 2024)]
- Unconfirmed: whether a version created through Open Cloud or CreateAssetVersionAsync on an IsPackage model is recognised as a package version by PackageLink (VersionNumber increments). No doc states it. Must be tested by a human with a scratch package. [U]

## Q2 AutoUpdate
- PackageLink.AutoUpdate (RobloxScriptSecurity r/w, default false). Applies "when a place opens in Studio". [D] Published servers run the saved place; they only change after the place is republished from Studio. A published place does not need the package published first because the modified version is saved with the place. [D]
- Once a copy is modified, AutoUpdate is disabled/ignored until publish or revert. Update All (right-click package, choose places) saves places but does not publish them, skips modified copies with a warning count; close other Studio instances first. [D]
- Overrides: root attributes become the default configuration on publish. Per-copy changes show bold italic; on update modified values are kept, other attributes take the new default. Scripts are the only way config affects behavior. Reverting does not reset configurations. [D]
- Not counted as modifications: renaming root, moving/rotating a BasePart/Model/GuiObject root, toggling LayerCollector.Enabled on root GUI, welds to outside instances. [D]
- Feature-package replies: multi-place users must upload each place manually; auto-update discouraged where config scripts are edited. https://devforum.roblox.com/t/announcing-feature-packages/3301611 (Dec 11 2024, upd Jan 14 2025) [F]
- Requests for live updates of published games: team "brainstorming" (2024 thread above). Not confirmed shipped. [U]

## Q3 Scripts in packages
- Unmodified package: scripts read-only; a link unlocks, which marks the WHOLE package modified even with no edit. After publish returns to read-only. [D packages.md]
- Modified scripts in a place are saved with the place. Compare Package Versions has a line-by-line Script view. [D]
- Team Create: older thread says only the package owner can publish (2019, staff "intended"; collaborator feature planned, not confirmed) https://devforum.roblox.com/t/team-create-users-cannot-update-packages/357035 [F, old]. Current docs mention Edit permission levels (Use & View vs Edit) so edit-rights collaborators can presumably publish. [D/I]
- Drafts / Live Scripting: Team Create script edits go to Drafts or Live Scripting (https://devforum.roblox.com/t/live-scripting-full-release/2816335). Interaction with package unlock is not documented. [U]
- Script Sync / external sync: no doc found. A PackageLink cannot be created or set by script, and devs asked for such an API for Rojo-like tools (2024 thread). Writing .Source on a package script through sync would make the copy "modified" (inferred from the modification rule). [I]

## Q4 Nesting and placement
- Nested packages edit independently; modifying a nested one marks it and the parent modified; publish nested first; AutoUpdate applies only to the top-level parent. [D]
- Root must be publishable independently of the DataModel, so a service itself (ServerScriptService, ReplicatedStorage, StarterPlayerScripts) cannot be the root. A Folder or Script/ModuleScript child of those can. [D/I]
- Known nested AutoUpdate report (Feb 2023, reporter could not reproduce, unresolved): https://devforum.roblox.com/t/nested-packages-no-longer-respect-the-autoupdate-property/2171919 [F]
- Complete "cannot package" list: not found in the docs read. [U]

## Q5 Ownership and permissions
- User or group owner at conversion; no transfer. Permission levels: Use & View, Edit. Revoking blocks reinsertion/updates, existing copies remain. Experience access set in Creator Dashboard > Development Items > Models & Packages > Permissions > Experiences (universe IDs). Restricted assets you cannot use are invisible at runtime. [D packages.md]
- Open Cloud permissions API: SubjectType Universe with action Use for Model; AssetGrantRequest has grantToDependencies. [D assets.md] Could grant a package to a universe without Dashboard UI. [I, untested]
- Toolbox shows owned, friend (Edit/Use) and group packages since Aug 2024 rollout. [F]

## Q6 Discovery
- Contents: GetAssetIdsForPackageAsync (above). Versions: Open Cloud versions list/get, rollback. Search: Studio MCP search_asset(assetType Package). Listing every place using a package: no API found. [U]
- Open Cloud rate limits: 60/min per IP per key (reference) / create 120/min (assets.md); 20 MB per file. [D usage-assets.md]

## Q7 Limits and gotchas
- 20 MB upload via Open Cloud. In-Studio package size limit: not found. [U]
- PackageLink.AutoUpdate/Status/PackageUIService/PackageService are RobloxScriptSecurity; execute_luau cannot toggle them. [pre-verified]
- Update All does not publish places; closed Studio instances required. [D]
- Services/controllers with place-specific edits become modified copies and stop receiving updates.
- Runtime behaviour in StarterPlayerScripts/ServerScriptService: no package-specific restrictions found in docs; linked scripts run as normal scripts. [I]

## Q8 Recommended structure (inference)
- One package per shared module family (Packages/<Name> Folder), one per shared Service, one per shared Controller. Place-specific behavior: separate unpackaged children in the place, or configuration attributes on the package root read by script, never edit package scripts in place.
- Nested packages only for tight bundles; publish bottom-up.
- Bootstrap a new place: insert_asset (assetType Package) for each package ID from a manifest, human enables AutoUpdate, publish the place. insert_asset is pre-verified to exist; whether it yields a PackageLink is untested. [U]

## Q9 Luau parser and diagnostics
- LuauParser (vantoanvh), pure Luau ModuleScript, AST+CST, nodes have location begin/end_ line/column (0-indexed), tracks Luau 0.710, ~5-6 MB/s, license not stated, activity through Oct 2026. https://github.com/vantoanvh/LuauParser , https://devforum.roblox.com/t/luauparser-full-v0710/4482837 (Mar 7 2026). Author says luaup is faster. No `const` support confirmed. [F]
- Luaup (jackhexed), lossless Luau-in-Luau parser, no docs. https://github.com/jackhexed/luaup [search snippet, unread]
- "LuauCeption": not found.
- Diagnostics: only ScriptEditorService:RegisterScriptAnalysisCallback(name, priority, cb) / DeregisterScriptAnalysisCallback (PluginSecurity). The callback RETURNS diagnostics (range, code, message, severity, codeDescription); it adds diagnostics, it does not read Studio's own. No GetDiagnostics or ScriptAnalysisService found. Only route to real type errors is luau-lsp/luau-analyze externally (already bundled by harness). [D]

## Harness design implications
Recommendations
1. Make Packages an opt-in "studio-native sharing" mode; keep git as source of truth for the shared tree and use Packages only as the distribution to places. Do not try to replace Argon in the same release.
2. Publishing: generate a plugin Luau (via execute_luau is not enough: AssetService create/version calls require a locally loaded plugin) that calls CreateAssetVersionAsync(IsPackage=true) on a serialized tree. Alternatively Open Cloud PATCH from an .rbxm built from disk. Gate both behind a human-run spike (see below).
3. Propagation must be assumed manual: AutoUpdate on place open, or Update All, then publish each place. Harness should record package asset ID, last published version, and per-place VersionNumber (readable) in manifest.json, and report drift using PackageLink.VersionNumber/Status read-only.
4. Place-specific code: keep out of packages. Use root attributes for config. Any script edit in a copy silently disables updates; add a check that no linked script is "Changed".
5. Detecting package-link state in checks: read-only PackageLink.PackageId/VersionNumber/PermissionLevel work from execute_luau (Security None); do not write AutoUpdate/Status.
Human-only steps
- Convert to Package and choose owner (user/group) per package.
- First Publish to Package, version notes.
- Set AutoUpdate (script cannot) or use Update All; then publish each place.
- Grant each universe Use permission on the package (Dashboard, or Open Cloud permissions if the key allows).
- Create PackageLink on a copy created by script: impossible; first insertion must be via Toolbox/Studio insert.
Unverified; run a human spike first
- Does an Open Cloud or CreateAssetVersionAsync version bump PackageLink.VersionNumber and trigger AutoUpdate in another place?
- Does insert_asset(Package) produce a linked copy?
- Do Script Sync writes mark a package modified?
- In-Studio size limit, Team Create publish rights, Live Scripting interaction.
