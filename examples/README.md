# Examples

Small programs to learn TDL from and to take parts from. Each project has a README that says how to run it, what you should see and what to try.

| ![Threads of light around a dark ring](particles/preview.jpg) | ![Lines of sound run towards a sun](audio-reactive/preview.jpg) |
|---|---|
| [Particles](particles/) | [Audio-reactive](audio-reactive/) |

## A way through

| | Project | You learn |
|---|---|---|
| 1 | [touchdesigner](touchdesigner/) | Three operators: whether your connection works |
| 2 | [audio-visual](audio-visual/) | A signal drives a picture |
| 3 | [rings](rings/) | Name a pattern with a macro, and put sliders on every copy |
| 4 | [mixer](mixer/) | One component, three settings: `defn`, `with`, `bind`, sequences |
| 5 | [sync](sync/) | Edits by hand, updates, conflicts and how to settle them |
| 6 | [instances](instances/) | Thousands of moving objects from a CHOP or an image |
| 7 | [particles](particles/) | A native particle system in four modules that you can touch |
| 8 | [audio-reactive](audio-reactive/) | Sound in, picture out: analysis, a shared bus, feedback |
| 9 | [paint](paint/) | A panel that you draw on, with a shader |
| 10 | [tox](tox/) | Components from `.tox` files |

Whoever knows TouchDesigner well can begin with 4 and 5 and then read `particles` and `audio-reactive`.

## Run a project

Copy its directory, set `url` in `tdl.toml` to the address of your bridge, and `catalog` if your TouchDesigner is not the default build. The [main README](../README.md#send-your-first-network-to-touchdesigner) has the setup.

```sh
tdl check         # offline
tdl plan          # what would change
tdl send
tdl verify
```

Each project makes one component below `/project1` and touches nothing beside it. Delete that component to be rid of it. For something of your own begin with `tdl new`, which also brings the skill for coding agents.

## Look at the result

```sh
tdl observe out1 --cook --preview look.jpg                     # a picture
tdl observe out1 --preview move.jpg --frames 8 --every 0.5     # motion
tdl observe out1 --rate 5                                      # how often it really updates, with its viewer open
```

TouchDesigner calculates only what is shown. With no viewer or window open, a simulation stands still and `--rate` says 0.

## Without TouchDesigner

`offline/` holds programs for `tdl check`, `sim` and `cook`. They need no connection.

| File | Try from the root of the repository |
|---|---|
| `stage.tdl` | `tdl check examples/offline/stage.tdl`: the smallest program. `stage.tdxn` is the same as a TDXN document |
| `cube.tdl` | `tdl sim examples/offline/cube.tdl --frames 60`: a signal with memory |
| `wall.tdl` | `tdl check examples/offline/wall.tdl --patch wall`: twelve objects from one function, and what `can_be_sent: false` looks like |
| `meters.tdl` | `tdl build examples/offline/meters.tdl --patch meters --opt-level O1 --emit optimization`: what the optimizer does |
| `workloads.tdl` | Generators that make whole families of operators |
| `scenario.json` | `tdl cook simulate examples/offline/stage.tdl --scenario examples/offline/scenario.json`: predicts when operators cook |
| `project/` | A project whose host is simulated: `tdl mock init`, `tdl plan --out change.json`, and `tdl mock edit` in place of a hand in TouchDesigner |

## Fragments

`fragments/` holds pieces to copy, not whole programs: a feedback loop in the language itself (`echo`), a shader with uniforms (`pixel` and `grade.frag`), Python in a callback (`callback`) and in an expression (`expression`), a property of an operator (`property`), a small macro (`twice`).
