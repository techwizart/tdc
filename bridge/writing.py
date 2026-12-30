"""Writes to operators: makes, changes, renames, removes and arranges them. Every write is read back."""
import re

from . import panel, reading, shapes, toxfile
from .rules import CONTROLS, FLAG, INITIAL, KEY, LOOKS, PERSONAL, ROOT, SWITCHES, TOX, UNDER, HostError, block, outward, same_float, tox


def create(host, scope, kind, name, logical, position, empty=False, file=None):
    """A new operator with its record: of a class, or from a component file. The root itself is there already and only gets the record."""
    root = host.root(scope)
    if name == ROOT:
        host.mark(root, scope, {"id": logical})
        return host.handle(root)
    if root.op(name) is not None:
        raise HostError("the name %s is taken" % name)
    o = _make(host, scope, kind, name, file)
    _put(o, position)
    if empty:
        clear(o, reading.everything(o))
    if file:
        more = {"tox": toxfile.origin(o, file, kind, toxfile.start_values(host, o), [p.name for p in o.customPars])}
    else:
        # What TouchDesigner puts into a new component, so that work of a person is told apart from it.
        inside = reading.everything(o)
        more = {"made": {c.name: reading.state(host, c) for c in inside}, "who": {c.name: [host.handle(c), reading.tree_digest(host, c)] for c in inside}} if inside else {}
    host.mark(o, scope, dict(more, id=logical))
    if empty:
        host.assign(o, INITIAL, True)
    return host.bind(scope, logical, o)


def _make(host, scope, kind, name, file):
    up, _, own = name.rpartition("/")
    home = host.child(scope, up) if up else host.root(scope)
    if file:
        want = tox(file)
        o, base = toxfile.load(host, home, want["sha256"]), want["base"]
    else:
        o, base = home.create(kind, own), kind
    if o.name != own and o.OPType == base:
        # Observed in build 2025.33230: a new Button COMP gets another name than the one that was asked for.
        o.name = own
    if o.name != own or o.OPType != base:
        got = "%s %s" % (o.OPType, o.name)
        o.destroy()
        raise HostError("asked for %s %s, TouchDesigner made %s" % (kind, name, got))
    return o


def clear(o, kids):
    for c in kids:
        # One may have gone with another one that it was docked at.
        if c.valid:
            c.destroy()
    if any(c.valid for c in kids):
        raise HostError("%s still holds what TouchDesigner put there" % o.path)


def empty_out(host, o):
    """Removes what TouchDesigner put into a component of the program. The plan was checked before; this looks again."""
    found = reading.factory(host, o)
    bad = sorted(n for n, how in found.items() if how != "untouched")
    if bad:
        raise HostError("%s may be the work of a person and is not removed" % bad[0])
    clear(o, [c for c in reading.everything(o) if c.name in found])
    r = host.record(o)
    r.update(made={}, who={})
    o.store(KEY, r)
    host.assign(o, INITIAL, True)


def switch(host, scope, name, handle, flag, value):
    """Moves one switch."""
    o = host.child(scope, name, handle)
    if flag in LOOKS:
        if reading.look_of(o, flag) != value:
            setattr(o, flag, value if flag == "comment" else tuple(int(value[i:i + 2], 16) / 255 for i in (1, 3, 5)))
        if reading.look_of(o, flag) != value:
            raise HostError("%s: the %s does not become %r" % (name, flag, value))
        return
    if flag not in SWITCHES:
        raise HostError("there is no switch %s" % flag)
    if bool(getattr(o, flag)) != value:
        setattr(o, flag, value)
    if bool(getattr(o, flag)) != value:
        raise HostError("%s: the flag %s does not become %s" % (name, flag, value))


def manage(host, scope, name, handle, flags):
    """Records which switches the program names now. The others belong to the person."""
    o = host.child(scope, name, handle)
    host.assign_all(o, {FLAG + f: True if f in flags and f not in PERSONAL else None for f in SWITCHES + LOOKS})


def _sequences(o):
    """Sequences of the class, and those among its custom parameters."""
    return shapes.sequences(o) + [p.name for p in o.customPars if p.style == "Sequence"] if o.isCOMP else shapes.sequences(o)


