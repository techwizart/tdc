"""Puts the bridge into the open project. In the Textport, with this directory at C:\\tdl\\bridge:

    import sys; sys.path.insert(0, r'C:\\tdl')
    from bridge import install
    install.install()

The settings are parameters of the component /tdl_bridge, page Bridge. A change there takes effect at once.
Afterwards: install.inspect(), restart(), disable(), export_tox(PATH), uninstall(). Run install() again to upgrade.
Start TouchDesigner again before an upgrade if it had loaded an older copy of this file.
Nothing here saves your project. Save it yourself to keep the bridge.
"""
import os

from . import VERSION, manage, settings

PATH = "/tdl_bridge"
# In the order in which they are loaded: a module comes after those that it imports.
MODULES = (
    "canon", "settings", "dispatcher", "journal", "rules", "shapes", "reading", "uses", "toxfile", "panel", "writing", "upgrade", "introspect",
    "networks", "trial", "snapshot", "form", "feasible", "execute", "apply", "protocol", "server", "runtime", "manage",
)  # fmt: skip

BOOT = '''"""Loads the bridge from the DATs of this component. Written by install.py; do not edit."""
import sys
import types

import td

PACKAGE = "tdl_bridge_live"
MODULES = %r
tried = False


def load():
    for k in [k for k in sys.modules if k == PACKAGE or k.startswith(PACKAGE + ".")]:
        del sys.modules[k]
    home = me.parent()
    p = types.ModuleType(PACKAGE)
    p.__path__ = []
    sys.modules[PACKAGE] = p
    exec(compile(home.op("src_init").text, "tdl_bridge/__init__.py", "exec"), p.__dict__)
    for n in MODULES:
        m = types.ModuleType(PACKAGE + "." + n)
        m.__package__ = PACKAGE
        sys.modules[m.__name__] = m
        setattr(p, n, m)
        exec(compile(home.op("src_" + n).text, "tdl_bridge/" + n + ".py", "exec"), m.__dict__)
    return p.manage


def manager():
    m = sys.modules.get(PACKAGE + ".manage")
    return m if m is not None else load()


def start():
    global tried
    tried = True
    return load().start(td, me.parent())


def attempt():
    """Start for callbacks: a failure is printed once."""
    try:
        v = start()
        print("tdl bridge:", v.get("address") or v.get("note"))
    except Exception as e:
        print("tdl bridge did not start:", e)


def stop():
    manager().stop()


def before_save():
    """Nothing that is there only for a moment gets into a file."""
    r = getattr(sys, "_tdl_bridge_runtime", None)
    if r is not None:
        r.trials.end_all("save")


def pump():
    """Once per frame. Starts the bridge after loading a project or this component."""
    r = getattr(sys, "_tdl_bridge_runtime", None)
    if r is not None and r.host.bridge.valid and r.host.bridge.path == me.parent().path:
        r.pump()
    elif not tried:
        attempt()
'''

CALLBACKS = '''def onStart():
    me.parent().op("boot").module.attempt()


def onExit():
    me.parent().op("boot").module.stop()


def onFrameStart(frame):
    me.parent().op("boot").module.pump()


def onProjectPreSave():
    me.parent().op("boot").module.before_save()
'''

WATCH = '''def onValueChange(par, prev):
    me.parent().op("boot").module.attempt()
'''


def _td():
    import td

    if not td.isMainThread():
        raise manage.SetupError("run this in the Textport")
    return td


def _sources():
    here = os.path.dirname(os.path.abspath(__file__))

    def read(name):
        with open(os.path.join(here, name), encoding="utf-8") as f:
            return f.read()

    v = {"src_init": read("__init__.py")}
    v.update({"src_" + n: read(n + ".py") for n in MODULES})
    return v


def _find(td):
    o = td.op(PATH)
    if o is not None and (not o.isCOMP or not manage.mark(o)):
        raise manage.SetupError("%s exists and is not a tdl bridge; it was left alone" % PATH)
    return o


def _need(td):
    o = _find(td)
    if o is None:
        raise manage.SetupError("the bridge is not installed in this project; run install.install()")
    return o


