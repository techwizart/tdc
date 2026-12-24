#!/usr/bin/env python3
"""Writes the cook contracts of a TouchDesigner build from its offline help and its catalog.

    python3 -I tools/schema/gen_cook.py BUNDLE CATALOG.json OUT.json [--check]

Parses text only. A fact is `documented` only with a sentence that is found on the page; the program stops if it is
not there. Facts that follow from a naming pattern, from missing time words or from knowledge of the operator are
`inferred` and name their rule. Everything else is left out, which means unknown.
"""
import html
import json
import pathlib
import re
import sys

ORDER = ["unknown", "inferred", "documented"]


def text_of(path):
    s = path.read_text("utf-8", "replace")
    i = s.find("mw-parser-output")
    s = s[max(i, 0) :]
    s = re.sub(r"(?s)<(script|style).*?</\1>", "", s)
    s = re.sub(r"<(p|li|h\d|tr|br|div)(?=[ >/])", r"\n<\1", s)
    t = html.unescape(re.sub(r"<[^>]*>", "", s))
    return "\n".join(x for x in (" ".join(l.split()) for l in t.split("\n")) if x)


class Book:
    def __init__(self, bundle, classes):
        self.dir = bundle / "OfflineHelp/https.docs.derivative.ca"
        self.cache, self.classes, self.evidence = {}, classes, {}

    def page(self, name):
        if name not in self.cache:
            p = self.dir / name
            self.cache[name] = text_of(p) if p.is_file() else ""
        return self.cache[name]

    def own(self, cls):
        """Text of the page of a class without the parts that are equal on every page."""
        t = self.page(self.classes[cls].get("doc") or "-")
        # The tables of information channels talk about cooks on every page.
        i = t.find("\ntotal_cooks -")
        t = t[:i] if i > 0 else t
        return t

    def quote(self, page, sentence):
        """Id of a sentence. It must be on the page."""
        if " ".join(sentence.split()) not in " ".join(self.page(page).split()):
            sys.exit("not on %s: %s" % (page, sentence))
        for k, v in self.evidence.items():
            if v.get("page") == page and v.get("quote") == sentence:
                return k
        k = "%s#%d" % (page.removesuffix(".htm"), 1 + sum(v.get("page") == page for v in self.evidence.values()))
        self.evidence[k] = {"page": page, "quote": sentence}
        return k

    def rule(self, k, note):
        self.evidence[k] = {"rule": note}
        return k

    def line(self, cls, pattern):
        """First line of the page that matches, as evidence."""
        page = self.classes[cls].get("doc")
        m = re.search(r"(?m)^.*%s.*$" % pattern, self.own(cls)) if page else None
        return self.quote(page, m[0][:400].rsplit(" ", 1)[0] if len(m[0]) > 400 else m[0]) if m else None


def fact(value, level, *evidence):
    f = {"cases": value} if isinstance(value, list) else {"is": value}
    return dict(f, level=level, evidence=list(evidence))


def case(v, param=None, *values):
    return {"when": {"param": param, "in": list(values)}, "is": v} if param else {"is": v}


def default(v, level, *evidence):
    return {"value": v, "level": level, "evidence": list(evidence)}


ON, OFF = (1, True), (0, False)
D, I = "documented", "inferred"

