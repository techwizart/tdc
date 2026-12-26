# A TouchDesigner project, written in tdl

The network is described as text in `src/main.tdl`. The command `tdl` compares it with a running TouchDesigner and sends the difference.

- **First read all of `.agents/skills/tdl/SKILL.md`.** It has the design rules and the steps. Do not guess from memory.
- Read the two files beside it only when they matter, and then only the section that you need: `LANGUAGE.md` before you write syntax that you do not know,
  `REFERENCE.md` for custom code, timing, live measurements, recovery and permissions. Everything else is in `tdl --help`. Do not add other directories to the session.
- TouchDesigner may run on **another computer** and is reached through a bridge at the `url` in `tdl.toml`. Do not search for an installation, and do not
  write `.toe`, `.tox` or Python files instead. `tdl doctor` shows whether the connection works.
- "Make something in TouchDesigner" means: write it in `src/main.tdl`, check it, send it with `tdl send` to the component `root` of `tdl.toml`, and look
  at the result. Everything else in the TouchDesigner project belongs to the user. Ask before anything is deleted.
