# TDL — Typed Lisp for TouchDesigner

Write a patch in a text file. Open it in TouchDesigner as **editable operators, wires and controls**. You can use TDL for one component in an existing `.toe`, keep its source in Git and continue working by hand.

| [![Blue and orange particle trails around a twisted ring](examples/particles/preview.jpg)](examples/particles/) | [![Blue ridgelines receding toward a red sun](examples/audio-reactive/preview.jpg)](examples/audio-reactive/) |
|---|---|
| **[Murmur](examples/particles/)** · Press the mouse to pull a stream of POP particles toward the cursor. | **[Ridges](examples/audio-reactive/)** · Sound draws the terrain and bass lifts the sun. Try the built-in rhythm or connect your own audio. |

[Get started](#get-started) · [All examples](examples/README.md) · [Language and CLI](docs/USAGE.md) · [What's new](CHANGELOG.md)

## Why Lisp for a visual tool?

Suppose you want five rings to pulse in sequence. Each needs its own timing, color and controls. In the [rings patch](examples/rings/src/main.tdl), one expression builds the third ring.

`(ring clock 0.24 0.6 0.80 0.30 0.80)`

The arguments specify a shared clock, radius, phase offset and RGB color. Change the pulse shape in one place to update all five rings. During a show, open `ring3` in TouchDesigner and turn down just its **Strength** slider.

**You can give a name to a pattern you'd otherwise wire by hand.** Functions build reusable components, like the three channel strips in the [mixer](examples/mixer/). Lisp macros let you extend the language itself. The author of the rings patch defined `ring` right in the file.

TDC, the compiler in this repository, expands those macros and checks the resulting network. The `tdl` command sends the changes through a small bridge inside TouchDesigner. TouchDesigner runs the patch, so you can close the terminal.

## A first patch

An LFO CHOP changes the radius of an orange dot. A Composite TOP puts it over dark blue paper. Follow the names `breath`, `dot`, `paper` and `picture` from the code to the operators in TouchDesigner.

```lisp
(module sync)

(defpatch main []
  (let [breath (td/lfoCHOP :id "breath" :frequency 0.5 :amp 0.05 :offset 0.25)
        dot (td/circleTOP :id "dot" :radiusunit "fractionaspect"
              :radiusx (channel breath 0) :radiusy (channel breath 0)
              :fillcolorr 1.0 :fillcolorg 0.4 :fillcolorb 0.1 :bgalpha 0.0
              :outputresolution "custom" :resolutionw 720 :resolutionh 720)
        paper (td/constantTOP :id "paper" :colorr 0.1 :colorg 0.1 :colorb 0.2
                :outputresolution "custom" :resolutionw 720 :resolutionh 720)
        picture (td/compositeTOP :id "picture" :inputs [dot paper] :operand "over")
        out (td/nullTOP :id "out1" :inputs [picture])]
    (outputs :image out)))
```

**What happens when you edit both versions?** Change the dot's color in TouchDesigner and the paper's color in the file. The next update keeps both edits. If you change the same color channel differently on both sides, `tdl` stops and lets you choose.

Manual edits stay local until you bring them into the source. The [synchronization walkthrough](examples/sync/) uses this exact patch to show how to review changes, resolve a conflict and write a value back to the file.

## Get started

**Early preview.** Live testing used the Linux CLI with TouchDesigner 2025.33230 on Windows over a LAN. The Windows and macOS CLI builds haven't been tested on those platforms yet.

Download a [release](https://github.com/techwizart/tdc/releases), unpack it, keep `schemas` beside `tdl` and add that folder to your `PATH`. On macOS, see `INSTALL.txt`.

<details>
<summary>Build from source with Rust</summary>

Install [Rust](https://rustup.rs), then run these commands in a Unix shell.

```sh
git clone https://github.com/techwizart/tdc
cd tdc
cargo build --release --locked
export PATH="$PWD/target/release:$PATH"
```

</details>

From the repository or package directory, try an [offline example](examples/README.md#without-touchdesigner). No running TouchDesigner is needed.

```sh
tdl check examples/offline/stage.tdl
```

## Send your first network to TouchDesigner

> **Security** — The bridge uses plain HTTP with authentication off by default. Anyone who can reach it can run code on that computer. Restrict access to trusted machines. Read the [firewall and token instructions](docs/BRIDGE.md) before connecting.

**1. Start the bridge.** Save your project. Drag the bridge `.tox` into the project root (`/`) if your release includes it, or [install the Python bridge](docs/BRIDGE.md#1-once-on-windows). Copy the address printed in the Textport (Alt+T).

**2. Create a project.** Replace the address below with yours. Choose the catalog for the machine running TouchDesigner, even if you run the CLI elsewhere.

| TouchDesigner build | Option for `tdl new` |
|---|---|
| Windows 2025.33230 | `--catalog 2025.33230-windows` |
| Windows 2025.33550 | Omit the option |
| Apple Silicon 2025.33550 | `--catalog 2025.33550-macos-arm64` |
| Another build | [Generate a catalog from your installation](docs/USAGE.md#a-new-touchdesigner-build) |

```sh
tdl new my-visuals http://192.168.1.100:9876/mcp --catalog 2025.33230-windows
cd my-visuals
tdl doctor
```

**3. Send the patch.** Replace `src/main.tdl` with the [dot example](#a-first-patch). Check that the target in `tdl.toml` is unused. Review the plan before sending.

```sh
tdl check
tdl plan
tdl send
tdl verify
```

Open `/project1/my_visuals/out1`. The dot should pulse once every two seconds. Change `:colorb` on `paper` from `0.2` to `0.4` and run `tdl plan`. You should see one parameter change. Run `tdl send` to apply it.

## Where to go next

- **Explore a patch.** The [example guide](examples/README.md) walks through ten projects, from a single signal to instancing, particle systems and interactive panels.
- **Inspect the output.** Run `tdl observe out1 --cook --preview look.jpg`. With the viewer open, `tdl observe out1 --rate 5` measures how often the operator cooks.
- **Learn the language.** Try `tdl explain`, `tdl schema find blur` or the [REPL](docs/USAGE.md#repl).
- **Organize an existing network.** Preview a new [layout](docs/USAGE.md#arrange-any-network) with `tdl arrange /project1/thing -r`. This also works for networks built by hand.

## Working with a coding agent

`tdl new` includes project instructions for coding agents. Start one in the project directory with terminal and file access. To judge renders, it also needs to open images. Try a brief like this one.

> Build a two-input video mixer with a crossfader on the component. Show me the plan before sending it. Then check both ends of the fade and show me the halfway point.

## Reference

[User guide](docs/USAGE.md) · [Bridge troubleshooting](docs/BRIDGE.md#6-troubleshooting) · [Neovim](editors/nvim) · [Architecture](docs/ARCHITECTURE.md) · [Cook model](docs/COOK.md) · [Optimizer](docs/OPTIMIZER.md) · [Verification](docs/VERIFICATION.md)

When upgrading, read the [changelog](CHANGELOG.md), update the bridge and refresh the [lock file](docs/USAGE.md#the-lock-file) with `tdl lock`. Run `tdl new .` to refresh the project's agent instructions after saving any local changes to the bundled skill.

<details>
<summary>Developer checks</summary>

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

[Traceability](docs/TRACEABILITY.md) · [Acceptance tests](docs/ACCEPTANCE.md)

</details>

## License

[MIT](LICENSE). The TDXN schema from Embody has its own MIT license in `schemas/tdxn/`.

The catalogs contain operator metadata extracted from TouchDesigner. The offline cook model includes short excerpts from its help. TouchDesigner and its documentation belong to Derivative Inc. TouchDesigner is a trademark of Derivative Inc. This project is independent of Derivative.
