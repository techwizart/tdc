# Live conformance runbook (opt-in, not executed)

**The usual way is the bridge of this repository:** setup in [BRIDGE.md](BRIDGE.md), then `scripts/windows-conformance.py`, which covers
sections 3 and 4 below (F28 is its steps 2 and 3) and writes a JSON report. Sections 1 and 5 stay manual. The text below was written
for a server of another project (Embody) and still applies to that case.

Nothing in this file has been run. It describes how a person can later check the assumptions of Stage A against
TouchDesigner 2025.33550 on Windows. Record every observation; do not edit fixtures to match it.

## Safety

- Use a new project file and an empty COMP `/project1/tdl_sandbox`. Keep other writers away.
- Keep `mutations = false`. `tdl` sends no writes through the `embody` profile: that profile only reads, because its
  reviewed revision confirms neither conditional writes nor stable object identity (E702).
- Connect through a loopback address or an SSH tunnel. Put a token in an environment variable, not in a file.
- Never use `clear_first=true`, a repeated full import, or a pulse.

## 1. Record the environment

Windows and GPU driver versions, TD build, server name and revision, the full `tools/list` reply with input schemas.
The default catalog, `2025.33550-windows`, was extracted from the installation files without running TouchDesigner. A declared class
may still be missing at run time because of a license, driver or device. Check that the three stage classes and their two fields
exist; a difference stops the procedure.

## 2. Read only

```toml
[target.live]
root = "/project1/tdl_sandbox"
[target.live.host]
profile = "embody"
url = "http://127.0.0.1:PORT/mcp"
```

`tdl --target live snapshot --out empty.json` must succeed or give an exact unsupported result. Compare cook counts
and flags before and after with viewers off. A changed cook count means that snapshots are not passive.

## 3. F28: 0.5, then 0.75

1. `tdl --target live plan examples/stage.tdl --against empty.json --embody`. Compare `embody_calls_preview`
   with `tests/fixtures/create.mcp.json`. The import call must contain `"clear_first": false`.
2. A person sends that call with the server's own client. Expect exactly three operators and two wires.
3. Cook `result1` and read its first channel. Expect 0.5 within 1e-6. Record the operator IDs.
4. Change `:gain 2.0` to `:gain 3.0`, plan against a fresh read. Expect one operation on `main/scale1.gain`.
5. Send the reviewed `set_parameter` call. Read again. Expect 0.75, the same operator IDs and an empty plan.

If any value differs, F28 fails and the profile stays unconfirmed. Offline arithmetic does not replace this step.

## 4. Safety cases, each on a fresh copy

| Action | Required observation |
|---|---|
| Replace `scale1` by another operator of the same name | The server or adapter must expose a different identity; otherwise unattended writes stay blocked |
| Put an expression on `gain` | Reported as a manual change of mode |
| Cut the connection after a write | Status or read-back decides; without evidence the outcome stays unknown |
| Fail in the middle of a batch | Record what remains and how it can be restored |
| Rename, copy, save, reopen | Record which identity marks survive |

## 5. Contracts that Stage A leaves unconfirmed

- `lagCHOP`: compare with `tests/fixtures/lag.json`, including the first cook, the unit menu, pauses and a skipped frame.
- `feedbackTOP`: impulse response, first frame, reset, change of resolution.
- CHOP export and Bind: create, change, remove the source, restore all four parameter modes.
- `glslTOP` and `scriptCHOP`: successful compile, failed compile, and whether the last good output survives.
- Name of the first `constantCHOP` block and every menu that the catalog lists without items.

## 6. Before unattended writes can be enabled

The host has to provide, in one step on the TouchDesigner thread: a check of session, object identity, owner and old value, the write,
and a durable receipt per request ID. The bridge implements this contract; the profile is `touchdesigner`. What a live run has to
confirm first, because the stand-in only assumes it:

- `OP.id` changes when an operator is deleted and created again, and stays when it is renamed;
- the tag and the storage entry survive saving, opening and copying as described in ARCHITECTURE.md;
- `Par.mode`, `Par.val`, `Par.expr` and `Par.bindExpr` can be read without evaluation, and reading does not cook;
- `td.run(..., wallTime=True)` and the frame callback both reach the bridge while the timeline is paused;
- `setInputs` and connectors keep gaps in input slots, and new operators get exactly the requested name.

For another server write a separate profile file after its `tools/list` has been recorded, and run section 4 through it.
