# TouchDesigner bridge: setup and use

`tdl` talks to a small component inside TouchDesigner, usually on another computer: plain HTTP, one port, no login, no
settings file, no extra program. TouchDesigner keeps running when the other computer is away.

**Who can use it.** The bridge accepts any operator, any expression and any file path, so **whoever reaches the port can run code on the
Windows machine**. Nothing is encrypted. Use it only in a home network that you trust, keep the firewall rule of section 1 limited to the
computer with `tdl`, and switch the token on (appendix A) if other people or devices share the network.

## 1. Once on Windows

1. Copy the directory `bridge/` to Windows, for example to `C:\tdl\bridge`.
2. In TouchDesigner open the Textport (Alt+T):

   ```python
   import sys; sys.path.insert(0, r'C:\tdl')
   from bridge import install
   install.install()
   ```

   It prints the address, for example `http://192.168.1.100:9876/mcp`. Save the project to keep the bridge.
3. Firewall, PowerShell as administrator. The first address is the computer with `tdl`, the second is this machine. Not needed when both are the same:

   ```powershell
   powershell -ExecutionPolicy Bypass -File C:\tdl\bridge\windows\firewall.ps1 -Action Create -Laptop 192.168.1.101 -Address 192.168.1.100 -Port 9876
   ```

   If Windows asks whether TouchDesigner may use the network, choose Cancel: "Allow" adds a rule for every computer. Cancel can add a
   Block rule, which wins; `-Action Inspect` lists such rules.

### Settings

The component `/tdl_bridge` has a page **Bridge**. A change takes effect at once.

| Parameter | Default | Meaning |
|---|---|---|
| `Active` | on | Listen or not |
| `Address` | empty | Empty: the private address of this computer. Fill it in when there are several networks or a VPN |
| `Port` | 9876 | |
| `Tokenenv` | empty | Name of an environment variable with a shared token. Empty: no token |

### Your own .tox

`install.export_tox(r'C:\tdl\tdl_bridge.tox')` saves the component with its present values. Dragged into a project, it starts by itself,
in any place outside the managed component. To build a component of your own around it, keep the DATs (`src_*`, `boot`, `callbacks`,
`watch`) and add custom parameters with the names above; a parameter that is missing has its default. The values may be expressions.

## 2. Once on the computer with `tdl`

Get `tdl` as described in the [README](../README.md).

Make a project with the address that the bridge printed:

```sh
tdl new my-visuals http://192.168.1.100:9876/mcp
```

Its component `/project1/my_visuals` does not have to exist: the first `tdl send` creates it. Another place: change `root` in `tdl.toml` before that. Use the
printed address also when `tdl` and TouchDesigner run on the same computer, because the bridge listens only there, not on `127.0.0.1`.

**Use the bridge that comes with your `tdl`.** Both speak one version of the protocol, and another one is refused with E702. `install.install()` is also the update.

An older bridge with the same protocol goes on working. What it cannot do is said where it matters: smaller pictures of large images and errors in callbacks need 3.2.0, `tdl observe --with` needs 3.3.0, `--frames` and `--rate` need 3.4.0.

**State of another version.** `tdl` reads only files of its own format. If it refuses `.tdl/sessions/TARGET/base.json`, delete that file. `tdl plan --adopt '*'` then lists every place where the
network differs from the program, also what people changed by hand. Sending makes these places what the program says, so bring what should stay into the program first, then run
`tdl send --adopt '*'` with the approvals that it names. No operator is made again. For `custom-operators.json` run `tdl schema learn` again, for `tdl.lock` run `tdl lock`.

## 3. First run

```sh
cd my-visuals
tdl doctor      # every check names its repair
tdl send
tdl verify
```

For work on the bridge itself: `scripts/bridge-smoke.sh` creates three operators in an empty component, repeats a request and loses a reply. `scripts/windows-conformance.py` runs a longer check with about ten manual actions and writes `conformance-report.json`;
`--visual --project examples/audio-visual` sends a small audio-like visual.

**Components, checked as a whole.** Open a new, empty TouchDesigner project with the bridge, then on the computer with `tdl`, in the tdc repository:

```sh
scripts/windows-conformance.py --components http://192.168.1.100:9876/mcp
```

It works in `/project1/tdl_conformance`, a component of its own, and tells you when to paste a few lines into the Textport and what to look at. Enter
means done, `skip` leaves a step out and never counts as passed. The first four steps need nobody.