def _parameters(comp):
    """Adds the parameters that are missing. Present values stay."""
    page = None
    for k, (default, label) in settings.PARAMETERS.items():
        if comp.par[k] is not None:
            continue
        page = page or comp.appendCustomPage("Bridge")
        add = page.appendToggle if isinstance(default, bool) else page.appendInt if isinstance(default, int) else page.appendStr
        add(k, label=label)
        p = comp.par[k]
        p.default = default
        p.val = default


def _fill(comp, sources):
    def dat(kind, name, text, at):
        o = comp.op(name) or comp.create(kind, name)
        if o.name != name or o.OPType != kind:
            raise manage.SetupError("%s holds something else named %s" % (comp.path, name))
        o.nodeX, o.nodeY = at
        if o.text != text:
            o.text = text
        return o

    for o in list(comp.children):
        if o.name == "classes" or o.name.startswith("src_") and o.name not in sources:
            o.destroy()
    for i, (n, text) in enumerate(sorted(sources.items())):
        dat("textDAT", n, text, (200 * (i % 5), -150 * (i // 5)))
    dat("textDAT", "boot", BOOT % (MODULES,), (0, 200))
    watch = dat("parameterexecuteDAT", "watch", WATCH, (400, 200))
    for p, v in (("op", ".."), ("pars", " ".join(settings.PARAMETERS)), ("custom", True), ("builtin", False), ("valuechange", True)):
        setattr(watch.par, p, v)
    call = dat("executeDAT", "callbacks", CALLBACKS, (200, 200))
    for p, on in (("start", True), ("exit", True), ("framestart", True), ("projectpresave", True), ("create", False), ("frameend", False), ("playstatechange", False)):
        setattr(call.par, p, on)
    return watch, call


def install(address=None, port=None, token_env=None, state=None, limits=None):
    """Creates or upgrades the bridge and starts it. All arguments are optional; they set the parameters of the component."""
    td = _td()
    sources, comp = _sources(), _find(td)
    given = {k: v for k, v in (("Address", address), ("Port", port), ("Tokenenv", token_env)) if v is not None}
    try:
        settings.Settings(given)
    except settings.SettingsError as e:
        raise manage.SetupError(str(e)) from None
    if comp is None:
        comp = td.op("/").create("baseCOMP", PATH[1:])
        comp.comment = "tdl bridge %s. Receives approved changes from tdl. Not part of your patch." % VERSION
    elif comp.op("boot") is not None:
        manage.stop()
    old = manage.mark(comp)
    comp.store(manage.MARK, {"version": VERSION, "state": state or old.get("state"), "limits": limits or old.get("limits")})
    if comp.op("watch") is not None:
        comp.op("watch").par.active = False
    watch, call = _fill(comp, sources)
    _parameters(comp)
    for k, v in dict(given, Active=True).items():
        comp.par[k].val = v
    call.par.active = watch.par.active = True
    return manage.show(comp.op("boot").module.start())


def restart():
    """Switches the bridge on and listens again. The session name stays the same."""
    comp = _need(_td())
    comp.par["Active"].val = True
    return manage.show(comp.op("boot").module.start())


def disable():
    """Stops listening until restart(). Your operators keep running."""
    comp = _need(_td())
    comp.par["Active"].val = False
    manage.stop()
    return manage.show({"disabled": comp.path, "note": "save the project to keep the bridge off after reopening"})


def inspect():
    td = _td()
    comp = _find(td)
    return manage.show({"installed": False} if comp is None else comp.op("boot").module.manager().report(td, comp))


def unadopt(names, root=None):
    return manage.show(_need(_td()).op("boot").module.manager().unadopt(names, root))


def uninstall():
    """Removes the bridge component. Never removes one of your operators."""
    comp = _need(_td())
    manage.stop()
    comp.destroy()
    return manage.show({"uninstalled": PATH})


def export_tox(path):
    """Saves the bridge with its present parameter values. It starts by itself where it is loaded."""
    comp, path = _need(_td()), os.path.abspath(path)
    if os.path.exists(path):
        raise manage.SetupError("%s exists already" % path)
    m = manage.mark(comp)
    try:
        comp.store(manage.MARK, {"version": VERSION})
        comp.save(path)
    finally:
        comp.store(manage.MARK, m)
    return manage.show({"saved": path, "next": "drag the file into a project; the bridge starts by itself"})
