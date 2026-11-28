import json, sys
from pathlib import Path
with open(sys.argv[2], "a") as notices:
    for pkg in sorted(json.load(open(sys.argv[1]))["packages"], key=lambda p: p["id"]):
        if not pkg["source"]:
            continue
        print(pkg["name"], pkg["version"], pkg["license"], file=notices)
        for item in sorted(Path(pkg["manifest_path"]).parent.iterdir()):
            if item.is_file() and item.name.upper().startswith(("COPYING", "LICENSE", "LICENCE", "NOTICE", "UNLICENSE")):
                print(item.read_text(errors="replace"), file=notices)
