# A panel to draw on

![A stroke over a torus](preview.jpg)

Press *Edit* and draw with the left button. While Edit is off, a pressed mouse turns the scene behind the drawing.

**It shows:** a panel that takes the mouse, the module `tdl.panel` that comes with `tdl`, a drawing that lives in a feedback loop, a choice that switches operators, and a shader from a file where no operator does the job.

```sh
tdl check
tdl send
tdl verify
```

The first `verify` after the first `send` may name an error in `hand_stroke`. It comes from the very first frame, in which there is no last place of the mouse yet. Run it again.

Open the viewer of `/project1/paint/easel` (right click, *View...*). Tool, radius, color and *Clear* are parameters of `easel` on the page *Paint*.

**Try:**

- **By hand:** paint, then *Tool* to `soften` and go over the edges.
- **In the program:** `:size` of `blurred`, the strength of softening. `tdl send` keeps the drawing, or asks for `state:` before a change that could clear it.
- **The shader:** `shaders/line.frag` draws the brush and its preview. After a mistake in it `tdl verify` names the line.

The drawing is not saved in the project file. More about panels: [Interactive components](../../docs/USAGE.md#language).
