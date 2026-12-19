"""Collect notices for the normal Linux dependency tree of the shipped binary."""
import json
import pathlib
import re
import subprocess

target = "x86_64-unknown-linux-gnu"
metadata = json.loads(subprocess.check_output([
    "cargo", "metadata", "--locked", "--format-version=1", "--filter-platform", target
]))
tree = subprocess.check_output([
    "cargo", "tree", "--locked", "--target", target, "--edges=normal",
    "--prefix=none", "--format={p}"
], text=True)
used = {tuple(line.split()[:2]) for line in tree.splitlines()}
licenses = {}
pattern = re.compile(r"^(LICEN[CS]E|COPYING|NOTICE|COPYRIGHT|UNLICENSE)([. _-]|$)", re.I)

for pkg in metadata["packages"]:
    name, version = pkg["name"], pkg["version"]
    if (name, "v" + version) not in used or pkg["id"] == metadata["resolve"]["root"]:
        continue
    root = pathlib.Path(pkg["manifest_path"]).parent
    texts = []
    for path in sorted(root.iterdir()):
        if path.is_file() and (pattern.match(path.name) or path.name == pkg["license_file"]):
            text = path.read_text(errors="replace").strip()
            texts.append(str(licenses.setdefault(text, len(licenses) + 1)))
    print(name, version, pkg["license"] or "", ", ".join(texts))
    print(f"https://crates.io/api/v1/crates/{name}/{version}/download")
    if not texts:
        print(", ".join(pkg["authors"]))
for text, number in licenses.items():
    print(f"\n================ [{number}] ================\n{text}")
