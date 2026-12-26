# TDL language guide

Use the sections relevant to the patch. For project workflow see [SKILL.md](SKILL.md).

## Complete visual patch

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
          out (td/nullTOP :id "out1" :inputs [shape])
          image-out (td/outTOP :id "image_out" :inputs [out])]
      (outputs :image out))))
```

The logical result points at the Null TOP. The Out TOP exposes the same signal as a physical connector. Feed a window or a smaller preview independently from that signal.

## Operators, expressions and components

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

The outer project component accepts a controls list only in this version. Set class, built-in parameters and flags on nested components. For a clickable surface use an internal Container COMP and identify it to the user. A displayed image alone does not route panel events.

## Time, instancing and pointer input

- A clock that counts seconds is a Speed CHOP with a Constant CHOP of 1 as its **input**. Without the input it stands still.
- Many equal objects in a scene: instances of one Geometry COMP, not copies. `:instancing true :instancecountmode "oplength" :instanceop (ref places) :instancetx "tx"
  :instancety "ty" :instancetz "tz"` draws the shape once for every sample of a CHOP, pixel of an image or point. Heed W321 and W322.
- `check` lists under `runtime_facts` what only TouchDesigner can tell, for example a parameter whose mode you did not set. Set the mode if you mean it.
- `:camera`, `:geometry`, `:lights` and similar take several: `:lights [(ref key) (ref fill)]`.
- Something that people use with the mouse: `(use tdl.panel :as mouse)`, then `(mouse/pointer (ref glass) (ref size) mode "best")` gives place, stroke and dragging as channels
  on the picture. `glass` is a transparent Container COMP above the one that shows the picture. Feedback loops need an image as input, which gives the size.

## Macros and modules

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

## Controls and reusable interfaces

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

## Wires, feedback and external connections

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

