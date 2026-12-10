"""Pack an OS-native, self-contained application tree into one executable.

The stage must contain the deployed Qt application, tools and LibreOffice
(see README.md). No runtime downloads. The archive is compiled into the launcher.
"""
import argparse
import gzip
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
import tempfile


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("stage", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    root = args.stage.resolve(strict=True)
    output = args.output.resolve()
    if output.is_relative_to(root):
        parser.error("output must be outside stage")
    system = platform.system()
    exe = ".exe" if system == "Windows" else ""
    app, office = {
        "Windows": ("bin/orpheus.exe", "office/program/soffice.exe"),
        "Darwin": ("Orpheus.app/Contents/MacOS/orpheus", "office/Contents/MacOS/soffice"),
        "Linux": ("AppDir/AppRun", "office/program/soffice"),
    }[system]
    required = [app, office, "LICENSE", "THIRD_PARTY_NOTICES.md"]
    required += ["tools/" + n + exe for n in ("ffmpeg", "ffprobe", "pdftoppm", "pdfinfo")]
    for rel in required:
        if not (root / rel).is_file():
            parser.error(f"portable dependency missing: {rel}")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as work:
        work = Path(work)
        shutil.copyfile(Path(__file__).with_name("launcher.go"), work / "launcher.go")
        # add entries individually so hardlinks become regular files; do not
        # follow directory symlinks. Preserve executable permissions.
        with gzip.open(work / "payload.tgz", "wb", compresslevel=2) as compressed, \
                tarfile.open(fileobj=compressed, mode="w|") as archive:
            for path in sorted(root.rglob("*")):
                info = archive.gettarinfo(str(path), str(path.relative_to(root)))
                if path.is_symlink():
                    if not path.resolve(strict=True).is_relative_to(root) or Path(os.readlink(path)).is_absolute():
                        parser.error(f"non-portable link: {path}")
                if path.is_file() and not path.is_symlink():
                    info.type, info.linkname, info.size = tarfile.REGTYPE, "", path.stat().st_size
                    with path.open("rb") as src:
                        archive.addfile(info, src)
                else:
                    archive.addfile(info)
        subprocess.run(["go", "build", "-trimpath", "-ldflags=-s -w", "-o", str(work / ("packed"+exe)), "launcher.go"],
                       cwd=work, check=True, env={**os.environ, "CGO_ENABLED":"0"})
        os.replace(work / ("packed"+exe), output)
    print(output)


if __name__ == "__main__":
    main()