def _counted(r, name, n):
    """The program made or removed blocks of one of its controls, so that is no work of a person."""
    counts = (r.get("controls") or {}).get("sequences") or {}
    if name in counts:
        counts[name] = n


def grow(host, o, b):
    """Makes the block `b`. The number of blocks from before is kept in the record."""
    q, r = getattr(o.seq, b[0]), host.record(o)
    r.setdefault("blocks", {}).setdefault(b[0], q.numBlocks)
    if ((r.get("controls") or {}).get("sequences") or {}).get(b[0]) == q.numBlocks:
        _counted(r, b[0], b[1] + 1)
    o.store(KEY, r)
    q.numBlocks = b[1] + 1


def shrink(host, o, name):
    """Takes away the last blocks that `grow` made and that hold nothing any more."""
    b, r = block(_sequences(o), name), host.record(o)
    least = (r.get("blocks") or {}).get(b[0]) if b else None
    if least is None:
        return
    q = getattr(o.seq, b[0])
    alone = ((r.get("controls") or {}).get("sequences") or {}).get(b[0]) == q.numBlocks
    while q.numBlocks > least:
        last = [p for p in o.pars(b[0] + "*") if (block([b[0]], p.name) or (0, 0))[1] == q.numBlocks - 1]
        if any(p.name in r["assigned"] or not reading.rests(host, p) for p in last):
            break
        q.numBlocks -= 1
    if alone:
        _counted(r, b[0], q.numBlocks)
        o.store(KEY, r)


def set_param(host, scope, name, handle, param, driver):
    """Writes one field of an operator: a parameter, or one of the fields that begin with `@`. Returns what it reads back as."""
    o = host.child(scope, name, handle)
    if param == CONTROLS:
        panel.set_controls(host, o, driver["value"] if driver["mode"] == "constant" else None, name)
    elif param == INITIAL:
        empty_out(host, o)
    elif param == TOX:
        _set_file(host, o, name, driver["value"])
    elif param.startswith(FLAG):
        switch(host, scope, name, handle, param[len(FLAG):], driver["value"])
    elif param == UNDER:
        _hang(host, scope, o, name, driver.get("value"))
    elif driver["mode"] == "default":
        _reset(host, o, name, param)
    else:
        return _set_driver(host, host.root(scope), o, name, param, driver)
    return driver


def _hang(host, scope, o, name, up):
    """Leads the wire at the top of a component to the bottom of the one named `up`, or takes it away."""
    root, top = host.root(scope), o.inputCOMPConnectors
    if not top:
        raise HostError("%s has no connector at the top" % name)
    if [reading.local(root, x) for x in reading.above(o)] != ([] if up is None else [up]):
        for c in top:
            if c.connections:
                c.disconnect()
        if up is not None:
            top[0].connect(host.child(scope, up).outputCOMPConnectors[0])
    got = [reading.local(root, x) for x in reading.above(o)]
    if got != ([] if up is None else [up]):
        raise HostError("%s stands under %s instead of %s" % (name, ", ".join(got) or "nothing", up or "nothing"))
    host.assign(o, UNDER, None if up is None else True)


def _set_file(host, o, name, text):
    """The same file under another path. Another file goes through `upgrade.replace`."""
    r = host.record(o)
    if tox(r["tox"]["text"])["sha256"] != tox(text)["sha256"]:
        raise HostError("%s cannot get another file in place" % name)
    r["tox"] = dict(r["tox"], text=text)
    o.store(KEY, r)


def _missing_block(o, param):
    """The block that has to be made before the parameter exists, or None. TouchDesigner answers for parameters of blocks that do not exist
    yet, so the blocks are counted."""
    b = block(_sequences(o), param)
    return b if b and getattr(o.seq, b[0]).numBlocks <= b[1] else None


def _need(o, name, param):
    p = o.par[param]
    if p is None:
        raise HostError("%s has no parameter %s" % (name, param))
    return p


