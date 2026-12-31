# Ridges: a landscape made of sound

![Lines of sound run towards a sun](preview.jpg)

Every moment of sound becomes a ridge that travels away from you. Low tones stand as walls at both sides, high ones run through the valley, and the bass lifts the sun.

**It shows:** a real audio input that has a stand-in, native analysis without plugins, a bus that several parts consult with `direct`, one component used for four voices, three bands and two grids, and a feedback loop.

## Run it

Set `url` in `tdl.toml`, and `catalog` if your build is not the default. Then in this directory:

```sh
tdl check
tdl send
tdl verify
```

Open the viewer of `/project1/audio_reactive/out1`. With nothing connected the piece plays a rhythm of its own, which you see and do not hear.

**Your sound:** connect an Audio Device In CHOP or an Audio File In CHOP to the input of `/project1/audio_reactive`. The rhythm stops being used at once.

```sh
tdl observe out1 --cook --preview look.jpg
tdl observe out1 --preview move.jpg --frames 6 --every 0.25
tdl observe ridges/heard/bus --samples 1           # low, mid and high, from 0 to 1
tdl observe out1 --rate 5                          # with the viewer open: near the frame rate of the project
```

## How it is built

| File | Component | What to change there |
|---|---|---|
| `src/main.tdl` | `ridges` | the public controls, input and output |
| `src/rhythm.tdl` | `rhythm` | the stand-in for music |
| `src/listen.tdl` | `ridges/heard` | bands, how fast they rise and fall, the spectrum |
| `src/terrain.tdl` | `ridges/land` | how sound turns into land |
| `src/stage.tdl` | `ridges/picture` | camera, sun, glow |

`listen` is the only part that knows about sound, and `terrain` and `stage` would take any other bus. `ridges` is one component to copy: sound in, picture out.

## Experiment

- **By hand:** *Height* and *Pulse* of `ridges`; *Above* and *Tilt* of `ridges/picture` for a flight over the land.
- **In a part:** *Fall* of `ridges/heard/low`. At 0 the sun jumps, at 1 it floats.
- **In the program:** add a fourth band to `bands` in `listen.tdl`. It gets a component and a channel on the bus by itself. Let it move something in `stage.tdl`.
