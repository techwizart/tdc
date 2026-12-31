# A signal drives a picture

The shortest way from a CHOP to a TOP: an oscillator, smoothed, sets the brightness of a color. It needs no audio device.

**It shows:** wires inside one family, and `(channel smooth 0)` on a parameter, which leads from one family to another.

```sh
tdl check
tdl send
tdl observe result --cook --preview look.jpg
tdl observe smooth --cook --samples 4
```

The picture in `/project1/tdl_visual/result` goes from black to orange once a second.

**Try:**

- `:lag2` of `smooth` to `1.0`: the light falls more slowly than it rises.
- Another image in the place of `image`, for example `(td/noiseTOP :id "image")`. An operator cannot change its class under one name, so call it `clouds`.
- A real sound: [audio-reactive](../audio-reactive/).