| Step | What it proves |
|---|---|
| 2 | A Geometry COMP inside a component is created and rendered. The brightness of the picture is calculated and measured |
| 3 | 4, then 8 hardware instances: one changed parameter each, same operators, the picture has the expected brightness |
| 4 | Snapshot, import, an empty plan at O0 and O1, one edit of the imported program |
| 5 | A stroke drawn on the panel by mouse, measured, still there after a change of the program |
| 6 | Two components from a `.tox`, then a new version of the file: values set by hand stay. You save two files and copy them over |
| 7 | A control, a page and an operator made by hand stay; the program cannot remove them without a yes |
| 8 | A lost reply is resolved without a second write; the project is saved, closed and opened, and goes on with one change |
| 9 | You remove the component; nothing is left |

The result is in `conformance-report.json`. If a step fails, that file says why; the copy of the project stays in `.tdl/conformance-DATE`.
The sections below do the same by hand with the examples, and add what only a person sees.

For scenes and hardware instances: set `url` in `examples/instances/tdl.toml`, then in that directory `tdl send`, `tdl verify out1` (the image `moves`, no errors) and
`tdl observe out1 --cook --preview look.jpg` (a field of boxes with waves). A second `tdl send` must send nothing. `tdl check src/pixels.tdl` is the same with an image as source.

For panels: the same with `examples/paint`. Then open the viewer of `/project1/paint/easel` and check by hand:

1. Edit off: the place of the mouse with any button pressed turns the scene, and it stays where it was released.
2. The button in the viewer and the parameter Edit switch each other.
3. Edit on: a ring follows the mouse exactly and disappears outside of the picture. Set W of `easel` to 1600 and then H to 1000: the picture gets a border, and the ring
   still follows. `tdl sync release main/easel/@ w` and `h`, then `tdl send`, give the size back.
4. The left button draws; fast strokes have no gaps; a quick click leaves a dot. Leaving the window with the button down and coming back draws no line across the picture.
   While the button is down and the mouse rests, the stroke does not grow, and `start` and `stop` of `hand_stroke` are 0.
5. Erase, soften and Clear work. After `tdl send` with another `:diffr` of `skin` the drawing is still there.
   Without a hand on the mouse, in the Textport, one line after the other with a moment between them: `g = op('/project1/paint/easel'); g.par.Edit = True`,
   `g.interactMouse(0.2, 0.3, left=True)`, `g.interactMouse(0.8, 0.6, left=True)`, `g.interactMouse(0.8, 0.6)`. This draws one straight stroke;
   `op('/project1/paint/easel/hand_stroke')` shows its channels.
6. With Viewer Active on, the same works in the node viewer. Switching it by hand gives no change in `tdl send --dry-run`.

For components from files: follow `examples/tox/README.md`. Then check in TouchDesigner:

1. `slow` and `fast` stand in `/project1/tox`, both with the parameters `Speed` and `Depth`, and `tdl verify` shows that `both` moves.
2. Set `Depth` of `slow` by hand and add an operator inside `fast`. `tdl send --dry-run` reports nothing to do.
3. Change `part/` (for example another start value of `Depth`), save the `.tox` again, learn it and send. `Depth` of `slow` keeps your value, the wires are
   there, the names are the same, and nothing named `pulse` is left beside them.
4. An expression elsewhere that reads `op('/project1/tox/slow').par.Depth` still works after step 3.

## 4. Every day

TouchDesigner starts the bridge with the project. In the project directory:

```sh
tdl doctor
tdl check
tdl send --dry-run                               # what would change
tdl send                                         # `tdl plan` and `tdl apply` do the same in two steps, with a file to review in between
tdl verify                                       # errors, warnings, lines of shaders that do not compile, what moves and what stands still
tdl observe result1 --samples 4
```

`tdl send` also sorts the network when operators or wires changed. Where you moved an operator yourself, that whole network stays as it is, and new operators find
a free place beside what they are wired to; `tdl layout` sorts everything again. That needs bridge 3.1.0. `tdl layout` sorts the operators of the project in the network editor and writes notes. Every network
is read where it is written, in whatever file that is. A comment above a binding begins a box, an empty line does too, and an instance or component with many
operators, such as a leg, has a box of its own. The text comes from that comment, else from the one above the `defn` or `define-syntax`, and the first
sentence is the title. Without a comment the names of the operators are the title. It moves only operators of this
project; `tdl layout --dry-run` prints the result. Dragging a box moves what is in it. New operators get
their sorted place when they are created.

Edits made by hand in TouchDesigner:

