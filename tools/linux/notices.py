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

project = pathlib.Path(__file__).resolve().parents[2]
packages = [
    pkg for pkg in metadata["packages"]
    if (pkg["name"], "v" + pkg["version"]) in used
]
roots = {p["name"]: pathlib.Path(p["manifest_path"]).parent for p in packages}
app = next(p for p in packages if p["id"] == metadata["resolve"]["root"])
if app["license_file"] != "LICENSE" or app["license"]:
    raise ValueError('Expected license-file = "LICENSE"')


def missing_license(pkg):
    """Handle published crates missing their workspace's license text."""
    name, version = pkg["name"], pkg["version"]
    extra = project / "tools" / "ci" / "licenses" / f"{name}-{version}.txt"
    if extra.is_file():
        return extra
    if pkg["license"] in {"Apache-2.0", "MIT OR Apache-2.0", "MIT/Apache-2.0"}:
        return roots["anyhow"] / "LICENSE-APACHE"
    if pkg["license"] == "MPL-2.0":
        return roots["option-ext"] / "LICENSE.txt"
    if name in {"rust-i18n-support", "rust-i18n-macro"}:
        return roots["rust-i18n"] / "LICENSE"
    if name in {"zed-xim-ctext", "zed-xim-parser"}:
        return roots["zed-xim"] / "LICENSE"
    raise ValueError(f"Check license for {name} {version}")


print(f"osu!fun {app['version']} — Linux x86_64")
print("Project terms: LICENSE. Third-party components retain their own terms. See NOTICE.md and LICENSE-LUCIDE.")
print("Versioned links provide the corresponding source archives, including MPL-2.0 components.")
for pkg in packages:
    name, version = pkg["name"], pkg["version"]
    if pkg is app:
        continue
    root = pathlib.Path(pkg["manifest_path"]).parent
    files = [
        path for path in sorted(root.iterdir())
        if path.is_file() and (pattern.match(path.name) or path.name == pkg["license_file"])
    ]
    terms = pkg["license"] or ""
    if name == "self_cell" and terms == "Apache-2.0 OR GPL-2.0-only":
        terms = "Apache-2.0 (selected from " + terms + ")"
        files = [p for p in files if p.name != "LICENSE-GPLv2"]
    texts = []
    for path in files or [missing_license(pkg)]:
        text = path.read_text(encoding="utf-8", errors="replace").strip()
        if not text:
            raise ValueError(f"Empty license for {name} {version}")
        texts.append(str(licenses.setdefault(text, len(licenses) + 1)))
    print(name, version, terms, ", ".join(texts))
    print(f"https://crates.io/api/v1/crates/{name}/{version}/download")
    if not files:
        print("Upstream", pkg["repository"] or "", ", ".join(pkg["authors"]))
for text, number in licenses.items():
    print(f"\n================ [{number}] ================\n{text}")

fonts = project / "assets" / "fonts"
for notice in ("Quicksand-OFL.txt", "Ubuntu-UFL.txt"):
    print("\n" + (fonts / notice).read_text(encoding="utf-8"))
