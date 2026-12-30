"""Fail closed on mismatched tags, versions, missing packages or unexpected assets."""
from hashlib import sha256
import os
from pathlib import Path
import re
import sys
import tarfile
import tomllib
import zipfile


def version():
    package = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf-8"))["package"]
    value = package["version"]
    if package.get("license-file") != "LICENSE" or "license" in package:
        raise ValueError('Expected license-file = "LICENSE" in Cargo.toml')
    # Compare the unpersonalised template against https://github.com/the-shop/mitnc/blob/v1.1/LICENSE
    license_text = Path("LICENSE").read_text(encoding="utf-8")
    template = license_text.replace("Copyright (c) 2026 Asteria1028", "Copyright (c) 2026 The Shop", 1)
    if template == license_text or sha256(template.encode()).hexdigest() != (
        "0949c23956044756098dd944286457dcaceb2d894a81a5b9e5705468c3a9b35b"
    ):
        raise ValueError("Review MITNC-1.1 notice and template before packaging")
    if not re.fullmatch(r"\d+\.\d+\.\d+", value):
        raise ValueError(f"Unsupported release version {value}")
    ref = os.getenv("GITHUB_REF", "")
    if ref.startswith("refs/tags/") and ref != f"refs/tags/v{value}":
        raise ValueError(f"Tag {ref} does not match Cargo.toml version {value}")
    if not Path(f"osuFun-{value}-使用说明.txt").is_file():
        raise ValueError(f"Missing player guide for {value}")
    return value


def verify_notices(read):
    for name in ("LICENSE", "NOTICE.md", "LICENSE-LUCIDE"):
        if read(name) != Path(name).read_bytes():
            raise ValueError(f"Packaged {name} differs from the source tree")
    notices = read("THIRD-PARTY-NOTICES.txt").decode("utf-8-sig").replace("\r\n", "\n")
    for name in ("Quicksand-OFL.txt", "Ubuntu-UFL.txt"):
        if (Path("assets/fonts") / name).read_text(encoding="utf-8").strip() not in notices:
            raise ValueError(f"Missing font notice {name}")
    for dep in tomllib.loads(Path("Cargo.lock").read_text(encoding="utf-8"))["package"]:
        name = dep["name"]
        if name == "option-ext" or name.startswith("symphonia"):
            url = f"https://crates.io/api/v1/crates/{name}/{dep['version']}/download"
            if url not in notices:
                raise ValueError(f"Missing MPL source link for {name}")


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
        if name.endswith(".zip"):
            with zipfile.ZipFile(path) as archive:
                verify_notices(archive.read)
        if name.endswith(".tar.gz"):
            with tarfile.open(path) as archive:
                docs = f"osufun-{v}-linux-x86_64/usr/share/doc/osufun/"
                verify_notices(lambda item: archive.extractfile(docs + item).read())
        lines.append(f"{sha256(path.read_bytes()).hexdigest()}  {name}\n")
    (folder / "SHA256SUMS").write_text("".join(lines), encoding="ascii")


if __name__ == "__main__":
    v = version()
    if len(sys.argv) == 2:
        verify(Path(sys.argv[1]), v)
    print("version=" + v)
