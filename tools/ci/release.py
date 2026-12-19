"""Fail closed on mismatched tags, versions, missing packages or unexpected assets."""
from hashlib import sha256
import os
from pathlib import Path
import re
import sys
import tomllib


def version():
    value = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    if not re.fullmatch(r"\d+\.\d+\.\d+", value):
        raise ValueError(f"Unsupported release version {value}")
    ref = os.getenv("GITHUB_REF", "")
    if ref.startswith("refs/tags/") and ref != f"refs/tags/v{value}":
        raise ValueError(f"Tag {ref} does not match Cargo.toml version {value}")
    if not Path(f"osuFun-{value}-使用说明.txt").is_file():
        raise ValueError(f"Missing player guide for {value}")
    return value


def verify(folder, v):
    expected = {
        f"osufun-{v}-windows-x64-setup.exe",
        f"osufun-{v}-windows-x64.zip",
        f"osufun-{v}-linux-x86_64.tar.gz",
        f"osufun-{v}-linux-x86_64.AppImage",
        f"osufun_{v}_amd64.deb",
    }
    found = {p.name for p in folder.iterdir()}
    if found != expected:
        raise ValueError(f"Unexpected or missing packages: {found ^ expected}")
    lines = []
    for name in sorted(expected):
        path = folder / name
        if not path.is_file() or path.is_symlink() or not path.stat().st_size:
            raise ValueError(f"Invalid package {name}")
        lines.append(f"{sha256(path.read_bytes()).hexdigest()}  {name}\n")
    (folder / "SHA256SUMS").write_text("".join(lines), encoding="ascii")


if __name__ == "__main__":
    v = version()
    if len(sys.argv) == 2:
        verify(Path(sys.argv[1]), v)
    print("version=" + v)
