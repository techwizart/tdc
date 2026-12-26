"""Puts another version of a component file in the place of the old one, and says before which approvals that needs."""
from . import reading, shapes, toxfile, uses, writing
from .rules import SWITCHES, HostError, carries, loss, tox


def upgrade_needs(host, scope, name, logical, sha, fields, users, mine):
    """(reason why the component cannot be replaced or None, approvals that it needs). `fields` are those that the program sets, `mine` the
    names of its operators."""
    o = host.child(scope, name)
    r, new = host.record(o), toxfile.probe_tox(host, sha)["about"]
    x = reading.opaque(host, o, r, None, False)
    x.pop("flags", None)
    if any(c.connections for c in o.inputCOMPConnectors + o.outputCOMPConnectors):
        x["component_wires"] = True
    if x:
        return "%s cannot be replaced: it has %s" % (name, ", ".join(sorted(x))), []
    if new["class"] != o.OPType:
        return "%s is a %s and the new file holds a %s; give it another :id" % (name, o.OPType, new["class"]), []
    params, needs = new["interface"]["params"], ["state:" + logical]
    up, rows = o.parent(), toxfile.public(host, o, r, users)
    for p in o.pars("*"):
        n, row = p.name, rows.get(p.name)
        if p.isCustom and row is None:
            continue
        by_hand = _by_hand(host, up, p, r, fields)
        how = carries(row if by_hand else dict(row, driver=None), params.get(n)) if row else "yes"
        if how != "yes":
            if by_hand or row["used"]:
                needs.append(loss(how, logical, n))
        elif by_hand and reading.driver(host, up, p)["mode"] not in ("constant", "expression", "bind"):
            return "%s.%s is driven by a channel export, which cannot be carried over to the new version; remove the export first" % (name, n), []
    lost = _lost_reader(host.root(scope), o, new["outputs"], mine)
    if lost:
        return "%s reads output %d of %s, which the new file does not have" % (*lost, name), []
    return None, needs


def _by_hand(host, up, p, r, fields):
    """Whether a person gave the parameter what it holds: neither the file nor the program did."""
    return reading.holds_value(host, p) and toxfile.moved_from(host, up, p, r["tox"]["start"]) and "par." + p.name not in fields


def _lost_reader(root, o, outputs, mine):
    """A wire of an operator that the program does not manage, which cannot follow to a connector that is gone or has another family: (its path,
    the number of the output). `outputs` are the families of the new connectors."""
    for k, c in enumerate(o.outputConnectors):
        for w in c.connections:
            if reading.local(root, w.owner) in mine:
                continue
            if k >= len(outputs) or c.outOP is not None and outputs[k] not in ("", c.outOP.family):
                return w.owner.path, k
    return None


def replace(host, scope, name, handle, text, params, yes, mine):
    """Puts another version of a file in the place of a component. The old one goes last, so until then every failure leaves it as it was.
    `params` are the values of the program, `yes` the approvals, `mine` the names of its operators."""
    old, want = host.child(scope, name, handle), tox(text)
    up, r, root = old.parent(), host.record(old), host.root(scope)
    # Wires that lead to the new one already.
    rewired = []
    new = toxfile.load(host, up, want["sha256"])
    try:
        if new.OPType != old.OPType:
            raise HostError("%s would become a %s" % (name, new.OPType))
        start, names = toxfile.start_values(host, new), [p.name for p in new.customPars]
        _copy_look(old, new)
        _carry_over(host, old, new, r, name, params, yes)
        assigned = {k: v for k, v in (r.get("assigned") or {}).items() if k.startswith("@") or new.par[k] is not None}
        host.mark(new, scope, {"id": r["id"], "assigned": assigned, "tox": toxfile.origin(new, text, r["tox"]["class"], start, names)})
        at = reading.local(root, new)
        for field, v in params.items():
            writing.set_param(host, scope, at, host.handle(new), field[4:], v)
        _wire_inputs(up, old, new)
        for o, i, k in _readers(root, old, new, name, mine):
            rewired.append((o, i, k))
            o.inputConnectors[i].connect(new.outputConnectors[k])
        new.comment, new.color = old.comment, old.color
        for f in SWITCHES:
            have = reading.flag(old, f)
            if have is not None and reading.flag(new, f) != have:
                setattr(new, f, have)
    except Exception:
        for o, i, k in rewired:
            o.inputConnectors[i].connect(old.outputConnectors[k])
        new.destroy()
        raise
    _take_place(host, scope, old, new, name, r["id"])
    return host.handle(new)


