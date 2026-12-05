"""Run the SDK's idf.py, but when it is about to start TOOL, write that
tool's command line as JSON to OUTPUT and stop instead.

Usage: python idf_py_capture.py OUTPUT TOOL IDF_PY [IDF_PY_ARGS...]

idf-next uses this for `idf monitor`: idf.py decides esp-idf-monitor's
arguments, as the SDK in use does it, and idf then runs the monitor itself
(so that it can exec it, and give it `idf` as the command to rebuild with).
"""

import json
import os
import runpy
import sys

output, tool, idf_py = sys.argv[1:4]
sys.argv = [idf_py, *sys.argv[4:]]
sys.path.insert(0, os.path.dirname(os.path.abspath(idf_py)))

from idf_py_actions import tools  # noqa: E402

run = tools.RunTool.__call__


def capture(self):  # type: ignore[no-untyped-def]
    if self.tool_name != tool:
        return run(self)
    with open(output, "w") as f:
        json.dump(
            {
                "args": [str(a) for a in self.args],
                "cwd": str(self.cwd),
                "env": self.env or {},
            },
            f,
        )
    os._exit(0)


tools.RunTool.__call__ = capture
runpy.run_path(idf_py, run_name="__main__")
sys.exit(f"idf.py finished without starting {tool}")
