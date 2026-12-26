"""Pack an OS-native, self-contained application tree into one executable.

The stage must contain the deployed Qt application, tools and LibreOffice
(see README.md). No runtime downloads. The archive is compiled into the launcher.
"""
import argparse
import gzip
import hashlib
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
    parser.add_argument(
        "--allow-partial",
        action="store_true",
        help="Allow packing without bundled tools/ or office/ (falls back to system tools)",
    )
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
    required = [app, "LICENSE", "THIRD_PARTY_NOTICES.md"]
    if not args.allow_partial:
        required.append(office)
        required += ["tools/" + n + exe for n in ("ffmpeg", "ffprobe", "pdftoppm", "pdfinfo")]
    for rel in required:
        if not (root / rel).is_file():
            parser.error(f"portable dependency missing: {rel}")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as work:
        work = Path(work)
        shutil.copyfile(Path(__file__).with_name("launcher.go"), work / "launcher.go")
        sources = ["launcher.go"]
        flags = "-s -w"
        if system == "Darwin":
            sources.append("startup_darwin.go")
            shutil.copyfile(Path(__file__).with_name(sources[-1]), work / sources[-1])
            arch = {"amd64": "x86_64", "arm64": "arm64"}.get(os.getenv("GOARCH"), platform.machine())
            subprocess.run(["xcrun", "clang", "-arch", arch, "-mmacosx-version-min=11.0",
                            "-fobjc-arc", "-framework", "Cocoa", "-framework", "CoreGraphics",
                            str(Path(__file__).with_name("startup_mac.m")), "-o", str(work / "splash")], check=True)
        if system == "Windows":
            sources.append("startup_windows.go")
            shutil.copyfile(Path(__file__).with_name(sources[-1]), work / sources[-1])
            flags += " -H windowsgui"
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
        digest = hashlib.sha256()
        with (work / "payload.tgz").open("rb") as src:
            for block in iter(lambda: src.read(1 << 20), b""):
                digest.update(block)
        subprocess.run(["go", "build", "-trimpath", f"-ldflags={flags} -X main.payloadID={digest.hexdigest()}", "-o", str(work / ("packed"+exe)), *sources],
                       cwd=work, check=True, env={**os.environ, "CGO_ENABLED":"0"})
        os.replace(work / ("packed"+exe), output)
    print(output)


if __name__ == "__main__":
    main()
