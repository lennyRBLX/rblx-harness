# Replication

What moves between the server and each client, by container.

## Direction

- Server changes in a replicated container reach every client.
- Client changes do not reach the server, except physics on assemblies the client owns and Input Action System data. Other client-to-server data travels through remotes.
- Replicated containers: Workspace, Lighting, ReplicatedFirst, ReplicatedStorage, StarterPlayer and the Player objects in Players.
- ServerScriptService and ServerStorage never replicate. Scripts in ServerStorage do not run. A remote argument that is a ServerStorage instance arrives as nil.
- Client-created instances stay on that client. A client-created part passed to the server arrives as nil. Instance stitching inside `BindToSimulation` is the one exception to server authority.

## Order

- Changes of the same kind arrive in order.
- Different paths share no order. A property change and a remote sent after it can arrive in either order, and so can messages on different remotes.

## Workspace

- A server-created instance reaches clients once it sits under a replicated ancestor.
- Server changes to properties, attributes and tags reach clients.
- Server Script source never reaches clients. LocalScripts and client-context Scripts run on the client.
- With StreamingEnabled, only Workspace descendants stream, starting near the client. A distant subject streams in within 10 s of the server setting a focus. Streaming out parents an instance to nil without destroying it. A returning `Atomic` model keeps local `Transform` writes but loses local `Anchored`, `Transparency`, `CanCollide` and `Part0` writes. (Studio 0.750 and 0.751, 2026-12)
- Client-created instances do not stream out unless they sit under a server-created parent.
- Each client has its own camera; `Workspace.CurrentCamera` is local. Instances the server puts under its `Workspace.Camera` do not replicate, and parts there still simulate on the server.

## Physics

- Parts simulate only in Workspace. Joints and assemblies act only inside Workspace or another WorldModel. A WorldModel in a ViewportFrame holds posed, queryable parts that do not simulate.
- The server owns every BasePart by default and always owns anchored parts. Unanchored parts near a character often pass to that client.
- A client's `CFrame` write to a server-anchored part holds, on that client only (Studio 0.751, 2026-12). Its other physics writes to a server-owned assembly may have no effect. `SetNetworkOwner` is a server call.
- Use `PivotTo` on the server to move a client-owned body. The move reaches the owner in about 30 ms. Server velocity writes have no effect on that body. (Studio 0.751, 2026-12)
- A still player holds their place on a moving server-owned part and slips about 0.2 studs as it starts or stops. Players do not weigh down server-owned springs, so add the player's weight in script. (Studio 0.750 and 0.751, 2026-12)
- Under streaming, a client simulates only streamed-in areas.

## Characters

- A character is a Model in Workspace holding a Humanoid, body parts and any Tools, and follows the Workspace rules.
- Each client simulates its own character and sends its position and velocity to the server.
- Ownership covers physics only. The owner's attributes, properties and new instances stay local, but everyone sees the motion caused by the owner's `Humanoid` writes. Validate motion instead of property values. (Studio 0.751, 2026-12)
- In Studio, other clients draw characters 220–290 ms behind the owner. The server trails by 180–245 ms. Drive remote animation from server stance attributes, which arrive about 250 ms before the body changes. Use the smooth, delayed copy of the owner's `AssemblyLinearVelocity` for sway. (Studio 0.751, 2026-12)
- `Humanoid` state travels from the owner through the server. Other clients miss some states, especially `Jumping`. Upward speed at takeoff is about 0.001 studs/s on a walk-off and 52 studs/s on a jump. Detect jumps from a rise above 0.5 studs instead of `StateChanged`. Health replicates to all clients. `Humanoid:SetStateEnabled` does not replicate. (Studio 0.751, 2026-12)
- Tools copy from StarterPack into the Backpack on spawn. `Tool.Activated` fires only on the client.
- Streaming centers on the character's `PrimaryPart` unless `Player.ReplicationFocus` is set.

## Lighting

- Server changes reach clients. Client changes stay on that client.
- `LightingChanged` does not fire for GlobalShadows or fog changes.

## ReplicatedFirst and ReplicatedStorage

- ReplicatedFirst reaches each client before anything else and does not stream. Launch order: ReplicatedFirst loads, its client scripts run, the rest of the game loads, then `Loaded` fires.
- ReplicatedStorage reaches each client in full on join, before scripts run, and does not stream.
- Client changes in either stay local, and the server can overwrite them.
- LocalScripts do not run in ReplicatedStorage. ModuleScripts run when required.

## StarterPlayer

- StarterPack copies to `Player.Backpack`, and StarterGear to the Backpack, on each spawn.
- StarterGui copies to `Player.PlayerGui`. PlayerGui clears on respawn and refills from StarterGui unless `ResetPlayerGuiOnSpawn` is false. A ScreenGui with `ResetOnSpawn` false is placed once and stays through respawn.
- StarterPlayerScripts copies to `Player.PlayerScripts` once on join and stays through respawn. The server cannot see PlayerScripts.
- StarterCharacterScripts copies into the character on each spawn and goes with the old character.
- Client start order: PlayerScripts LocalScripts, then the character spawns, then StarterCharacterScripts LocalScripts.
- A plain Script in a starter container runs once in each copy.
- With `CharacterAutoLoads` off, StarterGui waits for `LoadCharacterAsync`.

## Players

- The server creates one Player per client and fills it from the client containers. `Players.LocalPlayer` is nil on the server.
- Team replicates to all clients.
- A `leaderstats` Folder under the Player, named in lowercase, shows its server values to clients.
- Server changes to Player attributes reach clients.
- The server can read Backpack and PlayerGui, not PlayerScripts.
- An instance the server puts under a player's PlayerGui reaches only that player. Changes that player makes stay with them.