def _copy_look(old, new):
    """Place, comment, color, tags and numbers of blocks."""
    new.nodeX, new.nodeY, new.nodeWidth, new.nodeHeight = old.nodeX, old.nodeY, old.nodeWidth, old.nodeHeight
    new.comment, new.color = old.comment or new.comment, old.color
    new.tags = set(new.tags) | set(old.tags)
    if old.dock is not None:
        new.dock = old.dock
    if getattr(old, "expose", None) is not None and new.expose != old.expose:
        new.expose = old.expose
    for s in shapes.sequences(old):
        q = getattr(new.seq, s)
        q.numBlocks = max(q.numBlocks, getattr(old.seq, s).numBlocks)


def _carry_over(host, old, new, r, name, params, yes):
    """What a person set goes over to the new version, or its loss was approved."""
    up = old.parent()
    for p in old.pars("*"):
        if not _by_hand(host, up, p, r, params):
            continue
        to, have = new.par[p.name], reading.driver(host, up, p)
        if p.isCustom:
            how = carries({"type": shapes.declare(p)["type"], "style": str(p.style), "driver": have}, None if to is None else shapes.declare(to))
            if how != "yes":
                if loss(how, r["id"], p.name) not in yes:
                    raise HostError("%s.%s would be lost, and nobody approved that" % (name, p.name))
                continue
        elif to is None:
            raise HostError("%s.%s cannot be carried over" % (name, p.name))
        if not _copy_driver(host, p, to):
            raise HostError("%s.%s is driven by an export, which cannot be carried over" % (name, p.name))
        if reading.driver(host, up, to) != have:
            raise HostError("%s.%s does not take %r in the new version" % (name, p.name, have))


def _copy_driver(host, p, to):
    """Gives `to` what `p` holds, and says whether that is possible."""
    mode = host.modes()
    if p.mode == mode.EXPRESSION:
        to.expr = p.expr
        to.mode = mode.EXPRESSION
    elif p.mode == mode.BIND:
        to.bindExpr = p.bindExpr
        to.mode = mode.BIND
    elif p.mode == mode.CONSTANT:
        to.val = p.val
        if to.mode != mode.CONSTANT:
            to.mode = mode.CONSTANT
    else:
        return False
    return True


def _wire_inputs(up, old, new):
    for i, w in enumerate(reading.inputs(up, old)[:len(new.inputConnectors)]):
        if w is not None:
            source = up.op(w["src"]).outputConnectors[w["out"]]
            if joins(source, new.inputConnectors[i]):
                new.inputConnectors[i].connect(source)


def _readers(root, old, new, name, mine):
    """Inputs that read the old one and can read the new one: (operator, its input, output)."""
    out = []
    for k, c in enumerate(old.outputConnectors):
        for w in c.connections:
            if k < len(new.outputConnectors) and joins(new.outputConnectors[k], w):
                out.append((w.owner, w.index, k))
            elif reading.local(root, w.owner) not in mine:
                raise HostError("%s reads output %d of %s, which the new version does not have" % (w.owner.path, k, name))
    return out


def _take_place(host, scope, old, new, name, logical):
    """Removes the old one and gives the new one its name."""
    own, constant = name.rpartition("/")[2], host.modes().CONSTANT
    host.handle(old)
    users = uses.referring(host, old)
    old.destroy()
    new.name = own
    if new.name != own:
        raise HostError("TouchDesigner named the new version of %s %s" % (name, new.name))
    host.bind(scope, logical, new)
    # Whether TouchDesigner keeps the text of a parameter while the operator is gone is not documented.
    for p, v in users:
        if p.valid and p.mode == constant and p.val != v:
            p.val = v


def joins(source, target):
    """Whether two connectors have the same family, as far as they say it."""
    family = lambda c, x: (None if x is None else x.family) if c.owner.isCOMP else c.owner.family  # noqa: E731
    a, b = family(source, source.outOP), family(target, target.inOP)
    return a is None or b is None or a == b
