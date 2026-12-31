---
name: tdl
description: Builds, edits and verifies TouchDesigner networks from TDL sources with the tdl CLI. Use in a project that has a tdl.toml or .tdl files, or when asked to make or change a TouchDesigner network, visual, shader setup or audio-reactive piece through tdl.
---

# Build for the artist who opens the network tomorrow

You deliver two things: the source, and the network that a person opens in TouchDesigner. `tdl check` judges only the first. Most of this skill is about the second: a program that compiles can still give a network that nobody can read.

## Start

Work from the project directory. Read `tdl.toml`, the entry point and the project notes. Keep reviews read-only and offline requests offline. For a build, work through to the running result when the host can be reached.

TDL is a small typed Lisp that you have not seen before, and operator parameters differ between TouchDesigner builds. Look up instead of guessing:

- `tdl explain component` explains a word of the language, a code such as `E410`, or an option such as `:under`.
- `tdl schema find WORD`, `tdl schema show CLASS CLASS` and `tdl schema inspect CLASS PARAMETER` answer for operators, parameters and menus.
- `tdl COMMAND --help` lists options.

Look up the missing fact only. Stay out of compiler internals, raw catalogs and bulk help dumps.

## A small complete piece

```lisp
(module pulse)

; A part from a function has controls of its own. Whoever makes it sets them with `with`.
(defn dots [[places CHOP] [heard CHOP] [skin (Ref MAT)]] component
  (component :class geometryCOMP :initial :empty :material skin
    :instancing true :instanceop (ref places) :instancetx "tx" :instancety "ty"
    [size (slider 0.1 0.01 0.5)]
    (let [; Two borders below `heard` and only consulted: a path, with no In operators on the way.
          loud (td/selectCHOP :id "loud" :chops (direct heard))
          dot (td/spherePOP :id "dot" :flags {:render true :display true}
                :radx (td-expr F32 :reads {:l (ref loud)} :body (* size (+ 1.0 (channel :l 0)))) :rady size :radz size)]
      dot)))

(defpatch main []
  (let [; Installation wiring stays outside the piece.
        music (td/selectCHOP :id "music" :chops (ref (external "/project1/audiofilein1" CHOP)))
        ; The piece: one COMP to copy. Sound comes in by a wire, the controls are on it.
        pulse (component [speed (slider 0.5 0.0 2.0) reach (slider 2.0 0.0 4.0) dot-size (slider 0.1 0.01 0.5)]
                (let [; LISTEN. What the piece hears, as one bus.
                      listen (component
                               (let [level (td/analyzeCHOP :id "level" :inputs [music] :function "rmspower")
                                     bus (td/lagCHOP :id "bus" :inputs [level] :lag1 0.02 :lag2 0.3)]
                                 bus))
                      ; STAGE. Side by side with `listen`, so the bus comes in by a wire and gets a name here.
                      stage (component
                              (let [heard (td/nullCHOP :id "heard" :inputs [listen])
                                    clock (td/lfoCHOP :id "clock" :wavetype "ramp" :frequency (bind speed))
                                    ; FIELD. A ring of 64 places that turns with the clock and swells with the sound.
                                    field (component
                                            (let [x (td/patternCHOP :id "x" :channelname "tx" :length 64 :wavetype "sin" :phase (channel clock 0) :amp reach)
                                                  y (td/patternCHOP :id "y" :channelname "ty" :length 64 :wavetype "cos" :phase (channel clock 0)
                                                      :amp (td-expr F32 :reads {:h (ref heard)} :body (* reach (+ 1.0 (channel :h 0)))))
                                                  places (td/mergeCHOP :id "places" :inputs [x y])
                                                  skin (td/constantMAT :id "skin")
                                                  crowd (with (dots places heard (ref skin)) :size (bind dot-size))]
                                              {:crowd (ref crowd)}))
                                    cam (td/cameraCOMP :id "cam" :tz 10.0)
                                    view (td/renderTOP :id "view" :camera (ref cam) :geometry (get field :crowd) :resolutionw 1280 :resolutionh 720)]
                                view))]
                  stage))
        out (td/nullTOP :id "out1" :inputs [pulse])]
    (outputs :image out)))
```

