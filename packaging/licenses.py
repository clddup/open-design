"""Collect notices from the actual locked native dependency graph for local builds."""
import json
import pathlib
import subprocess
import sys


def read(*args):
    return subprocess.check_output(args, text=True, encoding="utf-8")


def collect(output, profile):
    host = next(line[6:] for line in read("rustc", "-vV").splitlines() if line.startswith("host: "))
    graph = json.loads(read("cargo", "metadata", "--locked", "--offline",
                            "--filter-platform", host, "--format-version", "1"))
    sections = [pathlib.Path("THIRD_PARTY_NOTICES.md").read_text(encoding="utf-8")]
    for package in graph["packages"]:
        if not package["source"]:
            continue
        root = pathlib.Path(package["manifest_path"]).parent
        sections.append(f"## {package['name']} {package['version']} — {package['license']}")
        sections.append(f"https://crates.io/crates/{package['name']}/{package['version']}")
        names = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT")
        for path in sorted(root.iterdir()):
            if path.is_file() and path.name.upper().startswith(names):
                sections.append(path.read_text(encoding="utf-8", errors="replace"))
    licenses = sorted(pathlib.Path("target", profile, "build").glob("skia-bindings-*/out/skia/LICENSE_SKIA"))
    if not licenses:
        raise RuntimeError("Missing Skia license in native build")
    sections.extend(sorted({p.read_text(encoding="utf-8") for p in licenses}))
    output.write_text("\n\n".join(sections), encoding="utf-8")


if __name__ == "__main__":
    collect(pathlib.Path(sys.argv[1]), sys.argv[2])
