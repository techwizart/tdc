# Five rings from one line each

![Five colored rings](preview.jpg)

Five rings pulse from the inside out. Each is a component with its own sliders, and in the program each is one line: `(ring clock 0.24 0.6 0.80 0.30 0.80)`.

**It shows:** a macro that gives a name to a pattern, controls on every copy, expressions that read other operators, and one clock for all.

```sh
tdl check
tdl send
tdl observe out1 --cook --preview look.jpg --frames 4 --every 0.5
tdl observe out1 --rate 5                          # with the viewer of out1 open
```

**Try:**

- **By hand:** *Strength* of `ring3` to 0 and *Radius* of `ring5` to 0.3. Then change a color in the program and send: your sliders stay.
- **In the program:** a sixth ring. One line, and its name in the list of `picture`.
- **The pattern:** the numbers in `envelope`, the shape of the pulse. All rings change at once.
- `tdl explain main/ring3 --field Radius` says which line a value comes from.

A macro is right here, because the controls of a ring have to be in scope in the whole pattern. Where a part has a clear input and output, a function is simpler: see [mixer](../mixer/).
