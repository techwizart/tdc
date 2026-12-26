---
name: tdl
description: Write and run tdl, the typed Lisp for TouchDesigner (.tdl files, tdl.toml, the `tdl` command). Use for any work on a TouchDesigner network from code, such as building, changing, reviewing or repairing it, wiring operators, custom parameters, images, sound, geometry, data, devices and control, sending a program to a running TouchDesigner, reading live values, or explaining tdl errors.
---

# tdl: TouchDesigner networks as a typed Lisp

A program describes operators, parameters and wires. `tdl` compiles it, compares it with the running TouchDesigner, and sends the difference through a small
bridge there. TouchDesigner may run on another computer.

This text is complete. All checks are commands of `tdl`, the same on Linux, macOS and Windows; `tdl --help` and `tdl COMMAND --help` have every option. The answers
are JSON: read them whole. `tdl explain WORD` shows how a word of the language is written, such as `component`, `slider` or `:under`. Do not add or search other directories for the compiler or for examples. If something is missing, ask the user.

## 1. Understand the task

- Read `tdl.toml` (`root` is the component that this project owns), `README.md`, `src/main.tdl`, and `tdl plan` for the state of the network.
- Say in two to six points **how one will recognize that the task is done**, in terms of what can be observed: what a person sees or hears, which value arrives
  where, how fast, what happens at the edges (no input, a missing file, silence). Tell the user, then start. Ask only what you cannot find out and what changes the
  result, such as which device or file is the source.
- Small change: change only that. New work: decide the parts and what flows between them before writing operators.

## 2. Choose the means by what the result needs

| Family | For |
|---|---|
| CHOP | numbers over time: control, animation, audio, devices, timing, logic |
| TOP | images: generate, video, mix, filter, color, feedback |
| POP | geometry on the graphics card: many points or copies, particles, deformation. SOP: the same on the processor, small or needed elsewhere |
| MAT, COMP | surfaces, scenes with camera and light, instances, panels, structure |
| DAT | text, tables, protocols, web, scripts |

Go through this order and stop at the first that reaches the points of section 1:

1. One operator that was made for the job.
2. A few connected operators; for things in space points and copies, or a scene.
3. Code (section 6), only for the part that operators cannot do. Say in one sentence what they cannot do here, and tell the user. A person can look into operators and
   change them; code is a closed box to most.

These mix: also beside code, color, mixing, glow, trails and everything that follows a signal stay operators. `tdl schema find WORD [FAMILY]` searches
names and descriptions of operators and parameters, `tdl schema show CLASS CLASS ...` describes them. If the first means does
not reach the points of section 1, change the means instead of adding corrections. A plugin is an operator too: `tdl schema learn --list` shows what is installed,
`tdl schema learn NAME` makes it usable; keep `custom-operators.json` with the project.
If a menu, default or limit of a built-in operator matters and `show` does not know it, `tdl schema learn CLASS` asks the running TouchDesigner and shows the answer;
`--write` keeps it for everybody who uses this catalog, so ask the person first, and before you approve `create:`.
A `.tox` in the project works the same way after `tdl schema learn FILE.tox`. It may run code: ask the person before you approve `load:`.

## 3. Work in small steps

1. Look up every class, parameter and menu before you write it, never from memory. All that you expect to need in one call: `tdl schema show noiseTOP levelTOP lagCHOP`.
   `tdl schema inspect CLASS PARAMETER` has more about a single one, `show CLASS --all` says what every parameter and menu item does. These local descriptions
   are those of the right build; you need no other documentation.
2. Build the core first until it is right, then add the next part. What the user named in the request is part of the core: connect the real source (a file, a
   device, a signal) early. A fixed value in its place is only for a first try. Never finish with one without saying so.
   **What follows a signal must be right without the signal first.** Then let each signal move it within limits: a base plus an amount, with `min` and `max`. Before
   you choose the amount, look at the real range of the signal, `tdl observe NAME --cook` several times, at quiet and at strong moments.
3. `tdl check` until it says `"ok": true` and `"can_be_sent": true`. Warnings `W312` only mean that the catalog knows little.
4. `tdl send` when the user asked for a result in TouchDesigner: it plans, sends and sorts, and says what happened. `tdl send --dry-run` only says what would
   change; tell the user. If the project has a script of its own for sending, use that.