def _reset(host, o, name, param):
    if _missing_block(o, param):
        host.assign(o, param, None)
        return
    p = _need(o, name, param)
    if p.mode == host.modes().EXPORT:
        p.mode = host.modes().CONSTANT
    p.reset()
    host.assign(o, param, None)
    if not p.isDefault and not reading.rests(host, p):
        raise HostError("%s.%s did not return to its default" % (name, param))
    shrink(host, o, param)


def _set_driver(host, root, o, name, param, driver):
    later = _missing_block(o, param)
    if later:
        grow(host, o, later)
    p, mode, note = _need(o, name, param), host.modes(), True
    if driver["mode"] == "expression":
        p.expr = driver["expr"]
        p.mode = mode.EXPRESSION
    elif driver["mode"] == "bind":
        p.bindExpr = driver["expr"]
        p.mode = mode.BIND
    elif driver["mode"] == "export":
        # The help: the mode follows by itself once the export exists, and can only be chosen then.
        root.op(driver["source"]).cook(force=True)
        if p.exportOP is not None and p.mode != mode.EXPORT:
            p.mode = mode.EXPORT
    elif driver["mode"] == "constant":
        want = driver["value"]
        p.val = outward(root.path, o.path, want) if p.isOP and isinstance(want, str) else want
        if p.mode != mode.CONSTANT:
            p.mode = mode.CONSTANT
        got = p.val
        if isinstance(got, float) and isinstance(want, (int, float)) and got != want and same_float(want, got):
            # So that it reads back as the program wrote it.
            note = [want, got]
    else:
        raise HostError("cannot write the mode %s" % driver["mode"])
    host.assign(o, param, note)
    got = reading.driver(host, root, p, host.record(o)["assigned"])
    if got["mode"] != driver["mode"] or got != driver and not (driver["mode"] == "constant" and got["value"] == driver["value"]):
        raise HostError("%s.%s reads back as %r instead of %r" % (name, param, got, driver))
    return got


def set_inputs(host, scope, name, handle, want):
    """Brings all input slots of one operator to `want`, changing only the slots that differ."""
    if name == ROOT:
        return []
    o, root = host.child(scope, name, handle), host.root(scope)
    while want and want[-1] is None:
        want = want[:-1]
    read = lambda: reading.inputs(root, o)  # noqa: E731
    _disconnect(o, want, read)
    _connect(host, scope, o, want, read)
    if read() != want and all(w is None or w["out"] == 0 for w in want):
        ops = [None if w is None else host.child(scope, w["src"]) for w in want]
        for row in (ops, ops + [None] * (len(read()) - len(ops))):
            if read() != want:
                o.setInputs(row)
    if read() != want:
        o.setInputs([])
        _connect(host, scope, o, want, read)
    got = read()
    if got != want:
        raise HostError("the inputs of %s read back as %r instead of %r" % (name, got, want))
    return got


def _disconnect(o, want, read):
    """Opens the slots that are to be empty, the last ones first. Operators with any number of inputs close gaps on their own, so the slots
    are read again after every step."""
    have, before = read(), None
    while have != before:
        before = have
        for i in reversed(range(len(have))):
            if have[i] is not None and (i >= len(want) or want[i] is None) and i < len(o.inputConnectors):
                o.inputConnectors[i].disconnect()
                have = read()
                if have != before:
                    break


def _connect(host, scope, o, want, read):
    for i, w in enumerate(want):
        have = read()
        if w is not None and (i >= len(have) or have[i] != w) and i < len(o.inputConnectors):
            source = host.child(scope, w["src"])
            if w["out"] >= len(source.outputConnectors):
                raise HostError("%s has no output %d" % (w["src"], w["out"]))
            o.inputConnectors[i].connect(source.outputConnectors[w["out"]])


def set_text(host, scope, name, handle, text):
    o = host.child(scope, name, handle)
    if o.isTable:
        # Row by row, because nobody documents what an empty last line of a text becomes.
        o.clear()
        for row in text.split("\n") if text else ():
            o.appendRow(row.split("\t"))
    else:
        o.text = text
    if reading.content(host, o)[0] != text:
        raise HostError("the text of %s reads back differently" % name)


