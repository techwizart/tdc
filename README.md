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

**Status: early preview (0.3).** Tested live with one setup only: `tdl` on Linux, TouchDesigner 2025.33230 on Windows, both in one
home network. The largest network so far has 827 operators. `tdl.exe` builds but has not been tried on Windows. The macOS programs are built on Linux and have not been tried on a Mac.
Expect changes in the language and the files.

**Security.** The bridge has no password unless you set one, and whoever reaches its port can run code on that computer. Use it only in a
network you trust, and read [docs/BRIDGE.md](docs/BRIDGE.md) first.

## Get `tdl`

**From the source** (needs [Rust](https://rustup.rs)). This page describes this state:

```sh
git clone https://github.com/techwizart/tdc && cd tdc
cargo build --release --locked
```

Then put `target/release` on your `PATH`, in this shell with `export PATH="$PWD/target/release:$PATH"`.

**As a package** for Linux, Windows or macOS from the [releases](https://github.com/techwizart/tdc/releases). Unpack it, keep `schemas` beside `tdl`, and put the folder on
your `PATH`. A package can be older than this page; the README inside it describes that version. The one for macOS has an installer: `sh install.sh`, see its `INSTALL.txt`.

Try it without TouchDesigner, in the folder of the source or of the package:

```sh
tdl check examples/stage.tdl
```

## Use it with TouchDesigner

1. **Bridge.** Copy `bridge/` to the computer with TouchDesigner, for example as `C:\tdl\bridge`. In TouchDesigner open the Textport (Alt+T) and run:

   ```python
   import sys; sys.path.insert(0, r'C:\tdl')
   from bridge import install
   install.install()
   ```

   Or drag `tdl-bridge-*.tox` from the [releases](https://github.com/techwizart/tdc/releases) into the root (`/`) of the project. Both print an address in the Textport; you need it in step 3. Firewall and password: [docs/BRIDGE.md](docs/BRIDGE.md).
2. **Catalog.** `tdl` must know the operators of your TouchDesigner build. Builds 2025.33550 and, for Windows, 2025.33230 are included. For 2025.33230 add
   `--catalog 2025.33230-windows` in step 3 and leave out the next command; [docs/USAGE.md](docs/USAGE.md#catalogs-that-come-with-tdl) says where its facts come from. For another build `tdl` reads the files of your own
   installation. TouchDesigner does not have to run, and the only thing needed beside `tdl` is Python 3.9 or newer, for this one command. If TouchDesigner is on
   another computer, copy its folders `bin/lib/tdi`, `Config` and the one with the offline help (`https.docs.derivative.ca`) first:

   ```sh
   tdl schema generate --install "/path/to/TouchDesigner"
   ```

   It says when the files do not tell the build or the platform, and prints the name of the catalog, such as `2099.10002-windows`. Add that name in step 3:
   `tdl new ... --catalog 2099.10002-windows`. For a build that nobody reviewed the result is more careful: `tdl check` names what it only assumes, and refuses or
   simplifies nothing because of it. Updating a project to a newer TouchDesigner: [docs/USAGE.md](docs/USAGE.md#a-new-touchdesigner-build).

3. **Project.** Give the address that the bridge printed:

   ```sh
   tdl new my-visuals http://192.168.1.100:9876/mcp
   cd my-visuals
   tdl doctor
   ```

4. **Send.** Edit `src/main.tdl`, then:

   ```sh
   tdl send --dry-run   # what would change
   tdl send
   tdl verify           # errors, warnings, what moves and what stands still
   ```

[examples/rings](examples/rings) shows five pulsing rings with sliders, [examples/mixer](examples/mixer) one component used several times with settings of its own, [examples/instances](examples/instances) thousands of moving boxes drawn by hardware instancing,
[examples/paint](examples/paint) a panel to draw on with the mouse. [examples/tox](examples/tox) uses a component from a `.tox` file. The single files `examples/*.tdl` are for `tdl check`, `sim` and `cook`; some have inputs that you connect in TouchDesigner. [editors/nvim](editors/nvim) has a plugin for Neovim.

## Let an agent write it

`tdl new` also puts instructions for coding agents into the project: `AGENTS.md` and a skill, `.agents/skills/tdl/SKILL.md`. Details of the language and of operators it looks up with `tdl explain` and `tdl schema`. Start your agent in the project
directory and say what you want, for example "make a control panel that mixes two videos, with a crossfader". The agent looks up operators, writes
the program, sends it, looks at the result and repairs it. All it needs are the `tdl` command and files; it runs no scripts, so this does not depend on the
operating system. To judge an image it must be able to open image files.

`tdl new .` in a project brings the skill up to date after an update of `tdl`.

## Documents

- [docs/USAGE.md](docs/USAGE.md): all commands, the language, controls, shaders, changes made by hand
- [docs/BRIDGE.md](docs/BRIDGE.md): connection to TouchDesigner, firewall, password, repair
- [CHANGELOG.md](CHANGELOG.md): what is new, and what to do after an update

## For developers

`crates/` compiler workspace (`tdc-*`), `schemas/` operator catalog and contracts, `stdlib/` tdl library, `examples/`, `tests/`,
`docs/`, `bridge/` the TouchDesigner side, `agents/` the instructions for coding agents that `tdl new` puts into a project. The command and the source files keep the name `tdl`.

| File | Content |
|---|---|
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Pipeline, modules, design decisions, limits |
| [docs/COOK.md](docs/COOK.md) | Offline prediction of when operators cook |
| [docs/OPTIMIZER.md](docs/OPTIMIZER.md) | Levels, rules, guarantees, reports and limits |
| [docs/VERIFICATION.md](docs/VERIFICATION.md) | Kani and Verus: statements, bounds, trusted base, exclusions |
| [docs/TRACEABILITY.md](docs/TRACEABILITY.md), [docs/ACCEPTANCE.md](docs/ACCEPTANCE.md) | Each requirement with its code and tests; the 40 acceptance entries |

The checks need bash; the bridge tests also need Python 3.11:

```sh
cargo test -p tdc-schema                                      # one crate alone
cargo test --test suite sync::                                # one file of tests/, or any part of the name of a test
scripts/test.sh sync:: test_cli                               # the same, also for modules of tests/bridge/
scripts/test.sh                                               # everything but the lines below: format, Clippy, Rust, the bridge in a stand-in for TouchDesigner
scripts/e2e.sh                                                # a full round against a simulated TouchDesigner
scripts/check-tdxn.sh                                         # independent TDXN schema check (Python)
cargo test --release --test suite -- --ignored histories:: review::   # extended histories of merges and of the protocol
scripts/bootstrap-verifiers.sh && scripts/verify-all.sh       # Kani, Verus, negative controls
```

## License

MIT, see [LICENSE](LICENSE). `schemas/tdxn/` comes from Embody and is MIT too, with its license beside it.

The catalogs `schemas/td-*.json` are generated from an installed TouchDesigner: names, types, labels and menu values. `schemas/td-*.help.json` holds the
first sentences of its descriptions of operators, parameters and menu items; `tdl` works without these files. `schemas/td-*.learned.json` holds what a running TouchDesigner answered about its operators: names, labels, menu values,
defaults, limits and numbers of inputs. Such a catalog contains these answers already; `schemas/td-*.declared.json` is the same without them. `schemas/cook/offline.json` also holds short quotes from its help, each with the name of the page. TouchDesigner and its help belong to Derivative Inc.; no original
files of it are part of this repository.

TouchDesigner is a trademark of Derivative Inc. This project is not affiliated with Derivative.
