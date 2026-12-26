"""Local console functions: start, stop, adopt, report. Used by the installer and stored inside the bridge."""
import json

from . import VERSION, runtime, settings

MARK = "tdl_bridge_component"


class SetupError(RuntimeError):
    """Something a person has to decide or repair."""


def mark(comp):
    m = comp.storage.get(MARK)
    return dict(m) if isinstance(m, dict) else {}


def start(td, comp):
    """Reads the parameters of the component and listens. Safe to repeat."""
    r, m = runtime.running(), mark(comp)
    if r is not None and r.host.bridge.valid and r.host.bridge.path != comp.path:
        raise SetupError("another bridge is running in %s; delete one of them" % r.host.bridge.path)
    try:
        s = settings.read(comp, m.get("limits"))
        if not s.active:
            runtime.stop()
            return {"listening": False, "note": "the parameter Active is off"}
        r = runtime.Runtime(td, comp, s, m.get("state"))
    except (settings.SettingsError, TypeError) as e:
        runtime.stop()
        raise SetupError(str(e)) from None
    _tick(td, comp, r)
    return r.report()


def _tick(td, comp, r):
    """A second clock next to the frame callback: wall time, from a component that a paused timeline does not stop."""
    if runtime.running() is not r or not comp.valid:
        return
    r.pump()
    td.run(_tick, td, comp, r, delayMilliSeconds=50, wallTime=True, delayRef=getattr(td.op, "TDResources", None))


def stop():
    """Ends the bridge of this process, whichever copy of the modules started it. The code in the component is not needed, so it may be broken."""
    runtime.stop()


def report(td, comp):
    r = runtime.running()
    v = {"component": comp.path, "installed_version": VERSION, "running": None if r is None else r.report()}
    if r is None:
        v["hint"] = "the listener is stopped: switch Active on, or run install.restart()"
    return v


# ---- taking over operators that a person made


def _scope(root=None):
    r = runtime.running()
    if r is None:
        raise SetupError("the bridge is not running")
    found = [s for s in r.scopes.values() if root in (None, s.root)]
    if len(found) != 1:
        raise SetupError("run `tdl doctor` in the project first" if not found else "name one root: %s" % ", ".join(s.root for s in found))
    if r.host.root(found[0]) is None:
        raise SetupError("%s does not exist" % found[0].root)
    return r, found[0]


def adopt_preview(names=None, patch="main", root=None):
    """What `adopt` would mark, and why some operators are left out. Changes nothing."""
    r, s = _scope(root)
    objects, _, _ = r.host.children(s, r.settings.limits["objects"])
    rows = []
    for o in objects:
        if names is not None and o["name"] not in names:
            continue
        why = None
        if o["logical_id"] is not None:
            why = "already managed as %s" % o["logical_id"]
        elif not settings.valid_name(o["name"]):
            why = "the name cannot be written in a program"
        elif o.get("opaque"):
            why = "it holds things a program cannot describe: %s; `tdl plan --adopt %s` can take it over with them" % (", ".join(sorted(o["opaque"])), o["name"])
        elif any(d["mode"] not in ("constant", "expression", "bind") for d in o["params"].values()):
            why = "it has exported or unknown parameters"
        rows.append({"name": o["name"], "class": o["class"], "id": "%s/%s" % (patch, o["name"]), "adoptable": why is None, "reason": why})
    missing = sorted(set(names or ()) - {x["name"] for x in rows})
    return {"root": s.root, "project": s.project, "operators": rows, "not_found": missing}


def adopt(names, patch="main", root=None):
    """Marks exactly the named operators as managed. Writes a tag and a storage entry, nothing else."""
    if isinstance(names, str) or not names:
        raise SetupError("name the operators, for example adopt(['noise1', 'null1'])")
    v = adopt_preview(list(names), patch, root)
    bad = ["%s: %s" % (x["name"], x["reason"]) for x in v["operators"] if not x["adoptable"]] + ["%s: not found" % n for n in v["not_found"]]
    if bad:
        raise SetupError("nothing was adopted. " + "; ".join(bad))
    r, s = _scope(root)
    for x in v["operators"]:
        x["handle"] = r.host.adopt(s, x["name"], x["id"])
    r.log("adopted %s" % ", ".join(x["name"] for x in v["operators"]))
    return v


def unadopt(names, root=None):
    """Removes the marks again. The operators stay as they are."""
    r, s = _scope(root)
    for n in names:
        r.host.unmark(r.host.child(s, n), s)
    r.log("released %s" % ", ".join(names))
    return {"released": list(names)}


def show(v):
    print(json.dumps(v, indent=2, ensure_ascii=False))
    return v
