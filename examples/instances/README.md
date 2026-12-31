# Thousands of objects, one shape

![A field of boxes with waves](preview.jpg)

4,096 boxes move as waves. TouchDesigner calculates one box, and the graphics card repeats it for every sample of a CHOP.

**It shows:** native instancing, channels made to measure, controls on the component of the project itself, and a second program in the same project.

```sh
tdl check
tdl send
tdl observe out1 --cook --preview look.jpg
tdl observe out1 --rate 5                          # with the viewer of out1 open
tdl observe out1 --with .#Height=1.5 --cook --preview high.jpg
```

`src/pixels.tdl` draws 4,096 spheres from the pixels of an image instead. It takes the place of the boxes, so give it a `root` of its own: copy the directory, change `root` and `id` in `tdl.toml` and set `main = "src/pixels.tdl"`.

**Try:**

- **By hand:** *Height*, *Size* and *Tint* of `/project1/instances`.
- **In the program:** `:numcycles` of `wave` and `light` together. 64 makes straight waves, 67 slanted ones.
- Another shape in the place of `box`, for example a `td/tubePOP`. Keep its flags: without `:render` nothing is drawn.
