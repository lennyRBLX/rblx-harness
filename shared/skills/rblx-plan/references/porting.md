# Porting a reference design

- List each system the reference feature relies on. Check each against the project's gameplay loop, its [out-of-scope systems](../../../CORE.md#roblox-work) and its existing services. Drop rules whose system the project lacks, and ask before proposing to add one.
- Carry over behavior only, into this game's owners. Use what the engine already replicates before adding a network path. Ask before keeping the source game's player options.
- <a name="units"></a>Convert lengths at 3.5 studs = 1 m. Link here instead of restating it.
- When a system is ruled out, remove its rules, parameters and requests to other systems. Keep shared reads that still serve other rules. Report a search that shows no leftovers.
- Before porting a formula or algorithm, keep a parity table: each reference term, its code location and a verdict of same, partly or differs. Check the key rows against source. Write candidates only for terms marked partly or differs.
- Tag each claim derived, guess, unknown or relayed. A relayed claim names who said it and when, and ranks below measured and documented evidence. Without sources, say before the content how far the answer can be trusted.
- When a reference term has several readings, list them and mark the chosen one as this design's rule. Settle it with recordings or the user.
- Before asking the user a design question, check their earlier answers, the source and the approved designs. Ask only what those leave open and a player would notice, and put it as a gameplay moment.
