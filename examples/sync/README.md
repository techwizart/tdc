# Synchronization, step by step

You change a small network here and in TouchDesigner, by turns, and see what `tdl` does with both. It takes ten minutes. The network is a dot that breathes on colored paper.

**You learn:** updates that touch one value, edits by hand that survive, conflicts and how to settle them, and what happens to operators that somebody deletes.

## Before you start

Set `url` in `tdl.toml` to the address of your bridge, and `catalog` if your build is not the default. `/project1/sync` must not exist yet. Work in this directory.

```sh
tdl doctor
tdl send
tdl observe out1 --cook --preview look.jpg
```

You see an orange dot on dark blue. Open `/project1/sync` in TouchDesigner beside your editor.

## 1. An update changes only what is different

In `src/main.tdl` change `:colorb` of `paper` from `0.2` to `0.4`.

```sh
tdl plan
tdl send
```

`plan` lists one operation, `colorb` of `main/paper`. Nothing else is touched, and the dot does not stop breathing.

## 2. What you change by hand stays

In TouchDesigner give `dot` another color: set the green value of *Fill Color* to `0.8`. Then `tdl plan`:

- `operations` is empty. Your edit is no mistake to be corrected.
- `overrides` lists `main/dot` with `par.fillcolorg` and `0.8`.

Now change `:colorr` of `paper` from `0.1` to `0.2` and run `tdl send`. The paper changes, and your color stays.

## 3. A conflict is a question

Change the same value in the program: `:fillcolorg` from `0.4` to `0.6`. `tdl send` stops with exit code 3, sends nothing and names the place, `main/dot#par.fillcolorg`, with both values.

| You want | Command |
|---|---|
| the value of the program | `tdl sync resolve 'main/dot#par.fillcolorg' source` |
| your value from TouchDesigner | `tdl sync resolve 'main/dot#par.fillcolorg' live` |
| yours, also through later changes of the program | `tdl sync resolve 'main/dot#par.fillcolorg' pin` |

Take `live`, then `tdl send`.

## 4. Bring an edit into the source

An override lives in this project only. To make it part of the program:

```sh
tdl sync write-back main/dot fillcolorg
```

`src/main.tdl` now says `:fillcolorg 0.8`, and `tdl plan` has no override left.

## 5. Give a value back, or keep it for good

Set *Color* green of `paper` to `0.9` by hand. `tdl sync pull` records it. You do not like it after all:

```sh
tdl sync release main/paper colorg
tdl send
```

The value of the program is back. Now set it to `0.5` by hand, and keep it:

```sh
tdl send
tdl sync pin main/paper colorg
```

Change `:colorg` of `paper` to `0.3` in the program and send. Nothing happens to your `0.5`, and nobody asks.

## 6. Your own operators, and deleted ones

Put a Level TOP of your own into `/project1/sync`. No command here will ever touch it. Then delete `dot` in TouchDesigner.

```sh
tdl plan
tdl verify
```

What you delete stays deleted: `plan` says so and does not make it again. `verify` fails and lists it under `deleted_by_hand`, because the network is not the program any more. Bring it back with its wire:

```sh
tdl sync resolve main/dot source
tdl send
```

## 7. Some changes ask first

Change `:frequency` of `breath` from `0.5` to `1.0`. An LFO that gets a new frequency may start its wave again, so `tdl send` stops and prints the command that says yes:

```sh
tdl send --approve state:main/breath
```

In a real show that is the moment to wait for the end of the scene.

## Experiment

- Delete `paper` and its use from the program. Which approval does it ask for, and what happens to an operator that still needs it?
- Rename `dot` in TouchDesigner. The program follows, and later changes still find it.
- Move an operator in the network editor, then add one in the program. The network is no longer sorted, and the new one finds a free place.

`tdl observe out1 --rate 3` with the viewer of `out1` open says how often the picture updates. All rules: [Synchronization](../../docs/USAGE.md#synchronization).
