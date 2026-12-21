"""Builder Cost Estimator FastAPI backend package."""

import os
import platform

if os.name == "nt" and hasattr(platform, "_wmi"):
    # Avoid CPython 3.13/3.14 platform.system() / pypdfium2 import hanging indefinitely
    # when Windows WMI (winmgmt) is busy; stdlib falls back cleanly to sys.getwindowsversion().
    platform._wmi = None  # type: ignore[attr-defined]
