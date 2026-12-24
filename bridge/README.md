# TouchDesigner bridge

The Windows side of `tdl`: a small extension inside TouchDesigner that answers ten tools (hello, snapshot, apply, status, observe, ownership, layout, classes, asset, component) over
plain HTTP in the home network. Python standard library only, no second process. **Setup and daily use: [docs/BRIDGE.md](../docs/BRIDGE.md).**

It is tested against a stand-in for the TouchDesigner API (`tests/bridge/fake_td.py`) with the real `tdl` program. It also runs in
TouchDesigner 2025.33230; what differed there is part of the stand-in now.

| File | Task | Uses TouchDesigner |
|---|---|---|
| `install.py` | Textport commands: install, inspect, restart, disable, uninstall, adopt, export_tox | yes |
| `manage.py` | Start, stop, adoption, report | yes |
| `runtime.py` | One running bridge per process: session, tools, log | yes |
| `introspect.py` | The only reads and writes of operators | yes |
| `snapshot.py`, `apply.py` | Observation and conditional execution of one plan | through `introspect.py` |
| `dispatcher.py` | Bounded queue from HTTP threads to the main thread, with deadlines | no |
| `server.py`, `protocol.py` | HTTP checks, JSON-RPC, tool schemas | no |
| `journal.py` | Durable request record (SQLite) outside the project | no |
| `settings.py` | Parameters of the component and their defaults | no |
| `canon.py` | Strict JSON and RFC 8785 text, equal to `tdc-schema/src/canon.rs` | no |
| `windows/firewall.ps1` | One exact inbound rule | no |

Tests: `scripts/bridge-test.sh`.
