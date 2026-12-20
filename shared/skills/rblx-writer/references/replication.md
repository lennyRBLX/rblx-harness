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
- With StreamingEnabled, clients first receive the part of Workspace near them. Only Workspace descendants stream. A streamed-out instance is parented to nil, not destroyed.
- Client-created instances do not stream out unless they sit under a server-created parent.
- Each client has its own camera; `Workspace.CurrentCamera` is local. Instances the server puts under its `Workspace.Camera` do not replicate, and parts there still simulate on the server.

## Physics

- Parts simulate only in Workspace. Joints and assemblies act only inside Workspace or another WorldModel. A WorldModel in a ViewportFrame holds posed, queryable parts that do not simulate.
- The server owns every BasePart by default and always owns anchored parts. Unanchored parts near a character often pass to that client.
- A client's physics write to a server-owned assembly may have no effect. `SetNetworkOwner` is a server call.
- Under streaming, a client simulates only streamed-in areas.

## Characters

- A character is a Model in Workspace holding a Humanoid, body parts and any Tools, and follows the Workspace rules.
- Each client simulates its own character and sends its position and velocity to the server.
- Owning the character covers physics only. Attributes, properties and new instances a client sets on its character stay on that client.
- Humanoid state goes from the owning client to the server, then to other clients. Health replicates to all clients. `Humanoid:SetStateEnabled` does not replicate.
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
