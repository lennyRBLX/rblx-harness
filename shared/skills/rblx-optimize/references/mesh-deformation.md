# Mesh deformation and rigid movement

## Choose the movement path

- Deform a surface of fixed topology with a skinned mesh, and write only `Bone.Transform` each frame (OPT18). `Position`, `WorldPosition`, `CFrame` and `WorldCFrame` cost two to three times as much, replicate and move the rest pose. The script moves the bones and the GPU moves the vertices, while `EditableMesh` moves every vertex in script and uploads the mesh again. One 4,096-vertex surface costs about 0.05 ms a frame with bones and 1.0 to 1.3 ms with `EditableMesh`.
- Make the pieces of one visual object bones of one skinned mesh. A bone write is about five times cheaper than a part move. Budget about 0.3 ms a frame per 1,000 bones, before the pose math. Use the fewest bones that meet the visual tolerance. Tile large surfaces, animate the tiles near the camera and freeze the rest.
- Use `EditableMesh` when the topology changes, when a small mesh is edited now and then, or when four bones per vertex cannot express the shape. When per-frame edits cannot be avoided, touch only the changed vertices, update at 20 Hz and skip meshes that are off screen or far away. Keep the mesh fixed-size when only its vertices move. A mesh holds at most 60,000 vertices and 20,000 triangles. Apply local edits on each peer that needs the result. Follow the writer's [asset rules](../../rblx-writer/references/runtime.md).
- Move a welded assembly at its root when behavior allows. Use `Model:PivotTo` for rigid placement of an intact rig when its model pivot meets the movement requirements. Use one `WorldRoot:BulkMoveTo` for many independent `BasePart`s with poses ready together (OPT18). Reuse the two arrays with matching part and CFrame indices. Keep individual moves when the behavior depends on their pivots, ordering or intermediate state.
- Use `FireCFrameChanged` by default. Use `FireAllEvents` only when something listens for `Position` or `Orientation`.

## Preserve the pose and geometry contracts

- `Bone.Transform` is an offset in the bone's rest space and stays local to each peer. Share the visual inputs and clock across clients. With no Animator on the bones, write in `PreRender` or `Heartbeat`. Under an Animator, write in `PreSimulation`, and verify on the rig.
- Collect bones and their rest positions once, outside the frame loop (OPT19).
- Read the animated pose from `TransformedWorldCFrame`, because `WorldCFrame` ignores `Transform`. For gameplay queries such as buoyancy, call the height function the animation uses instead of reading bones.
- Use `Motor6D.Transform` for procedural joint animation that offsets a rest pose. Keep `C0` and `C1` for changes to the joint's attachment frames. On a character, only `Transform` writes from `BindToSimulation` appear on screen. Budget up to about 0.1 ms a frame to pose two limbs in Luau. (Studio 0.751, 2026-12)
- Always tilt a wave's bones with its slope, in the same `Bone.Transform` write. A bone that only moves up and down shades flat, and the tilt is close to free. Use the normal proportional to `(-dh/dx, 1, -dh/dz)` and convert the axes and offset to rest space before building the pose with `CFrame.fromMatrix`. Cut bones and tiles before the wave math. Reusing row and column terms saves 5 to 10 percent and needs separable waves on a grid aligned with the world axes. Validate lighting, seams and deformation error in a rendered scene.
- For generated skinning, set a vertex's bone IDs before the matching weights, with at most four bones per vertex. The MeshPart comes back with no Bone instances, and skinning starts once Bones with matching names sit under it. Match the bind transforms and verify rotation as well as translation. A skinned mesh imported from a modelling tool needs no published-game permission.
- Collision does not follow vertex edits. Refresh it with `AssetService:CreateMeshPartAsync` and `MeshPart:ApplyMesh` after the edits are done, never per frame.

Use the actual part, bone and vertex counts in [benchmarks](measurement.md#benchmarks).

Sources: [Bone](https://create.roblox.com/docs/reference/engine/classes/Bone), [EditableMesh](https://create.roblox.com/docs/reference/engine/classes/EditableMesh), [BulkMoveTo](https://create.roblox.com/docs/reference/engine/classes/WorldRoot#BulkMoveTo).
