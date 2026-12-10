"""Stage native Homebrew media tools, their dylibs, data, and LibreOffice."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess


def main():
    p = argparse.ArgumentParser()
    p.add_argument("stage", type=Path)
    p.add_argument("--prefix", type=Path, default=Path("/opt/homebrew"))
    p.add_argument("--office", type=Path, default=Path("/Applications/LibreOffice.app"))
    a = p.parse_args()
    root = a.stage.resolve(strict=True)
    if not (root/"Orpheus.app").is_dir():
        p.error("run cargo xtask portable-stage first")
    tools, libs = root/"tools", root/"tools/lib"
    libs.mkdir(parents=True, exist_ok=True)
    seen = {}
    def stage(src, dst):
        src = src.resolve(strict=True)
        if dst in seen:
            if seen[dst] != src:
                raise ValueError(f"name collision: {src}, {seen[dst]}")
            return
        seen[dst] = src
        shutil.copy2(src, dst)
        dst.chmod(0o755)
        lines = subprocess.check_output(["otool", "-L", str(src)], text=True).splitlines()[1:]
        edits = []
        if dst.parent == libs:
            edits += ["-id", "@loader_path/" + dst.name]
            lines = lines[1:]
        for line in lines:
            dep = line.split(" (")[0].strip()
            if dep.startswith(("/System/", "/usr/lib/", "/Library/Apple/")):
                continue
            source = Path(dep)
            if dep.startswith("@rpath/"):
                name = dep.removeprefix("@rpath/")
                source = next((p for p in (src.parent/name, src.parent.parent/"lib"/name, a.prefix/"lib"/name) if p.is_file()), source)
            if not source.is_absolute():
                raise ValueError(f"unresolved dependency {dep} in {src}")
            dest = libs/Path(dep).name
            stage(source, dest)
            edits += ["-change", dep, "@loader_path/"+os.path.relpath(dest,dst.parent)]
        if edits:
            subprocess.run(["install_name_tool", *edits, str(dst)], check=True)
        subprocess.run(["codesign","-f","-s","-",str(dst)],check=True)
    for n in ("ffmpeg","ffprobe","pdftoppm","pdfinfo"):
        stage(a.prefix/"bin"/n, tools/n)
    subprocess.run(["ditto",str(a.office),str(root/"office")],check=True)
    shutil.copytree(a.prefix/"share/poppler",root/"share/poppler",dirs_exist_ok=True)
    for name in ("LICENSE","THIRD_PARTY_NOTICES.md"):
        shutil.copy2(Path(__file__).resolve().parents[2]/name,root/name)
    notices = root/"licenses"
    for src in set(seen.values()):
        # Homebrew retains the installed licenses inside each keg.
        if "Cellar" in src.parts:
            keg = Path(*src.parts[:src.parts.index("Cellar")+3])
            for pattern in ("COPYING*","LICENSE*","LICENCE*","NOTICE*"):
                for f in keg.glob(pattern):
                    dest = notices/keg.parent.name
                    dest.mkdir(parents=True, exist_ok=True)
                    if f.is_file(): shutil.copy2(f,dest/f.name)
    for n in ("ffmpeg","ffprobe","pdftoppm","pdfinfo"):
        subprocess.run([str(tools/n), "-version" if n.startswith("ff") else "-v"],check=True)


if __name__ == "__main__":
    main()