def rename(host, scope, name, handle, after):
    o = host.child(scope, name, handle)
    if host.root(scope).op(after) is not None:
        raise HostError("the name %s is taken" % after)
    own = after.rpartition("/")[2]
    o.name = own
    if o.name != own:
        raise HostError("TouchDesigner named the operator %s instead of %s" % (o.name, after))


def delete(host, scope, name, handle):
    o = host.child(scope, name, handle)
    if name == ROOT:
        panel.set_controls(host, o, None, name)
        host.unmark(o, scope)
        return
    r = host.record(o) or {}
    logical = r.get("id")
    # What is inside a component from a file belongs to the file.
    if o.isCOMP and not r.get("tox"):
        # A master may go before its clone, whose copies were compared with it before the first step.
        left = reading.immune(o) if reading.is_clone(host, o) else reading.strangers(host, o)
        if left:
            raise HostError("%s still has contents: %s" % (name, ", ".join(left[:5])))
    host.handle(o)
    o.destroy()
    if host.root(scope).op(name) is not None:
        raise HostError("%s still exists" % name)
    host.forget(scope, logical)


def _put(o, at):
    """Moves an operator. What TouchDesigner docked at it, such as the DATs of a shader, goes along, which it does by itself only for a mouse."""
    by = at[0] - o.nodeX, at[1] - o.nodeY
    for x in o.docked:
        x.nodeX, x.nodeY = x.nodeX + by[0], x.nodeY + by[1]
    o.nodeX, o.nodeY = at


def arrange(host, scope, positions, notes):
    """Moves managed operators and brings the notes of this project to the given set. Other operators and notes stay."""
    root = host.root(scope)
    found, good, _, open_ = host.operators(root, scope)
    homes = dict({"": root}, **open_)
    moved = 0
    for name, o in found.items():
        # Where a person put an operator before the program took it over, it stays.
        at = positions.get(name) if o.id in good and not host.record(o).get("adopted") else None
        if at is not None and [o.nodeX, o.nodeY] != at:
            _put(o, at)
            moved += 1
    mine = _notes(host, scope, homes, {(n.get("in", ""), n["key"]) for n in notes})
    for n in notes:
        o = mine.get(n["key"])
        if o is None:
            home = homes.get(n.get("in", ""))
            if home is None:
                raise HostError("there is no component %s for a note" % n["in"])
            o = _new_note(home, scope, n["key"])
        _set_note(o, n)
    return {"moved": moved, "notes": len(notes)}


def _notes(host, scope, homes, wanted):
    """The notes of this project by key. Those that are not wanted at their place any more, and copies, go."""
    mine = {}
    for home, o in [(h, x) for h, c in homes.items() for x in c.ops("*", includeUtility=True)]:
        r = host.record(o)
        if o.OPType != "annotateCOMP" or r is None or r.get("project") != scope.project or not isinstance(r.get("note"), str):
            continue
        if r["note"] in mine or (home, r["note"]) not in wanted:
            o.destroy()
        else:
            mine[r["note"]] = o
    return mine


def _new_note(home, scope, key):
    o = home.create("annotateCOMP", "note_" + re.sub(r"\W", "_", key))
    o.store(KEY, {"v": 1, "project": scope.project, "note": key})
    # A utility operator is not part of the network that plans describe.
    o.utility = True
    if any(x.id == o.id for x in home.children):
        o.destroy()
        raise HostError("notes cannot be kept apart from the network in this TouchDesigner")
    return o


def _set_note(o, n):
    o.nodeX, o.nodeY, o.nodeWidth, o.nodeHeight = n["box"]
    r, g, b = n["color"]
    for k, v in (
        ("Mode", "annotate"), ("Titletext", n["title"]), ("Bodytext", n["text"]), ("Titleheight", 40), ("Bodyfontsize", 16), ("Bodywordwrap", True),
        ("Backcolorr", r), ("Backcolorg", g), ("Backcolorb", b),
    ):  # fmt: skip
        p = o.par[k]
        if p is not None and p.val != v:
            p.val = v
