#!/usr/bin/env python3
"""Asks a running TouchDesigner how many inputs its operators take, and writes schemas/ports.json.

usage: ports.py PROJECT_DIR [OUT]      a project whose tdl.toml reaches the bridge

The bridge makes a throw-away operator of every class for this. Classes that open devices, networks or files are left out.
"""
import json, pathlib, re, subprocess, sys, tempfile, tomllib, urllib.request

REPO = pathlib.Path(__file__).resolve().parents[2]
SKIP = re.compile(
    r"device|kinect|leap|oculus|open[vx]r|realsense|zed|ndi|sync|touch(in|out)|osc|midi|serial|udp|udt|tcp|web|dmx|nvidia|orbbec|azure|cplusplus|engine|ouster|vive"
    r"|steam|hokuyo|freed|(?<!com)posi|laser|helios|ether|stream|spout|syphon|shared|pipe|art|pantilt|blob|body|face|cuda|depth|movie|video|photoshop|screen|window|monitor"
    r"|joystick|mouse|keyboard|tablet|gesture|ableton|mqtt|touch|socket|execute|script|error|info|folder|audio|vst|rtp|sick|stype|mosys|blacktrax|ocula|optitrack"
    r"|natnet|trace|direct|hog|perf|expression|evaluate|render", re.I)  # fmt: skip


def main():
    project = pathlib.Path(sys.argv[1])
    out = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else REPO / "schemas/ports.json"
    url = next(iter(tomllib.loads((project / "tdl.toml").read_text())["target"].values()))["host"]["url"]
    with tempfile.TemporaryDirectory() as t:
        subprocess.run(["tdl", "--project", project, "snapshot", "--out", t + "/s.json"], check=True, stdout=subprocess.DEVNULL)
        live = json.loads(pathlib.Path(t, "s.json").read_text())

    def call(method, params, i=1):
        body = {"jsonrpc": "2.0", "method": method, "params": params, **({"id": i} if i else {})}
        head = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
        with urllib.request.urlopen(urllib.request.Request(url, json.dumps(body).encode(), head), timeout=60) as r:
            text = r.read().decode()
        return json.loads(text)["result"] if text.strip() else None

    call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "ports", "version": "1"}})
    call("notifications/initialized", {}, None)
    key = json.loads((REPO / "schemas/default.json").read_text())["catalog"]
    classes = json.loads((REPO / ("schemas/td-%s.json" % key)).read_text())["classes"]
    names = [n for n, c in sorted(classes.items()) if c["family"] != "COMP" and not SKIP.search(n)]
    found = {}
    for i in range(0, len(names), 16):
        r = call("tools/call", {"name": "tdl_classes", "arguments": {"session": live["session"], "names": names[i : i + 16]}})
        r = r.get("structuredContent") or json.loads(r["content"][0]["text"])
        found.update({n: [v["min_inputs"], v["max_inputs"]] for n, v in r["classes"].items()})
    head = {"format": "tdl.ports/1", "build": live["build"], "evidence": "smallest and largest number of inputs, asked from a running TouchDesigner with "
            "tools/schema/ports.py"}  # fmt: skip
    rows = ["  %s: %s" % (json.dumps(k), json.dumps(v)) for k, v in head.items()]
    out.write_text("{\n" + ",\n".join(rows) + ',\n  "classes": {\n' + ",\n".join("    %s: %s" % (json.dumps(k), json.dumps(v)) for k, v in sorted(found.items())) + "\n  }\n}\n")
    print("%d operators asked, %d need an input" % (len(found), sum(v[0] > 0 for v in found.values())))


main()
