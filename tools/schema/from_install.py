#!/usr/bin/env python3
"""Makes the operator catalog from an installed TouchDesigner. Reads files only, starts nothing. Needs Python 3.12 or newer and lxml.

usage: from_install.py INSTALL_DIR --build 2025.33230 [--platform Windows] [--out DIR]

INSTALL_DIR is the folder of the installation, for example C:\\Program Files\\Derivative\\TouchDesigner, or a copy of it that holds at
least bin/lib/tdi, Config/TDParameterHelp.json and the folder with the offline help. The result, catalog-N.json and adapters-N.json, goes
to `local/` by default, where scripts/new-project.sh finds it.
"""
import argparse, json, os, pathlib, re, shutil, subprocess, sys, tempfile

REPO = pathlib.Path(__file__).resolve().parents[2]


def find(root, name, good):
    """The first directory or file `name` below root that looks right. Upper and lower case do not matter."""
    for at, dirs, files in os.walk(root):
        dirs.sort()
        for n in dirs + files:
            p = pathlib.Path(at, n)
            if n.lower() == name.lower() and good(p):
                return p
    sys.exit("%s: no `%s` in this folder" % (root, name))


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("install", type=pathlib.Path)
    a.add_argument("--build", required=True, help="as TouchDesigner shows it, for example 2025.33230")
    a.add_argument("--platform", default="Windows")
    a.add_argument("--out", type=pathlib.Path, default=REPO / "local")
    a = a.parse_args()
    if not re.fullmatch(r"\d{4}\.\d+", a.build):
        sys.exit("--build looks like 2025.33230")
    if not a.install.is_dir():
        sys.exit("%s is not a folder" % a.install)
    tdi = find(a.install, "tdi", lambda p: (p / "parTypes.py").is_file())
    params = find(a.install, "TDParameterHelp.json", pathlib.Path.is_file)
    pages = find(a.install, "https.docs.derivative.ca", pathlib.Path.is_dir)
    n = a.build.split(".")[1]
    with tempfile.TemporaryDirectory() as t:
        t = pathlib.Path(t)
        code, work, made = t / "code", t / "work", t / "made"
        shutil.copytree(REPO / "tools/schema/extract", code)
        work.mkdir()
        made.mkdir()
        shutil.copy(code / "approved.json", work)
        run = "import sys,runpy; c=sys.argv.pop(1); sys.path.insert(0,c); sys.argv[0]=c+'/local.py'; runpy.run_path(sys.argv[0], run_name='__main__')"
        args = [str(p.resolve()) for p in (tdi, params, pages)]
        env = dict(os.environ, PYTHONUTF8="1")
        # -X utf8 and not only the variable: -I ignores the environment.
        subprocess.run([sys.executable, "-I", "-X", "utf8", "-c", run, str(code), *args, "%s %s" % (a.build, a.platform)], cwd=work, env=env, check=True, stdout=sys.stderr)
        subprocess.run(["cargo", "run", "--quiet", "--locked", "--manifest-path", str(REPO / "Cargo.toml"), "--", "schema", "import",
                        str(work / "schema.json"), "--out", str(made)], check=True, stdout=sys.stderr)
        catalog = next(made.glob("td-*.json"))
        a.out.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(catalog, a.out / ("catalog-%s.json" % n))
    adapters = json.loads((REPO / "schemas/adapters/stage-a.json").read_text(encoding="utf-8"))
    adapters["builds"] = [a.build]
    (a.out / ("adapters-%s.json" % n)).write_text(json.dumps(adapters, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    print("%s and %s" % (a.out / ("catalog-%s.json" % n), a.out / ("adapters-%s.json" % n)))


main()
