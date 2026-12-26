# TDL operational reference

Look up a section when needed. See [LANGUAGE.md](LANGUAGE.md) for patch structure and [SKILL.md](SKILL.md) for the workflow.

## Operator lookup and build differences

| Family | For |
|---|---|
| CHOP | numbers over time: control, animation, audio, devices, timing, logic |
| TOP | images: generate, video, mix, filter, color, feedback |
| POP | geometry on the graphics card: many points or copies, particles, deformation. SOP: the same on the processor, small or needed elsewhere |
| MAT, COMP | surfaces, scenes with camera and light, instances, panels, structure |
| DAT | text, tables, protocols, web, scripts |

Check the selected target in `tdl.toml`. Use `tdl schema find WORD [FAMILY]` to discover candidates and `tdl schema show CLASS CLASS` for a batch. Use `tdl schema inspect CLASS PARAMETER` to check units, menu tokens and parameter names. Distinguish a missing fact from an unsupported parameter. For a version mismatch use `tdl doctor` and `tdl schema list` before changing a catalog.

If a local description lacks a decisive fact, inspect that parameter. For a missing built-in fact, `tdl schema learn CLASS` queries the connected build. Use only when needed and authorized. Ask before approving `create:` or persisting shared facts with `--write`. Keep uncertainty explicit when offline. Use external research only when requested or genuinely needed.

A plugin is an operator too: `tdl schema learn --list` shows what is installed,
`tdl schema learn NAME` makes it usable; keep `custom-operators.json` with the project.

A `.tox` in the project works the same way after `tdl schema learn FILE.tox`. It may run code: ask the person before you approve `load:`.

## Timing, interaction and cooking

- Trace demand from real consumers, including viewers, outputs and references. Keep static branches independent of clocks. Share expensive results when consumers need the same data. Check whether a diagnostic viewer or forced cook is keeping an otherwise idle branch alive.
- Compute at the lowest necessary frequency. Initialize static data once when possible. Recalculate configuration on change, capture a discrete event once, update global motion per frame, and reserve point, vertex or pixel work for quantities that vary there. Keep bulk data on the GPU when practical. Avoid readback and re-upload loops.
- Distinguish press, hold, drag and release. For a discrete event capture the position and relevant state on the edge. For dragging follow the current pointer. Map panel coordinates through fit, crop, aspect and camera transforms. Check misses, corners, repeated input and motion after release. A hit test must not depend cyclically on the effect it triggers.
- Give each stateful stage an initial condition, a time basis and a reset policy. Separate seconds, frames and samples. Integrate variable rates to avoid phase jumps. For simulation, use elapsed time with a stable bounded step where supported, or explicitly design for a fixed cook rate and disclose the assumption. Account for pauses, dropped frames and multiple inputs. Keep feedback bounded.
- Separate simulation, rendering and preview resolutions. Choose suitable precision for intermediate values, especially signed data and feedback. At 60 fps the frame budget is about 16.7 ms. Measure the delivered scene under load before reducing quality. A smaller graph can still cost more to cook.


## Custom code

Before adding code, identify which part of a native network it replaces and why. Keep ordinary controls visible and localize the specialized operation. Never run untrusted scripts or components without permission.

Text and tables that are no code go in with `:content`: `(td/tableDAT :id "steps" :content [["name" "value"] ["a" "1"]])`. Callbacks of an Execute DAT the same way, from a
file: `(td/chopexecuteDAT ... :content (asset "py/watch.py"))`. `(opaque :expression "math.sin({a}[0])" :reads {:a (ref a)})` holds any Python that `td-expr` cannot say; `{a}` becomes the operator. `(export (channel a "tx"))` exports a channel. `(pulse)` only declares an event; `tdl pulse OPERATOR PARAMETER` presses it.

Keep code in project assets with a small, explicit interface. Pass shared controls through uniforms or channels. Derive dimensions from the actual input where possible. State units and packing at boundaries. Keep mathematical expressions pure. Use callbacks for deliberate events, never as hidden per-frame graph builders. Do not put test clicks, writes or other side effects in parameter expressions.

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
                        {:name "uTint" :valuex (get tint :r) :valuey (get tint :g) :valuez (get tint :b)}])
          out (td/nullTOP :id "out1" :inputs [image])
          image-out (td/outTOP :id "image_out" :inputs [out])]
      (outputs :image out))))