This makes 27 operators, and every network shows its flow. `listen` and `stage` stand side by side, so the bus goes from one to the other by a wire, and `stage` names it `heard`. `field` is one border below and takes `heard` and `clock` by wire, which gives it two In operators. `loud` is two borders below and only consults the bus, so it reads `heard` with `(direct heard)`: one Select with the path `../../heard`. `reach` stands on parameters at any depth, `speed` and `dot-size` are bound.

## Decide what the artist receives

Before building, name the public COMP, its inputs and outputs, the main artistic gesture, and two changes an artist should be able to make inside the network. For an edit, also name what has to stay as it is.

- Deliver one COMP that can be copied. If the target root is the wrapper of an installation, the whole piece is one named child of it, and the installation wiring (the player, a window, meters) stays outside.
- Signals that somebody may replace come in by a wire, so the COMP has a connector for them. A path in a parameter cannot take a wire.
- The controls for performing are on that COMP, grouped by intent, with sensible starts, ranges and units.
- Build the shortest path from the real input to the public output first, and confirm the interface before adding detail.

## Shape the network

A person reads a network by its boxes, names and wires. These rules keep that reading possible.

**Components.** Put what changes together into one component and name it for its job: `listen`, `field`, `stage`. A network should be readable without scrolling, which means about 10 to 40 operators. Split a larger one. Fold a component with one or two operators back into its parent, except a Geometry COMP, which needs its shape inside. Use one file per subsystem that can be edited alone, and keep the entry point short.

**Names.** Give every operator and component that a person will look for an `:id` that says what it is or carries. Without one it takes its `let` name, and a `let` name with a hyphen gives a name such as `low_pass_cfceca`. End a stage with a Null or a last operator named for the signal (`bus`, `places`, `picture`), and let others read that one.

**How a signal gets into a component.** Wires are what a person reads, so a wire is the rule and `direct` the exception.

| Where the reader stands | Write | In TouchDesigner |
|---|---|---|
| in a component side by side with the source, or one border below it | a wire: `:inputs [x]`, `(channel x 0)`, `(ref x)` | In and Out operators at the border, and a wire that shows the flow |
| two or more borders below, and it only consults the signal; or the same bus or table is read in five or more components | `(direct x)` in a Select at the start of the network | one path such as `../../heard`, nothing on the way |
| anywhere, and a parameter repeats a control | `(bind speed)` | a bound parameter: moving either one moves both |

Bring a shared signal into a component once, by a wire, and give it a name there with a Null (`heard`). Parts deep inside consult that Null with `direct`, so nothing reaches out of the component and a copy still works. The main parts of a piece (`listen`, `story`, `stage`) are joined by wires: a network of boxes without wires tells nothing. `direct` stands only in a parameter of an operator; an expression reads the Select, `:reads {:l (ref loud)}`.

**Controls.** A control is live in the whole body of its component, at any depth. Where a parameter simply repeats the control, write `(bind speed)`: an artist who moves the inner parameter then moves the control too. Inside a calculation use its name, `(td-expr F32 :body (* reach 2.0))`; a bare name on a parameter, `:amp reach`, is the same one-way expression. A function cannot take a control as an argument: give the part that it makes controls of its own and set them where the part is made, `(with (dots places heard skin) :size (bind dot-size))`, or write the part as a macro. Do not collect controls in a Constant CHOP to carry them around. Readers would then hold expressions on channel names, which a person cannot trace back to a parameter.

**Repeated shapes.** Draw many copies with one Geometry COMP and instancing, and give positions as a CHOP, a table or points. Keep camera, lights and materials as operators of their own.

**Native operators and code.** Prefer native operators while a person can follow the result step by step, because an artist edits a network by moving a parameter, not by reading code. That stops being true when the logic hides inside one operator. More than about eight steps in a Math Mix POP, a long list of attribute operations written as text, or a chain of expressions that computes one thing is code in a worse editor. Write that part as a GLSL operator or a script in a file, with named uniforms or channels going in and out, and keep what surrounds it native. Before you add custom code, say in one line which native way you considered and where it falls short.

