# Murmur: particles that you can touch

![A dark ring sheds threads of light](preview.jpg)

Particles leave a slowly turning ring, drift in a curling wind and draw threads of light. Press the mouse and they gather around it.

![The threads gather where the mouse is pressed](pressed.jpg)

**It shows:** a native particle loop (Particle POP, Force Radial POP, Noise POP), procedural geometry, a material shared by two objects, a panel that takes the mouse, controls that drive nested parts, and a program in four modules.

## Run it

Set `url` in `tdl.toml`, and `catalog` if your build is not the default. Then in this directory:

```sh
tdl check
tdl send
tdl verify
```

Open the viewer of `/project1/particles/murmur` (right click, *View...*) and press the mouse. Without a viewer or window the simulation stands still, because nothing asks for a picture.

```sh
tdl observe out1 --cook --preview look.jpg
tdl observe out1 --preview move.jpg --frames 6 --every 0.5
tdl observe out1 --rate 5                          # with the viewer open: near the frame rate of the project
tdl observe out1 --with murmur#Wind=4 --settle 4 --preview storm.jpg
```

## How it is built

| File | Component | What to change there |
|---|---|---|
| `src/main.tdl` | `murmur` | the public controls, the mouse, how the parts are connected |
| `src/ring.tdl` | `murmur/ring` | the shape that sheds the particles |
| `src/swarm.tdl` | `murmur/dust` | forces, life, the look of the threads |
| `src/stage.tdl` | `murmur/picture` | materials, light, camera, glow |

`murmur` is one component to copy into another project. Its picture leaves at the output connector, and `image_out` is that of the whole project.

## Experiment

- **By hand:** *Wind* to 4 and *Grip* below 0, so that the mouse pushes. *Cold* and *Warm* for another mood.
- **In a part:** *Tail* and *Life* of `dust`, *Bend* of `ring`.
- **In the program:** replace `hoop` in `ring.tdl` by a `td/spherePOP` or a `td/textPOP`. Put a force of your own between `slowed` and `blown` in `swarm.tdl`.
