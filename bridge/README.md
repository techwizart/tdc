# TouchDesigner bridge

The Windows side of `tdl`: a small extension inside TouchDesigner that answers a fixed set of tools (`TOOLS` in `protocol.py`) over
plain HTTP in the home network. Python standard library only, no second process; for smaller previews OpenCV and NumPy, which come with TouchDesigner, if they are there. **Setup and daily use: [docs/BRIDGE.md](../docs/BRIDGE.md).**

It is tested against a stand-in for the TouchDesigner API (`tests/bridge/fake_td.py`) with the real `tdl` program. It also runs in
TouchDesigner 2025.33230; what differed there is part of the stand-in now.

| File | Task | Uses TouchDesigner |
|---|---|---|
| `install.py` | Textport commands: install, inspect, restart, disable, uninstall, unadopt, export_tox | yes |
| `manage.py` | Start, stop, report, take marks off | yes |
| `runtime.py` | One running bridge per process: session, tools, log | yes |
| `introspect.py` | `Host`: identity, ownership and the managed root. Binds the functions of the next seven modules, which take it as first argument; its first lines say who calls what | yes |
| `shapes.py` | What operators of a class look like, learned from throw-away ones | yes |
| `reading.py` | How a snapshot lists operators, digests of their state, observation | yes |
| `networks.py` | Networks of anybody as they look in the editor, and moving operators in them | yes |
| `trial.py` | Other values of controls for a moment, and giving the earlier ones back | yes |
| `uses.py` | Who uses an operator or a control | yes |
| `toxfile.py`, `upgrade.py` | Components from files: keep, load, describe; put another version in place | yes |
| `panel.py` | The controls of a component | yes |
| `writing.py` | All other writes of operators | yes |
| `rules.py` | Decisions as tables: controls, ownership, approvals. Partly the same as in Rust, compared by fixtures | no |
| `snapshot.py` | Snapshot of the managed root and its revision | through `Host` |
| `form.py` | Form of a plan, what its ids and values mean on this host, and `PreparedPlan`, the checked plan that nobody can change | no |
| `feasible.py`, `execute.py` | All checks of one plan before the first change, which end in a `PreparedPlan`; its write, read-back and receipt, from that alone | through `Host` |
| `apply.py` | One request: repeated ones, checks, write, journal | through `Host` |
| `dispatcher.py` | Bounded queue from HTTP threads to the main thread, with deadlines | no |
| `server.py`, `protocol.py` | HTTP checks, JSON-RPC, tool schemas | no |
| `journal.py` | Durable request record (SQLite) outside the project | no |
| `settings.py` | Parameters of the component and their defaults | no |
| `canon.py` | Strict JSON and RFC 8785 text, equal to `tdc-schema/src/canon.rs` | no |
| `windows/firewall.ps1` | One exact inbound rule | no |

Every module becomes a DAT `src_NAME` in the component. A new one goes into `MODULES` in `install.py`, after those that it imports; `tools/bridge/check_package.py`
finds one that is missing or too early. `tools/bridge/check_api.py` compares the calls in all files with the interface of TouchDesigner; its few exceptions stand
at its top.

Tests: `scripts/bridge-test.sh`. It runs every `tests/bridge/test_*.py`, each test in a process of its own, and those that `PRIVATE` in `check_package.py` names on a private address as well.
