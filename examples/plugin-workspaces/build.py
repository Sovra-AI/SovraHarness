"""Refresh the two self-contained example bundles and their exact asset hashes.

Publish either example folder as a GitHub repository. People installing it in
Sovra need no build tools, server or internet connection to use its sample data.
"""

import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent
EXAMPLES = {
    "stock-chart": ("Watch sample prices", "Explore sample price charts, keep a watchlist and save your notes."),
    "project-board": ("Plan a small project", "Keep a simple project board with tasks you can move from planned to done."),
}
for folder, (title, description) in EXAMPLES.items():
    package = ROOT / folder
    (package / "workspace" / "styles.css").write_bytes((ROOT / "shared.css").read_bytes())
    assets = {
        f"workspace/{name}": hashlib.sha256((package / "workspace" / name).read_bytes()).hexdigest()
        for name in ("index.html", "app.js", "styles.css")
    }
    manifest = dict(api_version=3, title=title, description=description, entry="workspace/index.html", state_version=1, assets=assets)
    (package / "sovra-workspace.json").write_text(json.dumps(manifest, indent=2) + "\n")

# The public starter contains this same tested workspace, not a second hand-maintained copy.
template = ROOT.parent / "plugin-template"
for name in ("index.html", "app.js", "styles.css"):
    (template / "workspace" / name).write_bytes((ROOT / "stock-chart" / "workspace" / name).read_bytes())
(template / "sovra-workspace.json").write_bytes((ROOT / "stock-chart" / "sovra-workspace.json").read_bytes())