5. **Read the answer of every `send`; never hide it** or cut it short. `"sent": false` means that the network is still the old one, and so is every
   image and value you look at. If an approval is missing, `next` has the complete command.
6. Verify (section 7), improve the weakest point, repeat.

## 4. Language

```lisp
(module demo)

; A number that follows other signals. The channel has the name of the operator.
(define-syntax value
  (syntax-rules ()
    ((_ name reads body) (td/constantCHOP :id name :const0name name :const0value (td-expr F32 :reads reads :body body)))))

(defpatch main []
  (component [speed (slider 0.5 0.0 2.0) amount (slider 0.3 0.0 1.0)]
    (let [; Motion. The first sentence is the title of a note in the network, the rest its text.
          motion (component
            (let [wave (td/lfoCHOP :id "wave" :wavetype "sin" :frequency speed)
                  size (value "size" {:w (ref wave)} (+ 0.2 (* 0.1 (channel :w 0))))
                  turn (value "turn" {:w (ref wave)} (* 90.0 (channel :w 0)))]
              (td/mergeCHOP :id "all" :inputs [size turn])))

          ; Picture. Reads the channels by name.
          shape (td/rectangleTOP :id "shape" :sizeunit "fraction"
                  :sizex (td-expr F32 :reads {:m (ref motion)} :body (+ amount (channel :m "size")))
                  :rotate (td-expr F32 :reads {:m (ref motion)} :body (channel :m "turn")))
          out (td/nullTOP :id "out1" :inputs [shape])]
      (outputs :image out))))
```

- `(td/CLASS :id "name" :inputs [a b] :param value ...)` with the names of TouchDesigner's Python API. `:id` is the identity of the operator through edits.
  An operator never changes its class: give the new one another `:id`.
- Float parameters need a point, `1.0`. Menus are text, switches `true` and `false`. A parameter with a unit menu needs the unit too when it follows a signal (E313).
- `let` names are visible to later ones only. A name hides a macro of the same name.
- Following a signal: `(channel chop 0)` for the first channel, otherwise `(td-expr F32 :reads {:x (ref op)} :body ...)`. The body takes numbers,
  `(channel :x "name")`, `+ - * /`, `abs`, `min`, `max`. Everything else is a job for operators.
- `(ref op)` names an operator in a parameter. `(port op 1)` is another output, `(none)` an empty input.
- `(component expr)` puts what `expr` makes into a box with the `let` name. It gives its last value, or several as a record, `{:a a :b b}`, read with `(get box :a)`.
- A box of another class holds a network too: `(component :class geometryCOMP :initial :empty :material (ref skin) :ry (channel spin 0) (td/spherePOP :id "shape" :flags {:render true :display true}))`. Its parameters
  stand before the body. On a wire the name means what the body gives; in `(ref ball)` it is the component where one fits, such as `:geometry` of a Render TOP.
  Where both fit, such as `:master` of a Replicator, `check` asks: give a record, `{:out x}`; then `(ref ball)` is the box and `(ref (get ball :out))` the operator in it.
- `:flags {:render true :display true}` on the shape makes it visible; without it a Render TOP draws nothing of it. `:initial :empty` removes the torus that TouchDesigner puts in.
  Heed the warning W320. Further flags: `:bypass`, `:lock`, `:viewer`, and `:allow-cooking` on components.
- Several values in one operator: numbered parameters go on as far as needed, `:const0name "x" :const0value a :const1name "y" :const1value b`. The number of blocks
  is set for you.
- A clock that counts seconds is a Speed CHOP with a Constant CHOP of 1 as its **input**. Without the input it stands still.
- Many equal objects in a scene: instances of one Geometry COMP, not copies. `:instancing true :instancecountmode "oplength" :instanceop (ref places) :instancetx "tx"
  :instancety "ty" :instancetz "tz"` draws the shape once for every sample of a CHOP, pixel of an image or point. Heed W321 and W322.