PURE_CHOP = """mathCHOP limitCHOP functionCHOP nullCHOP selectCHOP mergeCHOP renameCHOP reorderCHOP deleteCHOP replaceCHOP shuffleCHOP
joinCHOP expressionCHOP lookupCHOP switchCHOP crossCHOP copyCHOP trimCHOP shiftCHOP stretchCHOP resampleCHOP sortCHOP angleCHOP
attributeCHOP transformCHOP transformxyzCHOP blendCHOP compositeCHOP patternCHOP waveCHOP fanCHOP interpolateCHOP extendCHOP scurveCHOP
spliceCHOP cycleCHOP warpCHOP outCHOP soptoCHOP dattoCHOP toptoCHOP poptoCHOP analyzeCHOP pulseCHOP constantCHOP""".split()
SLICED_CHOP = """lfoCHOP noiseCHOP lagCHOP filterCHOP speedCHOP springCHOP slopeCHOP trailCHOP triggerCHOP holdCHOP countCHOP delayCHOP
envelopeCHOP passfilterCHOP audiofilterCHOP audiodynamicsCHOP audioparaeqCHOP audiobandeqCHOP audiospectrumCHOP audioenvelopeCHOP
audiooscillatorCHOP audiomixCHOP audiofileinCHOP audiomovieCHOP objectCHOP""".split()
KEEPS = set(SLICED_CHOP) - {"objectCHOP", "audiomixCHOP"}
PANEL_COMP = "buttonCOMP sliderCOMP containerCOMP fieldCOMP listCOMP tableCOMP textCOMP parameterCOMP widgetCOMP selectCOMP opviewerCOMP".split()
# The page mentions time or files, but not as something the operator depends on.
KNOWN_STILL = "levelTOP glslTOP glslmultiTOP glslMAT textDAT tableDAT selectDAT".split()
# The page is silent about time, but the operator shows data of a device, another process or an earlier frame.
DOUBTFUL = """facetrackSOP nuitrackTOP mosysTOP ousterselectTOP oculusriftSOP stypeTOP timemachineTOP viosoTOP substanceselectTOP
opviewerTOP importselectTOP accumulatePOP pointfileselectTOP""".split()
PLAIN_COMP = "geometryCOMP nullCOMP cameraCOMP lightCOMP ambientlightCOMP baseCOMP".split()
TEMPORAL_PARAM = re.compile(
    r"^(active|play|playmode|cue|reset|resetpulse|speed|timeslice|alwayscook|file|rate|prefill|callbacks|freeze|port|device|driver|address|loadonstart|refresh\w*|downloadtype|language|dat|extension)$"
)
TEMPORAL_WORD = re.compile(
    r"(?i)\b(every|each|previous|last|next|per|prior) (frame|cook)|real-?time (mode|input|data)|timeline|\bcache|(?<!normalized )\bdevices?\b|webcam|network (socket|port)|python (script|callback|member)|runs? a script|feedback loop|\bsimulation|over time|frame rate|plug-?in|\bstream(s|ing)?\b"
)
IN = re.compile(r"in(CHOP|TOP|DAT|SOP|POP|COMP)$")
OUT = re.compile(r"out(CHOP|TOP|DAT|SOP|POP|COMP)$")
NOT_IN = "inversekinCHOP joinCHOP joinSOP skinPOP skinSOP cornerpinTOP pangolinCHOP".split()
NOT_OUT = "layoutTOP engineoutCHOP engineoutDAT engineoutPOP engineoutTOP".split()
FILE_IN = "fileinCHOP fileinDAT fileinPOP fileinSOP alembicinPOP gltfinCOMP photoshopinTOP".split()


