"""Prepare release build inputs in the runner's temporary directory."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from zipfile import ZipFile


# The game is only a build-time reference. Do not ship game assets.
LAZER = "2026.1223.1-lazer"
GAME = {
    "linux": ("osu.AppImage", "b839857532eece00f74c80863b87fc927bb818312c6e0c89d975de0f83e8993d"),
    "windows": (f"osulazer-{LAZER}-full.nupkg", "ebac3e41070d9387cef3ac55624cf4b03cabc9038e221b1fbae77a3988f6d818"),
}


def download(url, output, sha256):
    subprocess.run(["curl", "-fsSL", "--retry", "3", "--proto", "=https",
                    "--max-time", "600", "-o", str(output), url], check=True)
    hasher = hashlib.sha256()
    with output.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            hasher.update(block)
    if hasher.hexdigest() != sha256:
        raise ValueError(f"Checksum mismatch for {output.name}")
    print("Verified", output.name, sha256)


def tool(repo, asset, path):
    # AppImage tools use a rolling release. Resolve its current asset and
    # verify against GitHub's digest before making the file executable.
    url = f"https://api.github.com/repos/AppImage/{repo}/releases/tags/continuous"
    # Hosted runners share a small anonymous API quota. Keep the read-only
    # token out of command lines and send it only to the GitHub metadata API.
    args = ["curl", "-fsS", "--retry", "3", "--max-time", "60"]
    header = None
    if token := os.environ.get("GH_TOKEN"):
        args.extend(["--header", "@-"])
        header = f"Authorization: Bearer {token}\n".encode()
    data = json.loads(subprocess.check_output([*args, url], input=header))
    row = next(a for a in data["assets"] if a["name"] == asset)
    digest = row["digest"]
    if not digest.startswith("sha256:"):
        raise ValueError(f"Missing SHA-256 for {asset}")
    download(f"https://github.com/AppImage/{repo}/releases/download/continuous/{asset}",
             path, digest[7:])
    path.chmod(0o755)


def main(platform):
    folder = Path(os.environ["RUNNER_TEMP"]).resolve() / "osufun-build"
    folder.mkdir(exist_ok=True)
    asset, checksum = GAME[platform]
    package = folder / asset
    download(f"https://github.com/ppy/osu/releases/download/{LAZER}/{asset}", package, checksum)
    with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as env:
        if platform == "linux":
            tool("appimagetool", "appimagetool-x86_64.AppImage", folder / "appimagetool")
            tool("type2-runtime", "runtime-x86_64", folder / "runtime")
            print(f"OSUFUN_LAZER_APPIMAGE={package}", file=env)
            print(f"APPIMAGE_RUNTIME_FILE={folder / 'runtime'}", file=env)
            with open(os.environ["GITHUB_PATH"], "a", encoding="utf-8") as path:
                print(folder, file=path)
        else:
            root = folder / "rules"
            root.mkdir(exist_ok=True)
            with ZipFile(package) as archive:
                prefix, = [p[:-len("osu.Game.dll")] for p in archive.namelist()
                           if p.endswith("/osu.Game.dll")]
                for member in archive.namelist():
                    name = member.removeprefix(prefix)
                    if member.startswith(prefix) and name.endswith(".dll") and Path(name).name == name:
                        with archive.open(member) as src, (root / name).open("wb") as dst:
                            shutil.copyfileobj(src, dst)
            print(f"OSUFUN_LAZER_ROOT={root}", file=env)


if __name__ == "__main__":
    main(sys.argv[1])
