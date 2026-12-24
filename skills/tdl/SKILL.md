---
name: tdl
description: Write and run tdl, the typed Lisp for TouchDesigner (.tdl files, tdl.toml, the `tdl` command). Use when creating or changing TouchDesigner networks from code, building visuals, CHOP/TOP/POP/SOP/COMP operators, animation or audio-reactive patches, sending a program to a running TouchDesigner, reading live values, or explaining tdl errors.
---

# tdl: TouchDesigner networks as a typed Lisp

A program describes operators, parameters and wires. `tdl` compiles it, compares it with the running TouchDesigner and sends the difference over
HTTP to a small bridge there. Compiler and docs are in the tdc repository; this file is
`skills/tdl/SKILL.md` there, so follow the link of this skill (`readlink -f`) to find it. A complete example: `examples/rings` there.

## Work in this order

1. Read the project's `tdl.toml` (which component it owns: `root`), its `README.md` and `src/main.tdl`.
2. Look up operators. Never guess a class or parameter name:
   `tdl schema inspect noiseTOP` (all parameters), `tdl schema inspect noiseTOP type` (one, with its menu).
3. Edit, then `tdl check` until `"ok": true`, and `tdl build --emit native | jq .blockers` until it is empty: `check` alone can be ok while something
   blocks the build. `W312` only means that the catalog knows little about something.
4. `tdl plan --out change.json`: read `changes`, `operations`, `approvals_missing`, `conflicts`. Tell the user what will change.
5. Send only when the user asked for it. If the project has a `send.sh`, use it (`--dry` shows only). Otherwise:
   `tdl apply change.json --expect-revision BASE_REVISION --expect-plan PLAN_HASH` (both are in the plan), then `tdl layout`.
6. Prove it: `tdl plan` is empty, `tdl observe NAME --cook` has no `errors`, and for images `tdl observe out1 --cook --preview /tmp/p.jpg`, then
   look at the picture.

## Language

```lisp
(module demo)

; A pulse of a given speed. This comment becomes the note in the network.
(define-syntax pulse
  (syntax-rules ()
    ((_ speed)
     (component
       (let [wave (td/lfoCHOP :id "wave" :wavetype "sin" :frequency speed)
             size (td/mathCHOP :id "size" :inputs [wave] :gain 0.5 :postoff 1.0)]
         {:size size :raw wave})))))

(defpatch main []
  (let [; Motion. An empty line starts a new note.
        beat (pulse 0.5)

        ; Picture. The size of the circle follows the beat.
        circle (td/circleTOP :id "circle" :radiusx (td-expr F32 :reads {:s (ref (get beat :size))} :body (* 0.2 (channel :s 0))))
        out (td/nullTOP :id "out1" :inputs [circle])]
    (outputs :image out)))
```

- `(td/CLASS :id "name" :inputs [a b] :param value ...)`. Names of classes and parameters are those of TouchDesigner's Python API.
  Give every operator an `:id`; it keeps its identity through edits.
- Numbers for float parameters need a point: `1.0`. Menus are text: `"sin"`. Switches: `true`, `false`.
- A size or position that follows a signal needs its unit set too, else E313: `:radiusunit "fraction"`. When the catalog lists no values for a menu,
  look at a similar operator, say that it is an assumption, and check it with `tdl observe` after sending.
- `let` names are visible only to later ones. `[...]` pairs, `;` comments.
- A parameter that follows a signal: `(channel chop 0)`, or `(td-expr F32 :reads {:x (ref op)} :body ...)`. The body takes only literals,
  `(channel :x 0)`, `+ - * /`, `abs`, `min`, `max`. Put anything else into operators, such as a Function CHOP.
- A parameter that names an operator: `(ref op)`. An operator made by hand in the same component: `(external "name" td/CLASS)`.
- Plugins (custom operators, such as Essentia): `tdl schema learn --list` shows what is installed, `tdl schema learn` saves it in
  `custom-operators.json`; then `tdl schema inspect theirCHOP` and `(td/theirCHOP ...)` work as usual. Their parameter names start with a capital.
  Commit `custom-operators.json`. Who opens or sends the project needs the plugin too. The help is in the node: `tdl observe NAME --cook` shows its
  warnings, which often say what it needs.
- Essentia (plugin EssentiaTD, https://github.com/DarienBrito/EssentiaTD, version 2): every analyzer takes the mono sound itself:
  `EssentiarhythmCHOP` (beat, bpm; with `:Enabledrums true` also `low mid high kick perc hat`), `EssentiatonalCHOP` (pitch, key),
  `EssentiaspectralCHOP`, `EssentialoudnessCHOP`. `EssentiaspectrumCHOP` is only for drawing. (In version 1 it had to stand in front of the others.)
  A drum hit is 1 for one frame: hold it with a Lag CHOP, `:lag1 0.0 :lag2 0.3`. Pick one channel with a Select CHOP, `:chops (ref x) :channames "kick"`.
- `(component expr)` puts operators into a box named after its `let` name. Its last value is the output; a record gives several. In and Out
  operators and the wires between boxes are made by the compiler. Make one per part a person would look at.
- An output connector of the whole project component: an own `(td/outTOP :id "image_out" :inputs [out])`.
- Repetition: a macro (`define-syntax`), called once per instance with its own `let` name. `defn` is for typed functions of values.
- Another file: `src/lib/shapes.tdl` starts with `(module lib.shapes)`; use it with `(use lib.shapes :as s)` and `(s/name ...)`.
- Ids inside a component or macro without `_` give nicer names. In the network an operator is called `box/name`.

The full language: `docs/USAGE.md` in tdc. More examples: `examples/` there.

## Live

- `tdl doctor` names what is wrong with the connection. `tdl observe clock l1/femur --samples 4` reads values, errors and cook time (16 names at most).
  `--cook` cooks once; that moves an oscillator forward, and nothing cooks unless something asks for it.
- `tdl repl`: expressions, definitions, `:look NAME`. `tdl snapshot --out live.json` has everything.
- Changes made by hand are kept. A field changed on both sides is a conflict: ask the user, then `tdl sync resolve ADDRESS source|live`.
- After a lost reply (exit 5) run `tdl recover` first. Never send again blindly.

## New project

`scripts/new-project.sh DIR [URL]` in the tdc repository makes `tdl.toml` with its own `id` and `root`, the catalog, a first `src/main.tdl` and a link
to this skill in `.agents/skills`. The component `/project1/NAME` is created by the first apply. One root per project.

## Rules

- Do not touch components of other projects. Test ideas in a project with its own `id` and `root`, and remove it afterwards.
- Deletions and resets need `--approve TOKEN` from the plan. Name them to the user first; edits made by hand inside are lost.
- The user commits, not you. Fewer operators are not proof of speed: measure (`tdl observe` gives cook times).
- Changing tdl itself is another job: read `docs/ARCHITECTURE.md`, and run the tests and `scripts/bridge-test.sh`.

## Facts that were measured in TouchDesigner

- Tube POP: `radx` is the bottom, `rady` the top. A Math CHOP rounds once after gain and offset.
- Many equal shapes: one shape, a CHOP to POP with a point per copy, and a Copy POP. Much cheaper than one Transform POP per shape.
- Joints: Null COMPs with `:parentxformsrc "specify" :parentobject (ref parent)`. Object CHOP `:compute "transform"` reads where they are; with
  `:nameformat "target"` its channels are called `joint:tx`.
- One LFO as the clock of everything. Separate oscillators drift apart, each counts from its own creation.
- Render Simple TOP draws a POP without camera, light and geometry COMP.