def build(bundle, catalog):
    classes = catalog["classes"]
    b = Book(bundle, classes)
    q = lambda page, s: b.quote(page + ".htm", s)  # noqa: E731
    has = lambda c, p: p in classes[c]["params"]  # noqa: E731

    pull = q("Cook", "When a node receives a cook request, it requests that all of its inputs cook, which may or may not cause them to cook.")
    two = q("Cook", "For a node to cook two things need to be true: (1) The node needs to have a cook request (something asking it to cook), and (2) it needs to have a reason to cook.")
    lazy = q("Cook", "Almost all operators will only cook when something is interested in their data.")
    timed = q("Cook", "The node is time dependent, that is to say each frame it can output different data, even if none of its inputs or parameters change (like the Time Slice CHOP, or a Video Device In TOP).")
    outs = q("Cook", "Some nodes, specifically nodes like the Movie File Out TOP, Touch Out OPs and other *Out OPs will cook every frame, regardless of any of their inputs or parameters changing.")
    ins = q("Cook", "Other nodes, if asked to cook, will cook even if none of their inputs or parameters have changed. These are mainly special nodes like the Render TOP, and *In OPs (like the Touch In and Pipe In CHOPs, but not In CHOPs and In SOPs).")
    still = q("Cook", "if you are looking at the viewer for a default Constant CHOP (one channel with no expressions), that node is constantly getting cook requests (every time the UI redraws for example), but it never cooks, because it has no reason to cook.")
    sliced = q("Time_Slicing", "Time Sliced CHOPs cook whenever the Timeline is moved forward.")
    whole = q("Time_Slicing", "Most CHOPs do not need Time Slice capability; they will work on time sliced input in the same manner that they would on normal channel data.")
    states = q("Time_Slicing", "The Time Slice option is provided for CHOPs that perform operations that read or modify other samples in the channel other than the current sample, or that maintain internal states.")
    known = b.rule("known-operator", "general knowledge of the operator; its page neither confirms nor contradicts it")
    silent = b.rule("no-time-words", "the page describes no dependence on time, devices or scripts, and the catalog has no parameter for one")
    naming = b.rule("in-out-name", "the class name follows the pattern of the operators that the help calls *In OPs and *Out OPs")
    family = b.rule("family", "assumed for the whole operator family")

    rules = {
        "request_and_reason": fact("yes", D, two),
        "request.wire": fact("yes", D, q("Cook", "A node connected to that node's output wants to cook."), pull),
        "request.reference": fact("yes", D, q("Cook", "A node referencing that node via a parameter wants to cook.")),
        "request.expression": fact("yes", I, b.rule("expression-request", "an expression reads the operator through a parameter; the help names references via a parameter")),
        "request.export": fact("yes", D, q("Cook", "A node that a CHOP or DAT is exporting to wants to cook.")),
        "request.bind": fact("yes", I, b.rule("bind-request", "a bound parameter reads its source like a reference")),
        "request.viewer": fact("yes", D, q("Cook", "A viewer is looking at the node's data.")),
        "request.cook": fact("yes", D, q("Cook", "Calling the cook() method on an OP.")),
        "reason.wire": fact("yes", D, q("Cook", "One of that node's inputs has cooked.")),
        "reason.reference": fact("yes", D, q("Cook", "A node it points to via a parameter has cooked.")),
        "reason.expression": fact("yes", D, q("Cook", "A node that one of its parameter's expressions points to has cooked.")),
        "reason.export": fact("yes", I, b.rule("export-reason", "a new exported value is a changed parameter")),
        "reason.bind": fact("yes", I, b.rule("bind-reason", "a new bound value is a changed parameter")),
        "reason.parameter": fact("yes", D, q("Cook", "One of the node's parameters change.")),
        "reason.time": fact("yes", D, timed),
        "reason.first": fact("yes", I, b.rule("first-cook", "an operator without a result has to cook once when it is asked")),
        "once_per_pass": fact("yes", I, b.rule("one-cook-per-reason", "a second request in a frame finds no new reason, so the result is used again")),
        "lock": fact("no", D, q("Lock_Flag", "If a node is locked, it will not cook and its data will not update when inputs or parameters change.")),
        "bypass": fact("first", D, q("Bypass_Flag", "Regardless of how many inputs an operator has, the first input is passed through."), q("Bypass_Flag", "when bypassed, the network will cook the same as if this operator were deleted.")),
        "cooking_off": fact("no", D, q("Cooking_Flag", "When the Cooking flag is on, it disables the cooking of the component's internal network."), q("Cooking_Flag", "The only difference is none of the nodes will cook when cooking is off, consuming 0 msec time.")),
        "slice_limit_ms": fact(200, D, q("Time_Slicing", "The default maximum is 200ms.")),
        "slice_length": fact("frames_since_last_cook", D, q("Time_Slicing", "The amount of time that the Timeline jumps ahead is the size of the current Time Slice.")),
        "display_roots": fact("every_frame", D, q("Cook", "All your display devices that want an image every frame will pull all the TOPs and other OPs that contribute to a frame of image.")),
    }

    base = {
        "runs": fact("yes", D, two),
        "demand": fact("none", I, lazy),
        "inputs": fact("all", D, pull),
        "output": fact("cook", D, rules["reason.wire"]["evidence"][0]),
        "delayed": fact({}, I, family),
        "through": fact("no", I, family),
        "transfer": fact("none", I, family),
    }
    bypass = b.rule("pop-bypass", "the parameter Bypass of the POP family acts like the bypass flag")
    families = {
        "TOP": {"domain": fact("gpu", D, q("TOP", "All calculations for TOPs are performed on the system's GPU."))},
        "POP": {
            "domain": fact("gpu", D, q("POP", "POPs (Point Operators) is an Operator Family that works with 3D geometry or any general numeric data, runs on GPU-accelerated graphics cards or chips")),
            "through": fact([case("yes", "bypass", *ON), case("no")], I, bypass),
            "defaults": {"bypass": default(0, I, bypass)},
        },
        "CHOP": {"domain": fact("cpu", I, family)},
        "SOP": {"domain": fact("cpu", D, q("Optimize", "As a SOP, the CPU needs to apply a transform to every point."))},
        "DAT": {"domain": fact("cpu", D, q("POP_to_DAT", "Because POP data is on the GPU and DAT tables are on the CPU, there may be a pause caused by the GPU to CPU transfer."))},
        "MAT": {"domain": fact("gpu", I, family)},
        "COMP": {"domain": fact("cpu", I, family)},
    }

    slice_cases = [case("timeline", "timeslice", *ON), case("never")]
    behaviors = {
        "still": {"time": fact("never", I, silent), "state": fact("none", I, silent), "effects": fact("none", I, silent)},
        "still_chop": {
            "time": fact(slice_cases, I, sliced, whole), "state": fact("none", I, whole), "effects": fact("none", I, known),
            "slice": fact([case("sliced", "timeslice", *ON), case("whole")], I, whole),
            "defaults": {"timeslice": default(0, I, whole)},
        },
        "sliced_chop": {
            "time": fact(slice_cases, D, sliced), "effects": fact("none", I, known),
            "slice": fact([case("sliced", "timeslice", *ON), case("whole")], D, sliced),
            "defaults": {"timeslice": default(1, I, states)},
        },
        "keeps_state": {"state": fact("kept", I, states)},
        "device_in": {"time": fact("always", I, ins, naming), "effects": fact("reads", I, naming)},
        "file_in": {"effects": fact("reads", I, naming)},
        "device_out": {"demand": fact("every_frame", D, outs), "time": fact("always", D, outs), "effects": fact("writes", I, naming)},
        "script": {"effects": fact("code", I, known)},
        "events": {"effects": fact("code", I, q("Cook", "All the \"Execute\" DATs respond to events they receive, and via their python callback functions, they can cause parameters of other operators to change or other operators to cook."))},
    }  # fmt: skip

    out = {}

    def put(cls, *behavior, **own):
        if cls not in classes:
            print("not in the catalog: " + cls, file=sys.stderr)
            return
        c = out.setdefault(cls, {"is": []})
        c["is"] += [x for x in behavior if x not in c["is"]]
        d = own.pop("defaults", None)
        c.update(own)
        if d:
            c.setdefault("defaults", {}).update(d)

    for c in PURE_CHOP:
        put(c, "still_chop")
    for c in SLICED_CHOP:
        put(c, "sliced_chop", *(["keeps_state"] if c in KEEPS else []))
    put("constantCHOP", time=fact("never", D, still, q("Time_Slicing", "In contrast, the Constant CHOP is not time sliced - it it always one sample long.")))
    put("timesliceCHOP", time=fact("timeline", D, timed), state=fact("kept", D, q("Time_Slice_CHOP", "Linear linear - Sample the input at the current time each cook and interpolate from the last cook value to this current value.")), effects=fact("none", I, known), slice=fact("sliced", D, timed))
    put("timelineCHOP", time=fact("timeline", I, known), state=fact("none", I, known), effects=fact("none", I, known))
    put("lfoCHOP", time=fact(slice_cases, D, q("Wave_CHOP", "It is superceded by the LFO CHOP which gives an endless stream of waves that is Time Sliced"), sliced))
    for c in ("speedCHOP",):
        put(c, defaults={"timeslice": default(1, D, q("Speed_CHOP", "By default, the Speed CHOP is time-sliced, so it keeps adding/subtracting to the output each frame it cooks."))})
    put("audiofileinCHOP", effects=fact("reads", I, naming), slice=fact("sliced", D, q("Audio_File_In_CHOP", "It always outputs time sliced audio data.")))

    # Names. The help excludes the plain interface operators by name.
    for c, v in classes.items():
        if v["family"] == "MAT":
            continue
        if IN.search(c) and c not in NOT_IN and c not in out and not re.fullmatch(r"in[A-Z]+", c):
            put(c, "file_in" if c in FILE_IN else "device_in")
        if OUT.search(c) and c not in NOT_OUT and c not in out and not re.fullmatch(r"out[A-Z]+", c):
            put(c, "device_out")
    # Their data comes from the wires of the component around the network, which nobody describes here.
    for c in classes:
        if re.fullmatch(r"in(CHOP|TOP|SOP|POP|DAT|MAT)", c):
            put(c, time=fact("unknown", "unknown"), state=fact("none", I, known), effects=fact("none", I, known), interface=fact("yes", I, known))
    for c in ("touchinCHOP", "pipeinCHOP"):
        put(c, time=fact("always", D, ins))
    put("videodeviceinTOP", time=fact("always", D, timed))
    put("renderTOP", time=fact("always", D, ins), state=fact("none", I, known), effects=fact("none", I, known))
    like_render = b.rule("like-render", "assumed to behave like the Render TOP; its page does not say so")
    put("rendersimpleTOP", time=fact("always", I, like_render), state=fact("none", I, known), effects=fact("none", I, known))
    put("renderpassTOP", time=fact("always", I, like_render), effects=fact("none", I, known))

    # Sentences on the page of the class itself.
    for c, v in classes.items():
        for p, words in (("cookalways", "Cook Every Frame cookalways -"), ("alwayscook", "(Cook Always|Always Cook) alwayscook -")):
            if has(c, p) and (e := b.line(c, words)):
                # "Forces" means that it needs no other reason.
                old = out.get(c, {}).get("time")
                rest = old["cases"] if old and "cases" in old else [case(old["is"] if old else "unknown" if not OUT.search(c) else "never")]
                put(c, demand=fact([case("every_frame", p, *ON), case("none")], D, e), time=fact([case("always", p, *ON), *rest], D if OUT.search(c) else I, e))
                d = default(1, I, outs) if OUT.search(c) else None
                if d:
                    put(c, defaults={p: d})
                else:
                    put(c, defaults={p: default(0, I, family)})
        if has(c, "active") and (e := b.line(c, "While On, .*the CHOP will cook every frame")):
            off = b.line(c, "When set to Off it will not cook")
            put(c, time=fact([case("never", "active", *OFF), case("always")], D, e), runs=fact([case("no", "active", *OFF), case("yes")], D, off or e), defaults={"active": default(1, I, known)})
        if has(c, "downloadtype") and (e := b.line(c, "Download Type downloadtype -")):
            put(c, transfer=fact([case("immediate", "downloadtype", "immediate"), case("next_frame", "downloadtype", "nextframe"), case("unknown")], D, e))
    put("poptoDAT", defaults={"downloadtype": default("nextframe", D, q("POP_to_DAT", "The default for Download Type is Next Frame (Fast) which causes minimal delay but the DAT is displayed one Time Slice later."))})

    # Conditional execution.
    branch = b.rule("inactive-branch", "an input that is not selected is assumed not to be asked; the help states the selection but not what happens to the other inputs")
    pick = {"switchCHOP": ("index", "Switch_CHOP", "It selects one of the input CHOPs by index and copies it exactly."),
            "switchTOP": ("index", "Switch_TOP", "The Switch TOP is a multi-input operator which lets you switch which input is passed through using the Input parameter."),
            "switchSOP": ("input", "Switch_SOP", "The output of this SOP is specified by the Select Input field."),
            "switchPOP": ("index", "Switch_POP", "It uses a numeric parameter, Index, to choose the input, with 0 referring to the first input."),
            "switchDAT": ("index", "Switch_DAT", "The Switch DAT is a multi-input operator which lets you choose which input is output by using the Input parameter.")}  # fmt: skip
    for c, (p, page, s) in pick.items():
        one = {"index": p}
        mix = {"index": p, "blend": True}
        cases = [case(one)]
        if c == "switchCHOP":
            cases = [case("indexed_by_first", "indexfirst", *ON), case(one)]
            put(c, defaults={"indexfirst": default(0, I, known)})
        elif has(c, "blend"):
            cases = [case(mix, "blend", *ON), case(one)]
            put(c, defaults={"blend": default(0, I, known)})
        put(c, inputs=fact(cases, I, q(page, s), branch), time=fact("never", I, silent) if c != "switchCHOP" else out[c].get("time", fact(slice_cases, I, sliced, whole)),
            state=fact("none", I, known), effects=fact("none", I, known), defaults={p: default(0, I, known)})  # fmt: skip
    weights = lambda *e: fact("weighted", D, *e)  # noqa: E731
    put("blendCHOP", inputs=weights(q("Blend_CHOP", "Note: This CHOP is optimized and doesn't cook inputs that have zero weight.")))
    put("blendSOP", inputs=weights(q("Blend_SOP", "The Blend SOP now only cooks non-zero-weighted inputs.")))
    put("layermixTOP", inputs=weights(q("Layer_Mix_TOP", "Setting a layer's opacity to 0 can be used to optimize the Layer Mix TOP to stop wired input nodes from cooking if it isn't being displayed.")))

    # Null CHOP: the documented barrier.
    always = q("Null_CHOP", "Always always - This node and dirty upstream nodes will cook every frame. Downstream nodes will recook every frame their data is requested.")
    select = q("Null_CHOP", "This option can optimize your network by reducing the number of cooks downstream if the upstream CHOP has inputs that are time dependent or changes often, but output is mostly static")
    eager = q("Null_CHOP", "The downside is that the nodes upstream of the Null will cook whenever something changes, even if no data is requested downstream.")
    put("nullCHOP",
        demand=fact([case("every_frame", "cooktype", "always", "selective"), case("none")], D, always, eager),
        time=fact([case("always", "cooktype", "always"), case("timeline", "timeslice", *ON), case("never")], D, always, sliced),
        output=fact([case("change", "cooktype", "selective"), case("cook")], D, select),
        defaults={"cooktype": default("auto", I, known)})  # fmt: skip

    # Feedback.
    put("feedbackTOP", delayed=fact({"params": ["top"]}, I, q("Feedback_TOP", "Target TOP top - Specifies a TOP for feedback to use as its source when activated."), known),
        time=fact("never", I, known), state=fact("kept", D, q("Feedback_TOP", "When feedback is activated (Bypass Feedback parameter = 0) the Feedback TOP will output an image stream sourced from its Target TOP.")), effects=fact("none", I, known))  # fmt: skip
    put("feedbackCHOP", delayed=fact([case({}, "reset", *ON), case({"wires": True})], D, q("Feedback_CHOP", "It simply copies its input without cooking it first.")),
        time=fact(slice_cases, I, sliced), state=fact("kept", D, q("Feedback_CHOP", "The Feedback CHOP stores channels from the current frame to be used in a later frame, without forcing recooking back one frame.")),
        effects=fact("none", I, known), defaults={"reset": default(0, I, known), "timeslice": default(1, I, states)})  # fmt: skip
    put("feedbackPOP", delayed=fact({"params": ["targetpop"]}, D, q("Feedback_POP", "Target POP targetpop - A reference to a POP node downstream in the network whose data is retrieved one frame later.")),
        time=fact([case("never", "play", *OFF), case("unknown")], D, q("Feedback_POP", "Both actions stop nodes along the chain from further cooking.")),
        state=fact("kept", D, q("Feedback_POP", "This allows existing POP data to be incrementally modified frame after frame.")), effects=fact("none", I, known))  # fmt: skip

    # Observers and special operators.
    peek = q("Info_CHOP", "When Passive is Off the Info CHOP will cook the Operator it is pointing to before querying its values.")
    quiet = q("Info_CHOP", "When Passive is On it will not force a cook.")
    put("infoCHOP", references={"op": fact([case("no", "passive", *ON), case("yes", "passive", *OFF), case("unknown")], D, peek, quiet)}, effects=fact("none", I, known), state=fact("none", I, known))
    put("infoDAT", references={"op": fact([case("no", "passive", *ON), case("yes", "passive", *OFF), case("unknown")], I, q("Info_DAT", "If on, the data may or may not be out-of-date, and the Info DAT may require a forced cook to update its contents."))}, effects=fact("none", I, known))
    put("parameterexecuteDAT", references={"op": fact("no", D, q("Parameter_Execute_DAT", "Unlike other execute DATs, the Parameter Execute DAT does not cook the node that it is watching, to avoid issues with recursive updates."))})
    put("opfindDAT",
        demand=fact([case("every_frame", "activecook", "always"), case("none", "activecook", "off"), case("unknown")], D, q("OP_Find_DAT", "Always always - Continually cook this operator repeatedly for update cases that might be missed.")),
        runs=fact([case("no", "activecook", "off"), case("yes")], D, q("OP_Find_DAT", "Off off - This stops the operator from cooking altogether.")))  # fmt: skip
    put("timerCHOP",
        demand=fact([case("every_frame", "active", "always"), case("none", "active", "never"), case("unknown")], D, b.line("timerCHOP", "Active active -")),
        runs=fact([case("no", "active", "never"), case("yes")], D, b.line("timerCHOP", "Active active -")),
        time=fact([case("never", "active", "never"), case("always", "active", "always"), case("unknown")], I, b.line("timerCHOP", "Active active -")),
        state=fact("kept", I, known), effects=fact("code", I, known))  # fmt: skip
    put("cacheTOP", state=fact("kept", D, q("Cache_TOP", "The Cache TOP stores a sequence of images into GPU memory.")), effects=fact("none", I, known))
    put("texture3dTOP", state=fact("kept", D, q("Texture_3D_TOP", "The Texture 3D TOP replaces one slice of its 3D data with its input every frame.")), effects=fact("none", I, known))
    put("trailCHOP", state=fact("kept", D, q("Trail_CHOP", "The Trail CHOP displays a history of its input channels back in time.")))
    put("windowCOMP", demand=fact("unknown", "unknown"), effects=fact("writes", I, known))
    put("moviefileinTOP", time=fact([case("never", "play", *OFF), case("always")], I, ins, known), defaults={"play": default(1, I, known)}, state=fact("kept", I, known))
    sim = b.line("bulletsolverCOMP", "Always Simulate alwayssim -")
    put("bulletsolverCOMP", demand=fact([case("every_frame", "alwayssim", *ON), case("none")], D, sim), state=fact("kept", I, known))
    scripts = q("Script_CHOP", "So every time that any Script OP runs it will make a list of operators, parameters, nodes etc that it depends upon, and when they change, the Script OP will re-cook.")
    for c, v in classes.items():
        if re.fullmatch(r"(script|cplusplus)[A-Z]+", c):
            put(c, "script", **({"output": fact("cook", I, scripts)} if c.startswith("script") else {}))
        elif c.endswith("executeDAT") or c in ("chopexecuteDAT", "executeDAT"):
            put(c, "events")
        elif c.startswith("glsl") and v["family"] != "MAT":
            put(c, state=fact("unknown", "unknown"))
    touched = q("Cook", "A user interacts with it, but only if it is a Panel Component.")
    for c in PANEL_COMP:
        put(c, time=fact("never", I, touched), effects=fact("none", I, known))
    for c in KNOWN_STILL:
        put(c, time=fact("never", I, known), effects=fact("code" if c.startswith("glsl") else "none", I, known))
    for c in PLAIN_COMP:
        put(c, time=fact("never", I, known), state=fact("none", I, known), effects=fact("none", I, known))

    # Everything else of the image, geometry, table and material families whose page is silent about time.
    for c, v in classes.items():
        if v["family"] in ("CHOP", "COMP") or not v.get("doc"):
            continue
        have = out.get(c, {})
        if have.get("is") or "time" in have or c.startswith("script") or c in DOUBTFUL:
            continue
        if any(TEMPORAL_PARAM.match(p) for p in v["params"]) or TEMPORAL_WORD.search(b.own(c)):
            continue
        put(c, "still", **({"effects": fact("code", I, known)} if c.startswith("glsl") else {}))
    used = set()

    def walk(x):
        if isinstance(x, dict):
            used.update(x.get("evidence", []) if isinstance(x.get("evidence"), list) else [])
            for y in x.values():
                walk(y)
        elif isinstance(x, list):
            for y in x:
                walk(y)

    walk([rules, base, families, behaviors, out])
    return {
        "format": "tdl.cook/1", "name": "offline", "revision": 1, "builds": [catalog["build"]],
        "evidence": {k: v for k, v in sorted(b.evidence.items()) if k in used},
        "rules": rules, "default": base, "families": families, "behaviors": behaviors,
        "classes": {k: {x: y for x, y in v.items() if y != []} for k, v in sorted(out.items())},
    }  # fmt: skip


def main():
    bundle, catalog, target = map(pathlib.Path, sys.argv[1:4])
    v = build(bundle, json.loads(catalog.read_text("utf-8")))
    lines = []
    for k, x in v.items():
        if k in ("evidence", "rules", "default", "families", "behaviors", "classes"):
            rows = ",\n".join("  %s: %s" % (json.dumps(a), json.dumps(y, ensure_ascii=False)) for a, y in x.items())
            lines.append(" %s: {\n%s\n }" % (json.dumps(k), rows))
        else:
            lines.append(" %s: %s" % (json.dumps(k), json.dumps(x)))
    text = "{\n" + ",\n".join(lines) + "\n}\n"
    if "--check" in sys.argv[4:]:
        sys.exit(0 if target.read_text("utf-8") == text else "%s is not what the bundle gives" % target)
    target.write_text(text, "utf-8")
    print("%d classes, %d pieces of evidence" % (len(v["classes"]), len(v["evidence"])))


if __name__ == "__main__":
    main()
