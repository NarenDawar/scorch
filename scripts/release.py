"""Builds the files of a GitHub release into target/release-files. Run on Windows."""

import json
import os
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = ROOT / "target" / "dist"
OUT = ROOT / "target" / "release-files"
TRIPLE = "x86_64-pc-windows-msvc"

README = """Scorch {version}: a small typed language that compiles to Minecraft Java 26.4.1 datapacks.

scorch.exe is a command-line tool, so open a terminal in this folder. To compile the
example game:

    .\\scorch build examples\\arena -o out\\arena --ns arena

Copy out\\arena into your world's "datapacks" folder, run /reload in the game, and start
with /trigger arena.play.

To run a function without the game and count its commands:

    .\\scorch run examples\\sum_squares main

Documentation: https://github.com/NarenDawar/scorch
"""


def run(*args, **kwargs):
    return subprocess.run(args, cwd=ROOT, check=True, **kwargs)


def build():
    cargo_home = os.environ.get("CARGO_HOME", str(Path.home() / ".cargo"))
    flags = [
        # No Visual C++ runtime needed on the user's computer.
        "-Ctarget-feature=+crt-static",
        # Keep this computer's folder names out of the program. The last match wins.
        f"--remap-path-prefix={Path.home()}=home",
        f"--remap-path-prefix={cargo_home}=cargo",
        f"--remap-path-prefix={ROOT}=scorch",
    ]
    env = dict(os.environ, CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags))
    run("cargo", "build", "--release", "--locked", "-p", "scorch-cli",
        "--target", TRIPLE, "--target-dir", str(TARGET), env=env)
    return TARGET / TRIPLE / "release" / "scorch.exe"


def licenses():
    """The license texts of the crates compiled into the program."""
    tree = run("cargo", "tree", "--locked", "-p", "scorch-cli", "-e", "normal,no-proc-macro",
               "--target", TRIPLE, "--prefix", "none", "--format", "{p}",
               capture_output=True, text=True).stdout
    used = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    metadata = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1",
                              capture_output=True, encoding="utf8").stdout)
    parts = ["Scorch contains the following third-party Rust crates.\n"]
    for package in sorted(metadata["packages"], key=lambda p: p["name"]):
        if package["source"] is None or (package["name"], "v" + package["version"]) not in used:
            continue
        folder = Path(package["manifest_path"]).parent
        texts = [f for f in sorted(folder.iterdir())
                 if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING"))]
        parts.append(f"{'=' * 78}\n{package['name']} {package['version']} ({package['license']})\n")
        if not texts:
            print("no license file in", package["name"], file=sys.stderr)
        # Where the crate offers a choice, MIT is the one used.
        mit = [f for f in texts if "MIT" in f.name.upper()]
        parts += [f.read_text(encoding="utf8") for f in mit or texts]
    return "\n".join(parts)


def add_folder(archive, folder, prefix=""):
    for file in sorted(folder.rglob("*")):
        if file.is_file():
            archive.write(file, prefix + file.relative_to(folder).as_posix())


def main():
    exe = build()
    version = subprocess.run([exe, "--version"], check=True, capture_output=True,
                             text=True).stdout.split()[1]
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)

    arena = TARGET / "arena"
    shutil.rmtree(arena, ignore_errors=True)
    run(exe, "build", "examples/arena", "-o", str(arena), "--ns", "arena")
    with zipfile.ZipFile(OUT / "arena-datapack.zip", "w", zipfile.ZIP_DEFLATED) as archive:
        add_folder(archive, arena)

    with zipfile.ZipFile(OUT / "scorch-windows-x64.zip", "w", zipfile.ZIP_DEFLATED) as archive:
        archive.write(exe, "scorch.exe")
        archive.write(ROOT / "LICENSE", "LICENSE.txt")
        archive.writestr("README.txt", README.format(version=version))
        archive.writestr("THIRD-PARTY-LICENSES.txt", licenses())
        add_folder(archive, ROOT / "examples", "examples/")

    for file in sorted(OUT.iterdir()):
        print(f"{version}  {file.stat().st_size:>9}  {file.name}")


main()
