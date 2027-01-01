---
name: tdl
description: Build, edit and verify artist-editable TouchDesigner networks from TDL project sources using the installed tdl CLI and bridge. Use for TDL projects with tdl.toml or .tdl files.
---

# Build for the artist who opens the network tomorrow

Deliver reproducible sources and a live network an artist can understand, play and change. Keep reviews read-only and offline requests offline. For a build, take the work through deployment and inspection when permitted and reachable.

## Start with the brief

Read `tdl.toml`, the entry point and relevant project notes. Identify the public COMP, its real inputs and outputs, the main artistic gesture and two edits an artist should be able to make. Design for those edits: they must work in the network without touching implementation code. For a small change, focus on the requested behavior and what must stay unchanged.

Check the project's available custom operators and extensions before choosing an implementation. Look for existing capabilities that directly address the task, especially audio analysis, simulation, tracking and rendering. Inspect only relevant operators through the CLI. Prefer suitable existing operators over rebuilding their functionality from lower-level primitives or custom code.

Use the installed CLI from the project directory. Preserve stable IDs and existing work. Keep changes inside the configured target.

- Look up a form, keyword or diagnostic with `tdl explain component`, `tdl explain :under` or `tdl explain E410`. Substitute the actual term.
- Discover operators with `tdl schema find WORD`. Compare with `tdl schema show CLASS CLASS` and check one parameter with `tdl schema inspect CLASS PARAMETER`.
- Use `tdl COMMAND --help` for installed options. If a missing fact affects the design, check just that fact on the connected build when permitted.

Avoid compiler sources, raw catalogs and bulk documentation dumps. Investigate unresolved facts only when they affect correctness, safety or the requested result. Stop researching once you can make and verify the next decision.

## Establish the public interface early

Build the shortest working path from real input to public output. Check the hardest assumption before adding detail.

- For a reusable piece, deliver one named, copyable COMP. Keep installation wiring, players, windows and diagnostic probes in the surrounding wrapper.
- Give replaceable signals physical inputs and expose usable output connectors on the public COMP. Check them from its parent. A logical result or an internal Null alone does not establish a physical port.
- Keep performance controls on the public COMP, grouped by artistic purpose, with useful defaults, ranges and units. Give an independent subsystem its own controls where someone would tune it alone. Do not turn the root into a flat list of every internal setting.
- For interactive work, receive input on the public viewer or the intended presentation surface. Test it from outside the component, including coordinate mapping and release behavior where relevant.

## Make the flow visible

Before wiring a substantial piece, sketch the main path in operator names. Decide which signals travel along it and which controls several stages only consult. Build that path first. An artist opening the public COMP should see where the input goes, what transforms it and where the result leaves.

Group what changes together. Keep simple chains together. Give independently editable stages clear interfaces and their own source modules. Keep callbacks, tables, state and helper operators inside the stage that owns them. Put shared data at the nearest common owner. Keep the entry point short. Check the live hierarchy as well as the files.

Use stable, purposeful names for stages, signals and controls. Give an `:id` where the inferred name would be unclear, and always where the `let` name has a hyphen: without it the network shows a name such as `low_pass_cfceca`. In a `for`, name each component with `:named`, `(with (creature row) :named row)`; an `:id` there still gives such a name. End a shared chain with a named result such as `bus`, `places` or `picture`.

Comments in TDL become notes in the network. Explain decisions or relationships the wires cannot show. Skip captions that repeat a COMP name.

| Intent | TDL | What the artist sees |
|---|---|---|
| Transform a signal or pass it between stages | `:inputs [x]`, `(channel x 0)` or `(ref x)` as appropriate | Normal routing, including connectors where needed |
| Consult a shared source deep inside the same piece | A named Select with `(direct x)` in its operator parameter | A relative path without pass-through connectors |
| Edit the same value from either parameter | `(bind speed)` | Two-way control |
| Follow a value in one direction | `:amp reach` or `(td-expr F32 :body (* reach 2.0))` | A driven parameter |

Wire the main flow, including parallel branches, and every replaceable input a reusable part needs from outside. Keep ordinary one-border connections wired. For a shared read-only signal, prefer a local Select when readers are two or more COMP boundaries below the source or five or more components consult it. Count consumers before wiring. A signal can feed the next stage by wire while other stages consult it locally.

Pass the source to the consuming function. Select the channels it needs once per network, e.g. `(td/selectCHOP :id "rhythm" :chops (direct score) :channames "kick pulse")`. Read that Select through `:reads {:r (ref rhythm)}`. Keep the source inside the smallest unit that must remain copyable. Never use `direct` to bypass public inputs, hide the main flow or reach outside the piece.

Controls are in scope throughout their component body. Bind only when edits should propagate both ways. Give a function-built part local controls and set them with `with`, or use a macro for lexical access. Avoid routing simple controls through a Constant CHOP solely to pass them around.

## Choose an editable implementation

Treat the TouchDesigner network as the primary place where the artist shapes the work. Use custom code for individual algorithms within it.

