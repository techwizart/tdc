# Three operators

The smallest project with a real TouchDesigner: a constant, a gain and a result. Use it to see whether the connection works, before you blame a program.

```sh
tdl doctor
tdl send
tdl observe result1 --cook --samples 1
```

`result1` in `/project1/tdl_sandbox` shows `0.5`. Send again: `nothing to do`.

**Try:** change `:gain` in `src/main.tdl` and send. Then move the same knob in TouchDesigner and run `tdl plan`. What happens there is the subject of [sync](../sync/).

`scripts/bridge-smoke.sh` in the repository uses this project too.