**State and time.** A scene counter, a timer, a crossfade, a hold or a lookup of values per state has native operators (Timer, Count, Trigger, Logic, Speed, Lag, Switch, Lookup, a Table DAT for the values), and a person can watch them work. Use a script for a decision that weighs many signals. Then make it one Script CHOP that reads wires and gives named channels, feed it the few channels it decides on after the native analysis so that it stays cheap, and let it set no parameters: `tdl` reads a parameter that changed in TouchDesigner as the edit of a person. Give it a channel that says when it failed, and keep its last good values.

**Cooking.** Let the output drive cooking. Do not force operators to cook, with `:cooktype "always"` or a TOP to CHOP that reads a picture back, to keep a picture alive while no window shows it: that cost stays in the show. To look at an operator from here, use `tdl observe NAME --cook`. To show the picture, give the wrapper a Window COMP with `:winopen (pulse)` and open it with `tdl pulse`.

## Look at the shape before you send

`tdl build --emit shape` lists every network with its operators and wires, the busiest first. `tdl build --emit native` holds every operator with its name, inputs and parameters. Read them as the artist would see the result, and repair the source:

1. A network with more than about 40 operators: split it by job.
2. Many networks with one or two operators that are no Geometry COMPs: fold them.
3. A network that has components and almost no wires: its parts talk by paths only. Wire the main flow.
4. The same source under names with `in_` at three or more levels, or in five or more components: it is consulted, so name it once and read it with `direct`.
5. Expressions that read channels of a Constant CHOP which only repeats controls: use the controls themselves.
6. Names that say nothing, or end in six random characters: give an `:id`.

Repeat until the list shows what you would draw by hand.

## Apply and verify

1. Run `tdl doctor` and look at what is there before a write. Run `tdl check`, read its diagnostics, and go on only with `ok` and `can_be_sent`.
2. Read a fresh `tdl plan`, then `tdl send`. Manual edits, wires and state of people stay. `send` names the approvals it lacks (`delete:`, `state:`, `reset:`, `adopt:`, `load:`). Pass `--approve` only for what the user allowed and ask about the rest. Do not work around a conflict or an approval. After a partial or unknown result, stop writing and settle it (`tdl status`, `tdl recover`) before the next send.
3. Run `tdl verify`. Open the real output and compare different moments. Work the main gesture through its real input; for music, follow one event from the source through the analysis to something visible. Repair the earliest wrong signal, then check again from there.
4. Look at the public COMP from its parent: connectors, controls, wires. Trace both artist edits to operators. Ask whether a copy would work with only its documented inputs.
5. After cleaning up, verify the final state and look for changes and overrides that you did not intend. For real-time work, measure the real output under normal demand and without probes of your own. The frame rate of the application can hide a picture that stands still.

## Gotchas

- `:attr0type` and its siblings of a GLSL MAT take `"float"`, `"float3"` or `"float4"`. The catalog also lists `vec3` and `vec4`, and TouchDesigner refuses them at send.
- An operator named with `(external "/path" CHOP)` has to exist. A wrong path passes `check` and is refused at send (E731). Confirm the path with the user or the project notes.
- A picture cooks only while something shows it. Without a window, `verify` can report an image that stands still although the network is right.
- Every `tdl observe` or `tdl verify` holds TouchDesigner for a moment. Do not poll in a loop while a show runs.
- In a Math Mix POP a scratch attribute keeps the size it was first written with. Do not write a vector into a name that held a number.
- A source that is read with `(ref x)` deep inside leaves an In operator at every level on the way. That is right for a signal that flows there and wrong for one that is only consulted.
- An example is a pattern for one situation. Wire a new piece by the table above, not by copying the wiring of the example.

## Report

Say where the public COMP is and how to use it, where the two edits are made, what you observed and what you did not verify. Keep live tests, simulation and inference apart.