```

- In the shader: `uniform float uAmount;` for each uniform, `out vec4 fragColor;`, `vUV.st`, `texture(sTD2DInputs[0], vUV.st)`, the size `uTDOutputInfo.res.zw`, and
  `fragColor = TDOutputSwizzle(color);`. Pixels of a data image: `texelFetch(sTD2DInputs[1], ivec2(i, 0), 0)`.
- TouchDesigner compiles the shader, and `tdl verify` names each error with file and line. Start with a small shader that works, and grow it in steps. After a change
  the first image may be black briefly. Look again after two or three seconds.
- Other operators name their code in another parameter: compute shader `:mode "compute" :computedat`, GLSL POP `:computedat` (**without** `uniform` lines, TouchDesigner adds them),
  GLSL MAT `:pdat` and `:vdat`, Script operators `:callbacks`. Execute DATs hold their callbacks themselves, with `:content`.

## Live verification and measurements

1. Run `tdl verify` after the first send, after significant changes and on the final graph. Inspect errors, warnings, shader diagnostics, `small_images`, unexpected operators, output sizes and signals. Investigate `network_is_the_program` when false. Even when true, inspect effective overrides and compare the live result to the brief.
2. Check the real source, an intermediate result and the final output. Use `tdl observe NAME --cook --samples 4` for targeted inspection. A short event can fall between observations. Inspect the response or capture the event with a temporary probe. Do not leave debugging machinery on the delivery path.
3. Inspect several actual frames. `tdl observe out1 --cook --preview .tdl/look.jpg` works within the preview limit of 1280×720. For larger outputs use a smaller branch. Inspect the live render and final output dimensions separately. A window or upscaled preview cannot establish native resolution. Check the root connector using the live network or snapshot when available.
4. Exercise representative controls at rest, in motion and at useful extremes. For interactive work test the real input path, including a second event before the first settles. Synthetic stimulation of a downstream control tests only that stage. Restore the intended settings.
5. For a frame-rate target, measure normal playback at delivery resolution with an active consumer. After warm-up, record elapsed time, frame rate and drops over a representative interval including interaction. Use existing telemetry, a Perform CHOP or Performance Monitor where available. Forced samples and per-operator CPU times cannot establish sustained FPS or GPU cost.
6. Remove temporary overrides, test drivers and diagnostic changes you introduced. Preserve user edits. Recheck after cleanup. A fresh `tdl plan` should show no unexpected mutations. Inspect unexplained differences before another send. Do not reset a running simulation just to test redeployment.

Report the usable output and controls, observed results and any untested requirements. For custom code give the reason for each distinct use. When measurements are unavailable say so. Avoid claiming that a compile, read-back or screenshot proves interaction or performance.

For an edit, compare control values and connections before and after. A stable handle is evidence of operator identity only. For an event check the real panel as well as its downstream response. Arrange cleanup of probes in advance or use an isolated test project.

## Recovery and ownership

- Solve the task in the project. If the language lacks something, say so and ask. Do not change the compiler on the side.
- `tdl doctor` names what is wrong with the connection. `tdl explain CODE` explains an error.
- For E712 check session and identities with `tdl doctor` and the live graph. A restart can change handles. Confirm the same intended project and operators before `tdl sync adopt --confirm-session SESSION`. Investigate replacements separately.
- A component that `tdl` does not remove holds something that may be the work of a person; after reopening also its first contents, such as a torus. Never work around it: ask the user to delete or move it.
- A parameter that you take out of the program goes back to its default with the next `send`, unless a person changed it. `(keep-observed)` leaves it as it is.
- Changes made by hand in TouchDesigner are kept. Changed on both sides is a conflict: ask, then `tdl sync resolve ADDRESS source|live`.
- An operator that somebody put between yours stays; the plan notes it. Do not fight it: read it with `(external "mine" CHOP)` or leave it alone.
- Existing work of the user becomes part of the program only if they ask: `tdl snapshot --adopt NAME --out .tdl/live.json`, `tdl import`, bring the source in, `tdl plan --adopt NAME`, show them the plan,
  then `tdl send --adopt NAME --approve ...`. `:id` is the identity of an operator, `:named` only its name in TouchDesigner; keep both when you rewrite code.
- For an unknown outcome use `tdl recover` before another write. For confirmed partial application inspect the failed operation, correct the cause and review the next plan against live values. Newly created operators may still hold host-generated values. Check unrequested overrides, including resolution, references and transforms. Preserve uncertain edits and resolve their ownership before releasing anything. Never delete the base or reset the project as a shortcut.

## Permissions and project setup

- The component `root` belongs to this project; everything else in TouchDesigner belongs to the user. Try ideas in a project with its own `id` and `root`.
- Deletions (`delete:`), resets (`state:`, `reset:`) and taking over a parameter that a person made (`adopt:`) need an approval: `tdl send --approve TOKEN`, with the tokens that `send` names. Name them to the user first; work done by hand inside is lost.
- The user commits.
- A new project: `tdl new DIR URL`, run by the user. `tdl new .` in a project refreshes all three files once the CLI supports the split guides. One root per project.
