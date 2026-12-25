# Characters

Use these controls on the owning client and check [what other clients see](replication.md#characters).

## Movement

- Call `Humanoid:Move` in `PreSimulation` (BC9). Default controls overwrite calls made in `Heartbeat`. (Studio 0.751, 2026-12)
- Let one system set facing each frame. Two writes from different systems slow walking to a crawl. (Studio 0.751, 2026-12)
- Set `WalkSpeed` each `PreSimulation` without a separate velocity system. The body gains about 4.12 studs/s per step and holds steady speeds within 0.5%, even on slopes and in the air. (Studio 0.751, 2026-12)
- To strafe along walls at full speed, `Blockcast` the body with its size reduced by 0.1 studs along the travel axis. This costs about 4 µs per step. With only a knee ray, the body sticks at about 5 studs/s. (Studio 0.751, 2026-12)
- Turn off `AutoRotate` and align the root with aim after each render step's aim update. Facing stays within 2° of aim, though travel can trail a fast turn by up to 18°. (Studio 0.751, 2026-12)
- For gravity `g` on one character, apply a world-space `VectorForce` with upward component `mass × (196.2 − g)`. A fall speed cap set in `PreSimulation` overshoots by one step of gravity. (Studio 0.751, 2026-12)

## Animation

- When each client animates other characters, play the owner's tracks on a separate `Animator`. Stopping them on arrival fails in some sessions. (Studio 0.751, 2026-12)
- Drive walk cycles with a stride clock based on distance traveled. A seek or weight change in `PreRender` shows on the next drawn frame. A seek as weight rises from zero shows at once. (Studio 0.751, 2026-12)
- Tracks blend per joint. A higher-priority track at full weight covers every joint it keys. The default wave and point clips key the legs. (Studio 0.751, 2026-12)
- To take over character animation, replace the default `Animate` with an empty `LocalScript` named `Animate`. Disabling it leaves its loops playing. (Studio 0.751, 2026-12)

## IK

- Use IK only for still feet. It cannot hold a plant as the body walks past. A leg of length `L` reaches `sqrt(L² − (L − s)²)` horizontally when the hips drop by `s`. (Studio 0.751, 2026-12)

## Rigs

- Clone the whole character on the client to keep clothing. Arms cloned alone lose their sleeves. A full clone takes 2–4 ms and `CreateHumanoidModelFromDescriptionAsync` takes about 0.26 s. (Studio 0.751, 2026-12)
- Replace the character sound script. Disabling it leaves `Running` playing, and enabling it again doubles the sounds. (Studio 0.751, 2026-12)
