"""The optional token, and addresses that are never contacted."""
import json
import os
import unittest

from rig import Rig, install, quiet, td


class Token(Rig):
    SECRET = "correct-horse-battery-staple"
    token_env = "TDL_BRIDGE_TOKEN"
    environment = {"TDL_BRIDGE_TOKEN": SECRET}

    def prepare(self):
        self.edit_file("tdl.toml", "timeout_ms = 60000", 'timeout_ms = 60000\ntoken_env = "TDL_BRIDGE_TOKEN"')
        folder = os.path.join(self.tmp, ".config", "tdl")
        os.makedirs(folder)
        self.hosts = os.path.join(folder, "hosts.toml")
        self.bind(self.url)
        os.environ["TDL_BRIDGE_TOKEN"] = self.SECRET
        self.addCleanup(os.environ.pop, "TDL_BRIDGE_TOKEN", None)
        super().prepare()

    def bind(self, url):
        with open(self.hosts, "w", encoding="utf-8") as f:
            f.write('[[host]]\nurl = "%s"\ntoken_env = "TDL_BRIDGE_TOKEN"\n' % url)

    def test_the_same_graph_with_a_token_and_no_secret_anywhere(self):
        self.assertEqual(self.ok("doctor")["authentication"], "shared token")
        self.sync()
        self.assertEqual(self.op("result1")._value(), 0.5)
        self.settled()
        jobs = self.runtime.dispatcher.executed
        for wrong in ("wrong-secret-of-the-same-size", self.SECRET + "x"):
            self.fails(2, "401", "doctor", env={"TDL_BRIDGE_TOKEN": wrong})
        for broken in ("", "two words", "line\nbreak"):
            self.fails(2, "E801", "doctor", env={"TDL_BRIDGE_TOKEN": broken})
        self.assertEqual(self.runtime.dispatcher.executed, jobs)
        quiet(install.inspect)
        for folder, _, files in os.walk(self.tmp):
            for name in files:
                if name != "hosts.toml":
                    with open(os.path.join(folder, name), "rb") as f:
                        self.assertNotIn(self.SECRET.encode(), f.read(), name)
        self.assertNotIn(self.SECRET, json.dumps(self.runtime.report()))
        self.assertNotIn(self.SECRET, self.stderr)

    def test_rotation_and_return_to_anonymous(self):
        os.environ["TDL_BRIDGE_TOKEN"] = "a-new-secret-after-rotation"
        quiet(install.restart)
        self.fails(2, "401", "doctor")
        self.ok("doctor", env={"TDL_BRIDGE_TOKEN": "a-new-secret-after-rotation"})
        self.edit_file("tdl.toml", 'token_env = "TDL_BRIDGE_TOKEN"', "")
        self.fails(2, "401", "doctor")
        td.op("/tdl_bridge").par.Tokenenv.val = ""
        quiet(install.restart)
        self.ok("doctor")
        self.edit_file("tdl.toml", "timeout_ms = 60000", 'timeout_ms = 60000\ntoken_env = "TDL_BRIDGE_TOKEN"')
        self.fails(2, "authentication is off", "doctor")

    def test_a_broken_setting_never_means_anonymous(self):
        for value in (None, "", "short"):
            os.environ.pop("TDL_BRIDGE_TOKEN", None)
            if value is not None:
                os.environ["TDL_BRIDGE_TOKEN"] = value
            with self.assertRaises(Exception) as e:
                quiet(install.restart)
            self.assertIn("Tokenenv", str(e.exception))
            self.fails(2, "cannot connect", "doctor")

    def test_a_checkout_cannot_redirect_the_token(self):
        if self.url.startswith("http://127."):
            self.edit_file("tdl.toml", self.url, "http://10.9.8.7:9876/mcp")
        else:
            self.bind("http://10.9.8.7:9876/mcp")
        self.fails(2, "is not confirmed", "doctor")


class Addresses(Rig):
    def test_urls_that_are_never_contacted(self):
        good = self.url
        for url in (
            "https://192.168.1.100:9876/mcp", "http://8.8.8.8:9876/mcp", "http://0.0.0.0:9876/mcp", "http://user@192.168.1.100:9876/mcp",
            "http://192.168.1.100:9876/mcp?x=1", "http://192.168.1.100:9876/mcp#x", "http://192.168.1.100/mcp", "http://192.168.1.100:9876/",
            "http://192.168.1.100:09876/mcp", "http://192.168.1.100:99999/mcp", "http://169.254.1.1:9876/mcp", "http://172.32.0.1:9876/mcp",
            "http://example.com:9876/mcp", "http://192.168.001.100:9876/mcp",
        ):  # fmt: skip
            self.edit_file("tdl.toml", good, url)
            code, v = self.tdl("doctor")
            self.assertEqual((code, v["checks"][0]["code"]), (2, "E801"), (url, v))
            self.edit_file("tdl.toml", url, good)


if __name__ == "__main__":
    unittest.main()