- `check` lists under `runtime_facts` what only TouchDesigner can tell, for example a parameter whose mode you did not set. Set the mode if you mean it.
- `:camera`, `:geometry`, `:lights` and similar take several: `:lights [(ref key) (ref fill)]`.
- Something that people use with the mouse: `(use tdl.panel :as mouse)`, then `(mouse/pointer (ref glass) (ref size) mode "best")` gives place, stroke and dragging as channels
  on the picture. `glass` is a transparent Container COMP above the one that shows the picture. Feedback loops need an image as input, which gives the size.
- Repetition: a macro, used once per instance with its own `let` name. Its inner operators must be names of a `let` in the macro, with plain ids; the last one gets no
  id. This makes `low_filter` and `low`, `high_filter` and `high`. No `_` in the names at the use:

  ```lisp
  (define-syntax band
    (syntax-rules ()
      ((_ source kind hz)
       (let [filter (td/audiofilterCHOP :id "filter" :inputs [source] :filter kind :units "frequency" :cutofffrequency hz)]
         (td/analyzeCHOP :function "rmspower" :inputs [filter])))))
  ; in the patch: low (band sound "lowpass" 150.0)  high (band sound "highpass" 4000.0)
  ```
- Another file: `src/lib/shapes.tdl` begins with `(module lib.shapes)`; `(use lib.shapes :as s)`, then `(s/name ...)`.

**Controls** are custom parameters for people: `(component [name (kind ...) ...] expr)`. Written directly as the content of `defpatch` they appear on the project
component itself. Inside, the name is the live value, on a parameter or in a `td-expr` without `:reads`. A macro cannot see it, so pass it as an argument.

- Kinds: `(slider start min max)`, whole numbers for steps; `(toggle true)`; `(button)` pulse; `(hold)` on while pressed; `(choice "a" ["a" "b"])`; `(combo ...)`;
  `(text "")`; `(file "")`; `(save-file)`; `(folder)`; `(pick CHOP)` an operator; `(color r g b)`, `(rgba ...)`, `(xy ...)`, `(xyz ...)`, `(xyzw ...)`, `(uv ...)`,
  `(uvw ...)`, `(wh ...)`, read with `(get name :r)`.
- Lists of equal blocks: `(sequence 2 [pos (xy 0.0 0.0) weight (slider 1.0 0.0 2.0)])`, read with `(get (at name 0) :weight)`. Python: `(python)`.
- **Reuse:** `(defn voice [[in CHOP]] component (component [gain (slider 1.0 0.0 2.0)] ...))` makes a component with an interface. Each use configures its own:
  `(with (voice src) :gain 0.5)`, `:gain (channel lfo 0)`, `:gain master` with a control of the component around it, `:gain (bind (param (ref a) :Gain))`. What no
  `with` names stays free for the person. Outside: `(td-expr F32 :reads {:a (ref a)} :body (param :a :Gain))`.
- Options: `:label "" :help "" :line true :locked true :enable a-toggle :clamp false`, for several numbers `:min :max`, for menus `:labels ["A" "B"]`.
- The program owns the list, the range and the start value. A control that nobody has moved follows a new start value; one that a person has moved stays there.
  `tdl observe .` shows the positions now, `tdl observe BOX` those of a box.
- `:page` and `:header` stand between the controls, not inside one: `[:page "Sound" gain (slider 1.0 0.0 4.0) :page "Look" size (slider 0.3 0.0 1.0)]`.

## 5. Networks that people can read

Someone opens it, follows it from left to right and turns knobs. Generated programs tend to use one operator and one wire per number. Instead:

1. **One wire per connection, with named channels.** Collect what belongs together with one Merge CHOP and read it by name. Records only for different kinds of data.
2. **Knobs are controls,** never constants with wires, and never a box that only hands knobs on.
3. **Values that belong together go through one operator:** `tx ty tz` in one Math or Lag CHOP; many items as samples or points, not as many operators.
4. **One formula is one `td-expr`.** A long formula over many samples belongs in CHOPs or POPs.
5. **Five to nine boxes per network, in the order of the signal,** each with a clear subject, few inputs, and about 30 operators at most. Many inputs mean that the
   border is in the wrong place. A box takes what it needs; no wire that carries everything through all boxes.
