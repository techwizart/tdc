# A component from a .tox file

The repository holds no `parts/pulse.tox`: only TouchDesigner can write such a file. Make it once. `part/` is a small `tdl` project that builds the
component, so nothing has to be drawn by hand.

1. Set `url` in `tdl.toml` and in `part/tdl.toml` to the address of your bridge.
2. `cd part`, then `tdl send`. TouchDesigner now has `/project1/tox_part/pulse`.
3. In TouchDesigner click this component with the right button, choose *Save Component .tox...* and save it as `pulse.tox`. Or in the Textport:
   `op('/project1/tox_part/pulse').save(r'C:\\tdl\\pulse.tox')`.
4. Copy the file to `parts/pulse.tox` here.
5. `cd ..`, then `tdl schema learn parts/pulse.tox`. It asks for permission, because TouchDesigner has to load the file; run the command that it prints.
6. `tdl send`, with the permission for the file, then `tdl verify`. `both` moves.

From now on `tdl check` and `tdl build` work without TouchDesigner. `custom-operators.json` holds the learned parameters and connectors and
belongs to the project, together with the file.

Another version: change `part/`, do steps 2 to 6 again. Values that you set by hand stay; the plan says which parameters come and go.
