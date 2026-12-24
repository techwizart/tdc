# Test callback. It must never run during a build: running it leaves a marker file.
import os
import pathlib

pathlib.Path(os.environ.get("TDL_TEST_MARKER", "/tmp/tdl-foreign-code-was-executed")).write_text("executed")


def onSetupParameters(scriptOp):
    return


def onCook(scriptOp):
    scriptOp.clear()
    scriptOp.copy(scriptOp.inputs[0])
    return