6. **Names and comments say what something is for.** The comments become notes in the network.
7. **It has to run in real time.** What changes cooks every frame; 60 fps leave 16.7 ms for everything. Large images, many samples and many operators cost most.
   Work at the smallest size that is good enough, and measure instead of guessing.

`tdl build --emit shape` counts operators and wires per network. More than about one and a half wires per operator at the top, or more than about six inputs at a box:
redesign before sending. Do not restructure an existing network without asking; operators that move are made again and lose their state.

### Wires

- A wire is a name in `:inputs`. Connect, move and remove by editing the list. The operators and their state stay.
- Any two operators of the program can be connected, also across boxes: return the value from one box and use it in the other. The compiler makes In and Out operators.
- One family only (E320); use a converting operator otherwise. An operator may need a number of inputs (E320 says how many).
- A loop needs a delay (E410) made for it, such as a Feedback TOP. It takes the start as a wire **and** the end of the loop as a parameter:
  `(rec [[last TOP] (td/feedbackTOP :id "last" :inputs [start] :top (ref mixed)) [mixed TOP] (td/compositeTOP :id "mixed" :operand "over" :inputs [start last])] mixed)`
  The same form serves particles (`:targetpop (ref end)` of a Particle POP), bones that follow an Inverse Kin CHOP (lead the angles there with `export`) and panels that show what the mouse does on them. Give a class where a parameter asks for one: `[hip td/boneCOMP]`.
- 3D objects and panels hang under each other by `:under (ref body)`, one parent each, in the same network.
- Another output of an operator: `(port op 1)`. Another channel on a parameter: `(channel chop 1)` or `(channel chop "tx")`.
- Made by hand in the same component: `(external "name" TOP)` as an input. Elsewhere in the TouchDesigner project: not by wire, but by path in a Select operator,
  `:top (ref (external "/project1/other" TOP))`. `tdl` never changes the inputs of operators outside the program; give the component an output, `(td/outTOP ...)`.

## 6. Code: shaders and scripts

Text and tables that are no code go in with `:content`: `(td/tableDAT :id "steps" :content [["name" "value"] ["a" "1"]])`. Callbacks of an Execute DAT the same way, from a
file: `(td/chopexecuteDAT ... :content (asset "py/watch.py"))`. `(opaque :expression "math.sin({a}[0])" :reads {:a (ref a)})` holds any Python that `td-expr` cannot say; `{a}` becomes the operator. `(export (channel a "tx"))` exports a channel. `(pulse)` only declares an event; `tdl pulse OPERATOR PARAMETER` presses it.

The exception, after the order in section 2. Code stays in a file of the project; `:content (asset "file")` puts it into a DAT, and the operator that runs it names that DAT.

A GLSL TOP has **at most 3 inputs**, a GLSL Multi TOP more. A uniform takes a number, a signal, a
control or a `td-expr`, so knobs and channels go in directly. Only many values at once, such as a spectrum, go in as an image, with a CHOP to TOP.

```lisp
(module coded)
(defpatch main []
  (component [amount (slider 0.5 0.0 1.0) tint (color 1.0 0.5 0.2)]
    (let [source (td/noiseTOP :id "source")   ; the first input decides the size of the image
          code (td/textDAT :id "code" :content (asset "shaders/shade.frag"))
          image (td/glslTOP :id "image" :inputs [source] :pixeldat (ref code)
                  :vec [{:name "uAmount" :valuex amount}   ; one record for each uniform
                        {:name "uTint" :valuex (get tint :r) :valuey (get tint :g) :valuez (get tint :b)}])]
      (outputs :image image))))
```

- In the shader: `uniform float uAmount;` for each uniform, `out vec4 fragColor;`, `vUV.st`, `texture(sTD2DInputs[0], vUV.st)`, the size `uTDOutputInfo.res.zw`, and
  `fragColor = TDOutputSwizzle(color);`. Pixels of a data image: `texelFetch(sTD2DInputs[1], ivec2(i, 0), 0)`.
- TouchDesigner compiles the shader, and `tdl verify` names each error with file and line. Start with a small shader that works, and grow it in steps. After a change
  the first image is black for a moment, so look again after two or three seconds.
