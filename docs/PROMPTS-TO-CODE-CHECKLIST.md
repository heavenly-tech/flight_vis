# Prompts → code checklist

Reusable method for turning agent instruction prose into reliable enforcement.

## 1. Inventory

List every unstructured agent-facing file (`AGENTS.md`, `CLAUDE.md`, `.agents/**`, `.cursor/rules/**`, `.cursor/skills/**`, architecture/spec docs, README agent sections). Record byte size per file and totals **before** and **after**.

## 2. Classify each claim

For each sentence or bullet:

| Class | Action |
| --- | --- |
| **(a) Restates** code, types, scripts, or an existing check | Delete |
| **(b) Mechanically enforceable** | Convert to types, typed APIs, lints, check scripts, or tests; error messages must name the replacement |
| **(c) Irreducible judgment** | Keep as a short survivor in an always-on or skill file |

Never delete an operational, runtime, or security rule unless real enforcing code exists and passes. Keep runtime behavior unchanged.

## 3. Convert (b)

1. Prefer existing tests/constants over new prose.
2. Add a fail-closed check whose message points at the lock (file + symbol).
3. Wire the check into the canonical lint entrypoint (`just lint` / CI policy step).
4. **Verify:** mutate a real violation → check fails; restore → check passes.
5. Delete the replaced prose completely.

## 4. Shrink always-on files

Root guides (`AGENTS.md`) should only: orient, point at skills, state push/merge policy, and link the enforcement map. No duplicated tables of env vars, body limits, or Dockerfile facts.

## 5. Blinded ablation (when possible)

1. Pick 1–2 representative tasks with an **objective** rubric and probe commands.
2. Pre-register the prune rule before measuring.
3. Run isolated replicates if the environment allows; **do not invent scores**.
4. If replicates are unavailable, leave the plan in `docs/ARCHITECTURE.md` (or this checklist) and ship without scores.

## flight_vis anchors

See `docs/ARCHITECTURE.md` for the live enforcement map and the pre-registered ablation tasks A/B.
