"""The walkthrough of `examples/sync`, step by step as its README tells it. What a person does in TouchDesigner happens here on the stand-in."""
import os
import re
import shlex
import unittest

from rig import ROOT, Rig, td


class Walkthrough(Rig):
    example = "sync"

    def setUp(self):
        super().setUp()
        self.said = []

    def at(self, name):
        return td.op("/project1/sync/" + name)

    def run_(self, line, code=0):
        """A command as the README writes it."""
        self.said.append(line)
        got, v = self.tdl(*shlex.split(line)[1:])
        self.assertEqual(got, code, (line, v))
        return v

    def edit(self, old, new):
        self.assertEqual(self.read_file("src/main.tdl").count(old), 1, old)
        self.edit_file("src/main.tdl", old, new)

    def green(self, name="paper", param="colorg"):
        return self.at(name).par[param].val

    def test_every_step_does_what_the_readme_says(self):
        address = "main/dot#par.fillcolorg"
        self.run_("tdl doctor")
        self.run_("tdl send")

        # 1. An update changes only what is different.
        self.edit(":colorb 0.2", ":colorb 0.4")
        self.assertEqual([(o["id"], o["field"]) for o in self.run_("tdl plan")["operations"]], [("main/paper", "colorb")])
        self.run_("tdl send")

        # 2. What you change by hand stays.
        self.at("dot").par.fillcolorg.val = 0.8
        p = self.run_("tdl plan")
        self.assertEqual((p["operations"], list(p["overrides"]["fields"]["main/dot"])), ([], ["par.fillcolorg"]))
        self.edit(":colorr 0.1", ":colorr 0.2")
        self.run_("tdl send")
        self.assertEqual((self.green("paper", "colorr"), self.green("dot", "fillcolorg")), (0.2, 0.8))

        # 3. A conflict is a question.
        self.edit(":fillcolorg 0.4", ":fillcolorg 0.6")
        v = self.run_("tdl send", 3)
        self.assertEqual((v["sent"], [c["address"] for c in v["conflicts"]], v["conflicts"][0]["choices"]), (False, [address], ["source", "live", "pin"]))
        self.run_("tdl sync resolve '%s' live" % address)
        self.run_("tdl send")
        self.assertEqual(self.green("dot", "fillcolorg"), 0.8)

        # 4. Bring an edit into the source.
        self.run_("tdl sync write-back main/dot fillcolorg")
        self.assertIn(":fillcolorg 0.8", self.read_file("src/main.tdl"))
        self.assertEqual(self.run_("tdl plan")["overrides"]["fields"], {})

        # 5. Give a value back, or keep it for good.
        self.at("paper").par.colorg.val = 0.9
        self.run_("tdl sync pull")
        self.run_("tdl sync release main/paper colorg")
        self.run_("tdl send")
        self.assertEqual(self.green(), 0.1)
        self.at("paper").par.colorg.val = 0.5
        self.run_("tdl send")
        self.run_("tdl sync pin main/paper colorg")
        self.edit(":colorg 0.1", ":colorg 0.3")
        self.run_("tdl send")
        self.assertEqual(self.green(), 0.5)

        # 6. Your own operators, and deleted ones.
        td.op("/project1/sync").create("levelTOP", "mine")
        self.at("dot").destroy()
        self.assertTrue(any("main/dot was deleted by hand" in n for n in self.run_("tdl plan")["notes"]))
        self.assertEqual(self.run_("tdl verify", 1)["deleted_by_hand"], ["main/dot"])
        self.run_("tdl sync resolve main/dot source")
        self.run_("tdl send")
        self.assertEqual((self.ok("verify")["network_is_the_program"], self.at("mine") is not None), (True, True))

        # 7. Some changes ask first.
        self.edit(":frequency 0.5", ":frequency 1.0")
        self.assertEqual(self.run_("tdl send", 3)["approvals_missing"], ["state:main/breath"])
        self.run_("tdl send --approve state:main/breath")
        self.assertEqual(self.at("breath").par.frequency.val, 1.0)

        # Nothing stands in the README that was not done here, except for looking.
        with open(os.path.join(ROOT, "examples/sync/README.md"), encoding="utf-8") as f:
            text = f.read()
        written = set(re.findall(r"^tdl .+$", text, re.M)) | {c for c in re.findall(r"`(tdl [^`]+)`", text)}
        others = {"tdl sync resolve '%s' %s" % (address, w) for w in ("source", "pin")}
        self.assertEqual({c for c in written if not c.startswith("tdl observe")} - set(self.said) - others, set())


if __name__ == "__main__":
    unittest.main()