| Situation | Command |
|---|---|
| Take them over as overrides | `tdl sync pull`, then `tdl send` |
| Program and hand changed the same field: `plan` exits with 3 and names `ID#FIELD` | `tdl sync resolve 'main/scale1#par.gain' live` or `source` or `pin` |
| Change the class of an operator | Not possible. Give the new one another `:id`; the old one is deleted, which needs an approval |
| Give a field back to the program | `tdl sync release main/scale1 gain` |
| Set a parameter to its default again | Take it out of the program, then `tdl send`. What was changed by hand stays; `(reset-to-default)` sets it back in any case |
| Move the value into the source text | `tdl sync write-back main/scale1 gain` |
| Get back what was deleted by hand | `tdl sync resolve main/NAME source`, for a component `main/NAME/@`, then `tdl send`. Its contents and the wires to its readers come back too |
| Remove an operator that the program no longer has | `tdl send` names the approval, then `tdl send --approve delete:main/NAME`; a project can [approve that in advance](USAGE.md#synchronization) |
| A control has the name of a parameter made by hand | `tdl send --approve adopt:ID#Name` takes it over with its value |
| No answer after `send` or `apply` (exit 5, E720) | `tdl recover`. Never send again first |
| `send` stopped partway (exit 5, E721) | Correct what the message names, look at `tdl plan`, then `tdl send`. It goes on with what was made |
| All operators are gone: deleted by hand, or the project was not saved | `tdl send`; everything is created again |
| TouchDesigner or the project was reopened | `tdl doctor` shows the new session. Look at the network, then `tdl sync adopt --confirm-session SESSION` |
| "cannot go with what is in it" after reopening | Delete the contents in TouchDesigner, for example the first torus of a Geometry COMP, then send again |

Taking over operators that you built by hand is explicit and needs nothing on the Windows side: `tdl plan --adopt '*'`, see
[USAGE.md](USAGE.md#people-in-the-same-network). `install.unadopt([...])` in the Textport takes the marks off again.

## 5. Maintenance on Windows

In the Textport, after the two import lines of section 1.

| Command | Effect |
|---|---|
| `install.install()` | Also the upgrade: replaces the code, keeps your settings. Start TouchDesigner again first if it had loaded an older copy |
| `install.inspect()` | Address, session, last requests, log |
| `install.restart()`, `install.disable()` | The same as the parameter `Active` |
| `install.uninstall()` | Removes `/tdl_bridge`. Never removes your operators |

## 6. Troubleshooting

| Message | Reason and repair |
|---|---|
| `cannot connect` | TouchDesigner closed, `Active` off, firewall, or another address. `install.inspect()`, `firewall.ps1 -Action Inspect` |
| `this computer has no such address now` | The network address changed. Empty `Address`, and change `url` on Linux |
| `the port is in use or reserved` | Another program or a second TouchDesigner has it. Change `Port`, `url` and the firewall rule |
| `421` | `url` is another address than the bridge listens on |
| `did not take the request in time` | TouchDesigner is blocked by a dialog or a long cook |
| `E401` | The build differs from the catalog. Make the catalog of your build: `tdl schema generate --install DIR`, see [USAGE.md](USAGE.md#a-new-touchdesigner-build) |
| `E702` with `exports nothing` | A signal at policy `native` has no operator that exports it. Write `(export ...)`, or read the channel in an expression |
| `E731` without a base | The component already has content that is not from this project. Empty it, choose another `root`, or take it over with `tdl plan --adopt '*'`, see section 4 |
| `401`, `authentication is off` | Token on one side only. Appendix A |

The log is `%LOCALAPPDATA%\tdl-bridge\bridge.log`, the request record is `journal.sqlite` next to it.

## 7. What it does and does not do

- **Operations.** Create, rename, set a parameter (constant, default, any expression or bind), wire, set the text of Text DATs, delete with an
  approval. A plan never presses a pulse; `tdl_pulse` does, for each request at most once.
- **Your work.** Before the first change the bridge checks, in one step on the main thread, that the network is the one the plan was made for:
  same session, same objects, same old values. What a DAT holds counts only where the program writes it, or where the DAT goes; so a script may go on filling a table. Operators that you made are not touched, and a component with work of yours in it is not deleted, see
  [USAGE.md](USAGE.md#language), "What goes with a component".
- **Content and code.** `:content` writes the text of DATs, and `(opaque ...)` an expression as it stands. Both need the policy `open`, or for content a file listed at `declared`. The bridge
  checks that an expression is one, reads every table back cell by cell, and refuses a text for an operator that takes none. It also refuses a plan with code, contents, opaque values or files that the policy in
  this plan does not allow. That finds mistakes of a client; it is no access control, because the client names the policy.
- **Files with components.** A `.tox` is kept in memory until a request with your approval for exactly this file loads it. The program manages the parameters and
  wires of such a component; what is inside is never read or changed. Deleting it, or replacing it by
  another version, also loses what somebody changed inside; the plan says so. A path in `externaltox` is loaded unchecked and needs its own approval.
- **Values for a moment.** `tdl observe --with` gives controls of the program other values and the bridge owns them: it gives the earlier ones back when `tdl` says so, before any request that writes to this root or reads
  it for a plan, when the bridge stops, restarts or is deleted, before the project is saved, and at the latest one minute after the last look was due, if `tdl` is gone. That clock runs in the callback that TouchDesigner calls once per frame, so
  while a dialog blocks TouchDesigner it waits too. A control that somebody changed meanwhile is left alone. One trial at a time for each root. If TouchDesigner crashes, the file holds the values of the last save, which are the earlier ones.
- **No rollback.** When TouchDesigner refuses an operation in the middle, the bridge stops and reports `partial` with the operations
  that took effect. The confirmed base on Linux stays as it was. Run `tdl send` again: within the same session the next plan goes on with the operators
  that the stopped request had made, and shows what you changed in the meantime as your edits.
  As long as nobody touches the network after the stop, the first values that TouchDesigner gave to new operators, such as the 1280x720 of a Render TOP, are not taken for edits, and the program's values are
  still sent. After any change in between `tdl` cannot tell the two apart any more: it keeps such values as overrides, and the plan shows them. Nothing is sent again by itself.
  Some edits of these new operators cannot be told from an unfinished request, so the program's value wins: a value set back to its default, a changed flag, and a changed text.
  Wires from top to bottom are taken away before new ones are led. After a stop they are led back; one that cannot be is named in the message.
- **Internal state.** An object that keeps its identity can still lose internal state, for example the memory of a feedback or lag operator.
- **Scope.** The direct children of the component, and the contents of components that the program made with `(component ...)`. What is
  inside other components is counted and otherwise left alone.
- **Questions about operators.** `tdl schema learn` asks how many wires each built-in class takes, which makes no operator, and makes throw-away operators in `/tdl_bridge/probe`, a component of the bridge that never cooks, and nowhere else. Each is removed before
  the next one is made, also after an error or when the client is gone; what an interrupted TouchDesigner left there goes with the next question. If one cannot be removed, the component goes with it.
  One request works for about 50 ms (`detail_ms`) and at least on one class, then the next frame gets its turn. For every class the request has to hold the approval
  `create:CLASS`, or nothing is made; the log names each one. `tdl` sends it for what is harmless by its rules, and otherwise only if a person named or approved the class, see
  [USAGE.md](USAGE.md#ask-touchdesigner). As with the policy, this finds mistakes and is no access control.

### Protocol

`tdl.host/2` over MCP Streamable HTTP with JSON replies; protocol versions 2025-06-18, 2025-03-26 and 2024-11-05. A component that does not
exist yet reads as an empty one with the handle `new`. The revision of a snapshot leaves out
contents; the bridge compares each one that a plan promises, writes or removes. `tdl_classes` with `detail` describes built-in operators completely and names what `varies` and which names
are `left` for another request. Every name needs its approval in `approvals`. A `not_applied` status is a promise: the bridge refuses that request from then on.

## Appendix A. Optional shared token

A token keeps out programs that do not know it. It does not protect against somebody who can record the traffic. The default needs none
of this.

1. Make one: `python3 -c 'import secrets; print(secrets.token_urlsafe(32))'`.
2. Linux: add `token_env = "TDL_BRIDGE_TOKEN"` to `[target.stage.host]` and confirm the destination in your own file
   `~/.config/tdl/hosts.toml`, so that a downloaded project cannot send the token elsewhere:

   ```toml
   [[host]]
   url = "http://192.168.1.100:9876/mcp"
   token_env = "TDL_BRIDGE_TOKEN"
   ```

   Set the variable without writing it into the shell history: `read -rs TDL_BRIDGE_TOKEN; export TDL_BRIDGE_TOKEN`.
3. Windows: set the parameter `Tokenenv` of `/tdl_bridge` to `TDL_BRIDGE_TOKEN`, and set the user variable `TDL_BRIDGE_TOKEN` in "Edit environment variables for your account", start TouchDesigner again.
   If the variable is missing or too short, the bridge does not start; it never falls back to open access.
4. Rotation: change both variables, restart TouchDesigner. Back to anonymous: remove `token_env` in `tdl.toml` and empty `Tokenenv`.

Check it with `scripts/windows-conformance.py --token-test` on an empty sandbox.
