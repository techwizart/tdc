# TDC — Typed Lisp for TouchDesigner

TDC is a compiler that turns text into **editable TouchDesigner networks**. You write a patch in TDL, a small, typed dialect of Lisp. Open the result in TouchDesigner and you can follow the wires, inspect a signal or turn a knob just as you would in a patch you built by hand.

You can use TDL for a single component in an existing `.toe` project. The `tdl` command checks your files and shows what would change. When you send the patch, a small bridge inside TouchDesigner applies the changes. The compiler and TouchDesigner can run on separate computers.

## Why Lisp for a visual tool?

Imagine building five rings that pulse in sequence. Each needs a timing envelope, two circles, a composite and controls for radius and strength. You want to change the pulse shape for all five, but still be able to adjust the third ring by hand during a show.

In the [rings example](examples/rings/src/main.tdl), the third ring takes one line of TDL.

`(ring clock 0.24 0.6 0.80 0.30 0.80)`

That reads as “use the shared clock, set the radius to 0.24, offset the pulse by 0.6 of a cycle and use this RGB color.” Open `ring3` in TouchDesigner and you'll find the CHOPs and TOPs that make it work, along with its own sliders.

**Lisp lets you give a name to a pattern you would otherwise build by hand.** A function can build a whole component, as in the [mixer](examples/mixer/src/main.tdl), where three channel strips share one design but get their gain from different sources. When you want to extend the language itself, a macro like `ring` can turn a short expression into a larger TDL expression. The compiler expands the macro before type checking, so it can still catch wiring mistakes inside the generated patch.

Change the envelope once and send the patch to update all five rings. TouchDesigner animates them directly. No Lisp interpreter needs to run every frame.

## Why keep the patch in text?

- **Review changes in Git.** See which parameters and connections changed, and keep the source and assets for each version of a show.
- **Reuse parts across projects.** Put a camera rig, an audio analyzer or a family of effects in a module and import it where you need it.
- **Work with a coding agent if you like.** An agent can edit the same files, check the patch and inspect the live output. You can review its changes before they reach TouchDesigner.

## A first patch

This patch makes a circle that grows and shrinks every two seconds. It creates three operators. An LFO CHOP drives both radius parameters on a Circle TOP, and a wire carries the image from the Circle TOP to a Null TOP named `out1`.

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

`td/lfoCHOP` chooses the operator type, `:id` gives it a stable identity across edits, and `:inputs [circle]` wires the circle into the output. The two `td-expr` expressions read the LFO while TouchDesigner runs. You can close the terminal and the circle keeps moving.

## What happens when you edit it?

Say you change the circle's color in TouchDesigner and set `:frequency` to `1.0` in the file. Run `tdl plan` to see the proposed changes, then `tdl send` to apply them. The circle now pulses twice as fast and keeps the color you chose.

