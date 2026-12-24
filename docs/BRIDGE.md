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

**Use the bridge that comes with your `tdl`.** With an older one `tdl` says what is missing. `install.install()` is also the update.

## 3. First run

```sh
cd my-visuals
tdl doctor      # every check names its repair
tdl send
tdl verify
```

For work on the bridge itself: `scripts/bridge-smoke.sh` creates three operators in an empty component, repeats a request and loses a reply. `scripts/windows-conformance.py` runs a longer check with about ten manual actions and writes `conformance-report.json`;
`--visual --project examples/audio-visual` sends a small audio-like visual.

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

`tdl send` also sorts the network when operators or wires changed. `tdl layout` sorts the operators of the project in the network editor and writes notes: one box per paragraph of the patch and one per large
instance, such as a leg. The text comes from the comments in the source: the first sentence is the title. It moves only operators of this
project; `tdl layout --dry-run` prints the result. Dragging a box moves what is in it. New operators get
their sorted place when they are created.

Edits made by hand in TouchDesigner:

| Situation | Command |
|---|---|
| Take them over as overrides | `tdl sync pull`, then `tdl send` |
| Program and hand changed the same field: `plan` exits with 3 and names `ID#FIELD` | `tdl sync resolve 'main/scale1#par.gain' live` or `source` or `pin` |
| Change the class of an operator | Not possible. Give the new one another `:id`; the old one is deleted, which needs an approval |
| Give a field back to the program | `tdl sync release main/scale1 gain` |
| Move the value into the source text | `tdl sync write-back main/scale1 gain` |
| Remove an operator that the program no longer has | `tdl send` names the approval, then `tdl send --approve delete:main/NAME` |
| No answer after `send` or `apply` (exit 5, E720) | `tdl recover`. Never send again first |
| All operators are gone: deleted by hand, or the project was not saved | `tdl send`; everything is created again |
| TouchDesigner or the project was reopened | `tdl doctor` shows the new session. Look at the network, then `tdl sync adopt --confirm-session SESSION` |

Taking over operators that you built by hand is explicit. In the Textport: `install.adopt_preview()`, then
`install.adopt(['noise1', 'null1'])`. On Linux: `tdl snapshot --out live.json`, `tdl import live.json --out imported`, use the source,
then `tdl sync adopt --existing --confirm-session SESSION`. It succeeds only if program and network agree. `install.unadopt([...])` takes the marks off again.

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
| `E401` | The build differs from the catalog. Make the catalog of your build: `tools/schema/from_install.py DIR --build N` |
| `E702` with `channel export` | TouchDesigner cannot assign CHOP exports. Read the channel in an expression |
| `E731` without a base | The component already has content that is not from this project. Empty it, choose another `root`, or adopt it as in section 4 |
| `401`, `authentication is off` | Token on one side only. Appendix A |

The log is `%LOCALAPPDATA%\tdl-bridge\bridge.log`, the request record is `journal.sqlite` next to it.

## 7. What it does and does not do

- **Operations.** Create, rename, set a parameter (constant, default, any expression or bind), wire, set the text of Text DATs, delete with an
  approval. Pulses are never sent.
- **Your work.** Before the first change the bridge checks, in one step on the main thread, that the network is the one the plan was made for:
  same session, same objects, same old values. Operators that you made are not touched. A component is deleted only if it holds nothing
  but what TouchDesigner put there itself.
- **No rollback.** When TouchDesigner refuses an operation in the middle, the bridge stops and reports `partial` with the operations
  that took effect. The confirmed base on Linux stays as it was.
- **Internal state.** An object that keeps its identity can still lose internal state, for example the memory of a feedback or lag operator.
- **Scope.** The direct children of the component, and the contents of components that the program made with `(component ...)`. What is
  inside other components is counted and otherwise left alone. A component with an operator of yours in it is not deleted.

### Protocol

`tdl.host/1` over MCP Streamable HTTP with JSON replies; protocol versions 2025-06-18, 2025-03-26 and 2024-11-05. A component that does not
exist yet reads as an empty one with the handle `new`. A `not_applied` status is a promise: the bridge refuses that request from then on.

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