- Keep shape, distribution, motion, camera, lighting and materials independently accessible where relevant. Prefer POPs for editable geometry and use a SOP where no POP does the job. Use instancing for repeated shapes. Put hand-placed parts in a Table DAT or POPs.
- Prefer native operators for geometry generation, attribute manipulation, deformation, routing and composition. Use TDL functions and macros for repeated structures and mathematical patterns that should remain editable as nodes. If a long Math Mix block or expression becomes opaque, try a clearer native decomposition first.
- Use GLSL or Python for a specific algorithm when a native network would be hard to understand or too expensive to run. Count GLSL POPs as custom code in this decision. Keep code in source files with named inputs and outputs. Briefly explain consequential choices.
- Before writing code, consider what the artist would lose the ability to inspect, replace or modify visually. Keep independent stages, routing and artistic choices in the network. For example, if an artist should be able to replace one of several forms, expose each form as a branch and select or blend them in the graph. A shared simulation can still use a shader.
- Give each piece of state, every position and all shared code or data one owner, and refer to it instead of copying it. If a script needs the place of an object, feed it by a channel instead of repeating the numbers. Make timing, initialization, feedback and reset explicit. Consider Timer, Count, Trigger, Logic, Speed, Lag, Switch, Lookup and tables for simple behavior.
- For complex decisions, separate independent responsibilities such as musical analysis, choreography and camera direction. A Script CHOP should read the signals it needs and publish named channels. Avoid writing managed parameters from callbacks. Make failures visible and define recovery for persistent state.
- Let the intended output drive cooking. Share expensive results. Render soft or background images below output resolution. Avoid forced cooks, always-cooking sinks and GPU readbacks used only to keep a hidden picture alive. For a targeted inspection use `tdl observe NAME --cook`. For a presentation window, put a Window COMP in the wrapper and use `tdl pulse` with its declared `:winopen (pulse)` when needed.

## Review the network before sending

For substantial builds, start with `tdl build --emit shape`. It summarizes operator and wire counts per network, sorted by wire count. Filter `tdl build --emit native` locally for the relevant networks, names and parameters. Keep large graph dumps out of the conversation.

Trace the main path through the public COMP and the busiest subnet. Check which sources feed many stages and what enters the busiest component. If the same controls cross several stages, review the wiring rule above. If callbacks and tables crowd the main path, move them to their owner. Keep meaningful parallel inputs. A high wire count alone is no reason to split a network.

Check for misleading names, redundant wrappers and wires that run backwards or through unrelated stages. Fix structural causes in the source. Preserve artist layout and report placement limits instead of adding relay nodes to steer the layout.

Review custom code against the two intended edits. Check that an artist can replace a major element or insert an operation between meaningful stages without rewriting a shader or script. Move any logic that blocks those edits into the network.

## Apply and verify

1. For live work, confirm the target with `tdl doctor` and inspect the existing deployment. Run `tdl check`, review relevant diagnostics and require both `ok` and `can_be_sent` before deployment.
2. Review a fresh `tdl plan` before `tdl send`. Preserve manual edits, connections and state. Use `--approve` only within the user's authorization. A helper script may approve `delete:` and `state:` for operators this program made; leave `load:`, `adopt:` and `reset:` to the user. Leave `auto_approve` in `tdl.toml` to the user too, and never write a script that approves every requested token. Never bypass conflicts or missing approvals. After partial or uncertain application, stop writes and reconcile with `tdl status` and `tdl recover` before retrying.
3. Run `tdl verify`. Open the actual output. Inspect representative moments and transitions. To look at another camera or section, use `tdl observe main/out --with main/stage#Shot=face --settle 1 --cook --preview look.jpg` instead of editing the program and sending it; built-up state such as feedback does not return. For motion add `--frames 8 --every 0.5`, and for the real update rate use `tdl observe NAME --rate 5` with the output open, instead of scripts of your own. Exercise the main gesture through the intended interface. For audio, trace one audible event through analysis to visible behavior. If it fails, find the first incorrect signal and repeat the same check after fixing it.
4. Inspect the public COMP from its parent. Verify connectors, controls, the two intended edits and copyability. For substantial builds, look inside the public COMP and the busiest subnet using the editor or available positions and wires. Check that the main path reads clearly and shared signals are easy to locate. If only topology is available, say so. Skip building custom inspection tools.
5. Remove temporary probes and always-cooking sinks used for inspection. Verify the final version and review `tdl plan` for unintended overrides. Measure real-time output updates under normal presentation demand with editor viewers closed where possible. Check startup and recovery when relevant. Application FPS alone can hide a frozen picture.

Keep verification proportional to the change. Avoid polling a live show or repeating checks that provide no new evidence.

## Common pitfalls

- Confirm external paths from project notes or the target. A missing external operator can pass local checks and fail at send with E731.
- GLSL MAT attribute type menu names can vary by build. Check accepted values such as `float3` before assuming `vec3` is valid.
- In Math Mix POP, keep scratch attribute dimensions consistent. Use a new name when moving from a scalar to a vector.
- Lookup CHOP takes the index on its first input and the table on its second. With one index and several table channels set `:chanmatch "onetomany"`. `tdl check` does not notice either mistake.
- `tdl` reads a parameter that a script changed as a manual edit. Let scripts publish channels instead.
- Read channels by name, `(channel look "r")`. An index breaks when the order changes.
- Avoid `absTime.seconds` in scripts that run for long. Use an LFO or Timer CHOP as the clock. A Speed CHOP adds up its input and stands still without one.
- A hidden output can stop cooking. Confirm normal presentation demand before diagnosing a frozen frame.

## Report

Say where the public COMP lives, how to use it, where to make the intended edits, what you observed and what remains unverified. Distinguish real interaction from simulation and inference.

## Reference example

This example shows a wired audio input, a shared bus, a local Select and a bound control. Adapt the routing and external path to the project.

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