TDL compares the last synchronized version, the current files and the live network. If you also changed the frequency by hand to a different value, it asks you to resolve the conflict before applying the update. **Live edits do not automatically rewrite your files.** Review the [synchronization guide](docs/USAGE.md#synchronization) before moving the project to another machine.

You can write and check patches offline. TouchDesigner is required to render them, interact with them and measure how they perform.

## Before you start

**Early preview (0.3).** Live testing has used the Linux CLI with TouchDesigner 2025.33230 on Windows over a local network. The Windows and macOS CLI builds have not been tested on those platforms. The language and project files may still change.

**Security.** The bridge has no password unless you set one, and whoever reaches its port can run code on that computer. Use it only in a
network you trust, and read [docs/BRIDGE.md](docs/BRIDGE.md) first.

## Get `tdl`

**From source.** Install [Rust](https://rustup.rs) and build the CLI from the repository.

```sh
git clone https://github.com/techwizart/tdc && cd tdc
cargo build --release --locked
```

Then put `target/release` on your `PATH`, in this shell with `export PATH="$PWD/target/release:$PATH"`.

**As a package** for Linux, Windows or macOS from the [releases](https://github.com/techwizart/tdc/releases). Unpack it, keep `schemas` beside `tdl`, and put the folder on
your `PATH`. A package can be older than this page; the README inside it describes that version. The one for macOS has an installer: `sh install.sh`, see its `INSTALL.txt`.

Try it without TouchDesigner, in the folder of the source or of the package:

```sh
tdl check examples/offline/stage.tdl
```

## Send your first network to TouchDesigner

1. **Bridge.** Copy `bridge/` to the computer with TouchDesigner, for example as `C:\tdl\bridge`. In TouchDesigner open the Textport (Alt+T) and run:

   ```python
   import sys; sys.path.insert(0, r'C:\tdl')
   from bridge import install
   install.install()
   ```

   Or drag `tdl-bridge-*.tox` from the [releases](https://github.com/techwizart/tdc/releases) into the root (`/`) of the project. Both print an address in the Textport; you need it in step 3. Firewall and password: [docs/BRIDGE.md](docs/BRIDGE.md).
2. **Catalog.** A catalog tells the compiler which operators and parameters your copy of TouchDesigner has. Choose by the build and operating system **running TouchDesigner**, even if you run `tdl` on Linux.

   | TouchDesigner build | Option for step 3 |
   |---|---|
   | Windows 2025.33550 | Default. No option needed |
   | Windows 2025.33230 | `--catalog 2025.33230-windows` |
   | macOS Apple Silicon 2025.33550 | `--catalog 2025.33550-macos-arm64` |

   For another build, run `tdl schema generate --install "/path/to/TouchDesigner"` with Python 3.9 or newer and use the catalog name it prints. This works offline. See [how to generate a catalog on another computer](docs/USAGE.md#a-new-touchdesigner-build) and [what the included catalogs cover](docs/USAGE.md#catalogs-that-come-with-tdl).

3. **Create a project.** Replace the example address with the one from the Textport. Append the catalog option from step 2 if needed.

   ```sh
   tdl new my-visuals http://192.168.1.100:9876/mcp
   cd my-visuals
   tdl doctor
   ```

   Open `tdl.toml` and check the target. The default for this example is `/project1/my_visuals`. Make sure the path is unused or change `root` before sending. The starter patch in `src/main.tdl` connects a Noise TOP to a Null TOP. To try the pulsing circle instead, replace the file's contents with the example above.

4. **Check and send.** Run the commands one at a time. Review the plan before sending.

   ```sh
   tdl check
   tdl plan
   tdl send
   tdl verify
   ```

   Open `/project1/my_visuals` in TouchDesigner and look at `out1`. You should see noise or the pulsing circle. Save the `.toe` in TouchDesigner to keep the live network and bridge.

   If you see an error, try `tdl explain E410` with the code you received. If a send stops partway through, check `tdl status` and [recovery instructions](docs/USAGE.md#synchronization) before retrying.

## Examples

| [![Threads of light around a dark ring](examples/particles/preview.jpg)](examples/particles) | [![Lines of sound run towards a sun](examples/audio-reactive/preview.jpg)](examples/audio-reactive) |
|---|---|
| [Particles](examples/particles) that you can touch, from native POPs | [Audio-reactive](examples/audio-reactive) landscape, without plugins |

| Learn how to… | Open |
|---|---|
| Drive brightness with a changing signal | [Audio visual](examples/audio-visual) |
| Add sliders to a visual | [Pulsing rings](examples/rings) |
| Reuse a component with different settings | [Mixer](examples/mixer) |
| Change a network by hand and in the program, and settle conflicts | [Sync](examples/sync) |
| Draw thousands of moving boxes with instancing | [Instances](examples/instances) |
| Build a panel you can draw on with the mouse | [Paint](examples/paint) |
| Use an existing `.tox` component | [TOX](examples/tox) |

[examples/README.md](examples/README.md) has a recommended order and says how to run them. `examples/offline` holds smaller programs for `tdl check`, `tdl sim` and `tdl cook` that need no TouchDesigner, and `examples/fragments` pieces to copy. There is also a [Neovim plugin](editors/nvim).

## Working with a coding agent

Start your agent in the project directory. `tdl new` creates `AGENTS.md` and `.agents/skills/tdl/SKILL.md` there. The agent needs file and terminal access. To judge previews, it also needs to be able to open images.

> Build a mixer for two video inputs. Give me a crossfader on the component and a single image output. Check both ends of the fade and show me the halfway point.

The same tools are available to you. Run `tdl explain` to browse the language or `tdl schema find noise` to find operators. After sending a patch, try `tdl observe out1 --cook --preview look.jpg` to capture the image. For a live check, open the output in TouchDesigner and run `tdl observe out1 --rate 5` to count updates over five seconds.

After upgrading the CLI, `tdl new .` in an existing project refreshes the bundled skill. Save any local edits to that file first.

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
