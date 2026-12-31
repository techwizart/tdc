# One component, three settings

Three channel strips share one design. What differs stands where each is made, and a desk around them has the two knobs that a person needs. It works with slow control signals, so there is something to see and nothing to hear.

**It shows:** a function that makes a component, `with` for the values of one instance, controls that drive nested controls, `bind` between two components, a sequence that grows, and a typed expression that reads a control from outside.

```sh
tdl check
tdl send
tdl observe desk                                   # where the knobs stand
tdl observe meter --cook --samples 1
tdl observe meter --with desk#Master=0.2           # another setting for one look
```

Wires in `/project1/mixer`: three sources, `desk`, `meter`. Open `desk` and then a strip, and look at its pages *Mix* and *Tone*.

**Try:**

- **By hand:** *Master* of the desk moves `bass`, and `sparkle` follows it through its `bind`. *Mute* of a strip belongs to you, because no program names it.
- **In the program:** a fourth strip. Write `(with (strip slow) ...)` and add it to `sum`.
- **The design:** another operator between `low` and `high`. All strips get it, and your knobs stay where they are.