- Other operators name their code in another parameter: compute shader `:mode "compute" :computedat`, GLSL POP `:computedat` (**without** `uniform` lines, TouchDesigner adds them),
  GLSL MAT `:pdat` and `:vdat`, Script operators `:callbacks`. Execute DATs hold their callbacks themselves, with `:content`.

## 7. Verify, and say what you verified

Compiled, sent, without errors, and right are four different things.

1. **Right after the first send, and after every larger change: `tdl verify`.** It asks **every** operator, takes some seconds and says:
   - `errors` and `warnings`, with the lines of a shader that does not compile; `small_images`: images that probably have no source;
   - `network_is_the_program`: false means that something was not sent;
   - `not_in_the_program`: operators in your boxes that you did not make, such as the torus in a new Geometry COMP. They render too;
   - `outputs`, whether the image `moves`; `signals` that `move`, `stand_still` or are `only_zero`. Constants stand still rightly. A clock or an image that should move
     and does not, or a source that is only zero, is the first thing to repair, before any work on the look.
   Do not say "no errors" after looking at a few operators.
2. Go through the points of section 1, one by one, with the means that shows it:
   - values: `tdl observe NAME --cook --samples 4`, several times, with input and without it. A value that never moves is a finding. A signal that lasts one frame is
     missed by eyes and by samples; hold it with a Lag CHOP.
   - images: `tdl observe out1 --cook --preview .tdl/look.jpg`, up to 1280x720, and open the file. The preview has the size of the operator. Look at several moments, compare
     with the points, improve the weakest one, and look again. Numbers about brightness do not tell whether an image is right.
   - time: `tdl observe` gives the last CPU time of an operator. Frame rate and graphics card show only in the Performance Monitor of TouchDesigner (Alt+Y).
3. **The real source first.** Look early whether it delivers anything. If it is silent or empty, tell the user at once, not only at the end, and go on with a test
   signal of known size (a sine or a pulse between 0 and 1; no random walk, which grows without limit). A value that is far too large can stay in a feedback loop
   as infinity: limit what goes into one. Remove the test signal afterwards.
4. **What you cannot perceive or reach, say so early and ask the user:** an image without a tool that opens images, sound in the room, devices, the frame rate.

At the end report which points are reached, which are not, and which nobody has checked.

## 8. When something is in the way

- Solve the task in the project. If the language lacks something, say so and ask. Do not change the compiler on the side.
- `tdl doctor` names what is wrong with the connection. `tdl explain CODE` explains an error.
- Conflicts on every component, or `E712`, after the bridge or TouchDesigner was started again: a new session, not real conflicts. Check that the operators are still
  there, then `tdl sync adopt --confirm-session SESSION` (`tdl doctor` names it).
- A component that `tdl` does not remove holds something that may be the work of a person; after reopening also its first contents, such as a torus. Never work around it: ask the user to delete or move it.
- A parameter that you take out of the program goes back to its default with the next `send`, unless a person changed it. `(keep-observed)` leaves it as it is.
- Changes made by hand in TouchDesigner are kept. Changed on both sides is a conflict: ask, then `tdl sync resolve ADDRESS source|live`.
- An operator that somebody put between yours stays; the plan notes it. Do not fight it: read it with `(external "mine" CHOP)` or leave it alone.
- Existing work of the user becomes part of the program only if they ask: `tdl snapshot --adopt NAME --out .tdl/live.json`, `tdl import`, bring the source in, `tdl plan --adopt NAME`, show them the plan,
  then `tdl send --adopt NAME --approve ...`. `:id` is the identity of an operator, `:named` only its name in TouchDesigner; keep both when you rewrite code.
- After a lost reply (exit 5) `tdl recover` first. Never send again blindly.

## 9. Rules

- The component `root` belongs to this project; everything else in TouchDesigner belongs to the user. Try ideas in a project with its own `id` and `root`.
- Deletions (`delete:`), resets (`state:`, `reset:`) and taking over a parameter that a person made (`adopt:`) need an approval: `tdl send --approve TOKEN`, with the tokens that `send` names. Name them to the user first; work done by hand inside is lost.
- The user commits.
- A new project: `tdl new DIR URL`, run by the user. `tdl new .` in a project brings this text up to date. One root per project.
