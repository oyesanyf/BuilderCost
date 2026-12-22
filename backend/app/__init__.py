"""Builder Cost Estimator FastAPI backend package."""

import os
import platform


def _disabled_wmi_query(*_args, **_kwargs):
    raise OSError("WMI query disabled to prevent stalled winmgmt RPC hangs")


if os.name == "nt" and hasattr(platform, "_wmi_query"):
    # Avoid CPython 3.12-3.14 platform.system() / pypdfium2 import hanging indefinitely
    # when Windows WMI (winmgmt) is busy; stdlib catches OSError and falls back to sys.getwindowsversion().
    platform._wmi_query = _disabled_wmi_query  # type: ignore[attr-defined]
