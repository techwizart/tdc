# tdl: Typed Lisp for TouchDesigner

Write a TouchDesigner network as a short text program. `tdl` checks it, compares it with the network in your running TouchDesigner and
sends only the difference. What you change by hand in TouchDesigner stays; if both sides changed the same thing, `tdl` asks.

```lisp
(module demo)

(defpatch main []
  (let [; Picture. A slowly changing circle.
        beat (td/lfoCHOP :id "beat" :wavetype "sin" :frequency 0.5)
        circle (td/circleTOP :id "circle" :radiusunit "fraction"
                 :radiusx (td-expr F32 :reads {:b (ref beat)} :body (+ 0.3 (* 0.1 (channel :b 0))))
                 :radiusy (td-expr F32 :reads {:b (ref beat)} :body (+ 0.3 (* 0.1 (channel :b 0)))))
        out (td/nullTOP :id "out1" :inputs [circle])]
    (outputs :image out)))
```

**Status: early preview (0.1).** Tested live with one setup only: `tdl` on Linux, TouchDesigner 2025.33230 on Windows, both in one
home network. The largest network so far has 319 operators. `tdl.exe` builds but has not been tried on Windows. macOS has not been tried.
Expect changes in the language and the files.

**Security.** The bridge has no password unless you set one, and whoever reaches its port can run code on that computer. Use it only in a
network you trust, and read [docs/BRIDGE.md](docs/BRIDGE.md) first.

## Try it without TouchDesigner

Needs [Rust](https://rustup.rs).

```sh
cargo build --release --locked
export PATH="$PWD/target/release:$PATH"
tdl check examples/stage.tdl
tdl plan examples/stage.tdl --against tests/fixtures/stage_after.json
scripts/e2e.sh      # a full round against a simulated TouchDesigner
```

## Use it with TouchDesigner

1. **Bridge.** Copy `bridge/` to the Windows machine as `C:\tdl\bridge`. In TouchDesigner open the Textport (Alt+T) and run:

   ```python
   import sys; sys.path.insert(0, r'C:\tdl')
   from bridge import install
   install.install()
   ```

   It prints an address. Firewall and password: [docs/BRIDGE.md](docs/BRIDGE.md).
2. **Catalog.** `tdl` must know the operators of your TouchDesigner build. Make the catalog from your own installation (needs Python 3.12
   and `lxml`); if TouchDesigner is on another machine, copy its folders `bin/lib/tdi`, `Config` and the offline help first:

   ```sh
   tools/schema/from_install.py "/path/to/TouchDesigner" --build 2025.33230
   ```

3. **Project.** Give the address that the bridge printed:

   ```sh
   scripts/new-project.sh ~/my-visuals http://192.168.1.100:9876/mcp
   cd ~/my-visuals && tdl doctor
   ```

4. **Send.** Edit `src/main.tdl`, look at the plan, then apply exactly this plan (needs `jq`):

   ```sh
   tdl plan --out change.json
   tdl apply change.json --expect-revision "$(jq -r .plan.base_revision change.json)" --expect-plan "$(jq -r .plan_hash change.json)"
   tdl layout
   ```

[examples/rings](examples/rings) shows five pulsing rings. Every ring has sliders in TouchDesigner; how to make them: "Controls" in
[docs/USAGE.md](docs/USAGE.md). [editors/nvim](editors/nvim) has a plugin for Neovim, and
[skills/tdl](skills/tdl/SKILL.md) teaches coding agents the language.

## Layout

`crates/` compiler workspace (`tdc-*`), `schemas/` operator catalog and contracts, `stdlib/` tdl library, `examples/`, `tests/`,
`docs/`, `bridge/` the TouchDesigner side, `skills/tdl` instructions for coding agents. The command and the source files keep the name `tdl`.

## Documents

| File | Content |
|---|---|
| [docs/USAGE.md](docs/USAGE.md) | Commands, project files, language reference, synchronization, REPL |
| [docs/BRIDGE.md](docs/BRIDGE.md) | Connecting to TouchDesigner in the home network: setup, daily commands, repair, limits |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Pipeline, modules, design decisions, limits |
| [docs/COOK.md](docs/COOK.md) | Offline prediction of when operators cook: rule, evidence, coverage, limits |
| [docs/OPTIMIZER.md](docs/OPTIMIZER.md) | Levels, rules, guarantees, reports and limits |
| [docs/TRACEABILITY.md](docs/TRACEABILITY.md) | Each Stage A requirement with its code, evidence and what still needs a host |
| [docs/ACCEPTANCE.md](docs/ACCEPTANCE.md) | The 40 acceptance entries |
| [docs/VERIFICATION.md](docs/VERIFICATION.md) | Kani and Verus: statements, bounds, trusted base, exclusions |
| [docs/WINDOWS_RUNBOOK.md](docs/WINDOWS_RUNBOOK.md) | Opt-in live conformance procedure, including F28 |
| [docs/PROGRESS.md](docs/PROGRESS.md) | Journal and exact commands for resuming work |

## Checks

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo test --locked --release --test histories -- --ignored   # extended merge histories
cargo test --locked --release --test review -- --ignored      # extended protocol histories
scripts/check-tdxn.sh                                         # independent TDXN schema check (Python)
scripts/e2e.sh
scripts/bootstrap-verifiers.sh && scripts/verify-all.sh       # Kani, Verus, negative controls
```

## License

MIT, see [LICENSE](LICENSE). `schemas/tdxn/` comes from Embody and is MIT too, with its license beside it.

The catalogs `schemas/td-*.json` are generated from an installed TouchDesigner: names, types and menu values. `schemas/cook/offline.json`
also holds short quotes from its help, each with the name of the page. TouchDesigner and its help belong to Derivative Inc.; no original
files of it are part of this repository.

TouchDesigner is a trademark of Derivative Inc. This project is not affiliated with Derivative.
