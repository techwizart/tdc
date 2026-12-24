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
- Controls for people: `(component [speed (slider 0.5 0.0 2.0) glow (toggle true) look (choice "a" ["a" "b"]) note (text "x") tint (color 1.0 0.4 0.2)] expr)`
  makes custom parameters on the component. Inside, use the name directly, `:frequency speed`, or in a body without `:reads`,
  `(td-expr F32 :body (* 2.0 speed (get tint :r)))`. Where a person moved a control it stays there; the program sets only start value and range.
  All kinds: `slider toggle button hold choice combo text file save-file folder pick color rgba xy xyz xyzw uv uvw wh`; `(pick CHOP)` takes an operator for
  parameters such as `:chops source`. Group more than about eight with `:page "Sound"` and `:header "Drums"` between them. Options after the values:
  `:help "..." :label "..." :line true :enable a-toggle :clamp false`, for several numbers `:min :max`. An action is a `(hold)` (on while pressed) or a `(button)` (a pulse), not a toggle.
- An output connector of the whole project component: an own `(td/outTOP :id "image_out" :inputs [out])`.
- Repetition: a macro (`define-syntax`), called once per instance with its own `let` name. `defn` is for typed functions of values.
- Another file: `src/lib/shapes.tdl` starts with `(module lib.shapes)`; use it with `(use lib.shapes :as s)` and `(s/name ...)`.
- Ids inside a component or macro without `_` give nicer names. In the network an operator is called `box/name`.

The full language: `docs/USAGE.md` in tdc. More examples: `examples/` there.

## Design the network for people

A person opens it, follows the picture from left to right and turns knobs. Decide the boxes and what flows between them **before** writing operators.
The usual mistake of generated programs is one operator and one wire per number. Instead:

1. **One wire per connection, with named channels.** A box gives one CHOP with everything about its subject, not a record of ten CHOPs: `sound` gives
   `kick low mid hat`, `body` gives `tx ty tz speed`. Collect them with one Merge CHOP as the last operator and read them by name:
   `(td-expr F32 :reads {:s (ref sound)} :body (* 0.5 (channel :s "kick")))`. Do not split them again with Select CHOPs. Use a record only for
   different kinds of data, such as a picture and a CHOP.
2. **Knobs are controls, never operators.** Not constants, merges and selects. Boxes inside the component read its controls without any wire, so put
   `(component [speed (slider ...) ...] ...)` around the boxes that use them. A knob for one box belongs to that box.
   Never make a box that only holds knobs and hands each one on as a Constant CHOP: that brings all the wires back. Knobs of the whole
   project belong on the project component itself: write the component directly as the content of the patch,
   `(defpatch main [] (component [speed (slider 0.5 0.0 2.0)] (let [...] (outputs :image out))))`. This adds no box; the page Controls appears on `root`.
   Macros cannot see these names, so pass them as arguments, one by one or as a record `{:speed speed}` read with `(get knobs :speed)`.
3. **Three numbers that belong together are one operator.** `tx ty tz` in one CHOP go through one Math, Lag or Speed CHOP at once.
4. **A formula is one `td-expr`,** not a chain of Math CHOPs. For many items keep the values as samples or points and use one operator for all of them;
   work on points belongs in POPs.
5. **Five to nine boxes per network, in the order of the signal,** such as sound > motion > shape > picture. At most about four inputs per box. More
   inputs mean that the border is in the wrong place: move the operators to the box that owns the data, or join two boxes. No box for three operators.
6. **Pass on, do not spread.** If six boxes need the same signal, let it travel with the data that they get anyway.

```lisp
show (component [speed (slider 0.5 0.0 2.0) size (slider 0.3 0.1 0.5)]
  (let [; Sound. One wire with the channels kick and low.
        sound (component
          (let [beat (td/lfoCHOP :id "beat" :wavetype "sin" :frequency speed)
                kick (value "kick" {:b (ref beat)} (max 0.0 (channel :b 0)))
                low (value "low" {:b (ref beat)} (* 0.5 (channel :b 0)))]
            (td/mergeCHOP :id "all" :inputs [kick low])))

        ; Shape. Reads the channels by name; the knob needs no wire.
        shape (component
          (let [r (td-expr F32 :reads {:s (ref sound)} :body (+ size (* 0.1 (channel :s "kick")) (* 0.05 (channel :s "low"))))]
            (td/circleTOP :id "disc" :radiusunit "fraction" :radiusx r :radiusy r)))]
    shape))
```

`value` is a macro for a Constant CHOP whose channel has the name of the operator:
`((_ name reads body) (td/constantCHOP :id name :const0name name :const0value (td-expr F32 :reads reads :body body)))`.

Before sending, run `scripts/graph-shape.sh` of the tdc repository in the project. More wires than about one and a half per operator at the top, or a box with
more than about six inputs, means: redesign first. In an existing project do not restructure without asking; every operator that moves is made again and loses its state.

## Wires: connect, move, remove

There is no command for a single wire. A wire is a name in `:inputs`; edit the source, look at the plan (`SetInput`), send.

- Connect: `(td/levelTOP :id "b" :inputs [a])`. Move or remove: change the list. The operators stay the same objects and keep their state.
- Several inputs in order `[a b]`; an empty slot `(none)`, only where the operator allows it; another output of an operator `(port a 1)`.
- Any two operators of the program can be connected, also through boxes: return the value from one component (`{:x x}`), use it in the other. In and Out
  operators and connectors are made by the compiler. Never write them for this.
- Only the same family fits (E320). To cross families use a converting operator, such as a CHOP to TOP. A loop needs a delay, such as a Feedback TOP (E410).
- An operator made by hand in the project component: `(external "movie1" TOP)` works as an input. One elsewhere in the TouchDesigner project cannot be wired,
  because wires stay inside one network. Read it by path: `(td/selectTOP :id "in" :top (ref (external "/project1/movie1" TOP)))`.
- `tdl` never changes the inputs of operators that are not in the program. To feed one of them, give the project component an output (`td/outTOP`) and let the
  person connect it.
- A wire that a person changed by hand stays. If the program changes the same slot it is a conflict: ask, then `tdl sync resolve ADDRESS source|live`.

## When something is in the way

- Solve the request in the project first. If the language seems to lack something, say so and ask; do not change the tdc repository on the side.
- `E712`, or conflicts on every component right after the bridge was updated or TouchDesigner was opened again: a new session, not real conflicts. Compare
  that the operators are still there, then `tdl sync adopt --confirm-session SESSION` (the id is in `tdl snapshot`).
- A name in `let` or a control hides a macro of the same name ("cannot be called", E210). Rename one of them.
- `E313`: set the unit parameter too, for example `:lagunit "seconds"` beside a `:lag2` that follows a signal.
- Say what was checked and how: compiled, sent, read back, or looked at. A clean plan does not show that the picture is right.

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
