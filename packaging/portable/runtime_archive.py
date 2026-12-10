"""Release CI: stage a versioned, checksum-pinned platform runtime."""
import hashlib
import os
from pathlib import Path
import re
import shutil
import tarfile
import urllib.request

url = os.environ.get("RUNTIME_URL", "")
expected = os.environ.get("RUNTIME_SHA", "").lower()
if not url.startswith("https://") or not re.fullmatch("[0-9a-f]{64}", expected):
    raise SystemExit("Configure the platform's ORPHEUS_RUNTIME_URL and SHA256 repository variables (packaging/portable/README.md)")
root = Path("runtime")
root.mkdir(exist_ok=False)
archive = root/"runtime.tar"
with urllib.request.urlopen(url, timeout=120) as src, archive.open("xb") as dst:
    shutil.copyfileobj(src, dst)
with archive.open("rb") as src:
    if hashlib.file_digest(src, "sha256").hexdigest() != expected:
        raise SystemExit("Portable runtime checksum mismatch")
with tarfile.open(archive) as tf:
    tf.extractall(root, filter="data")
archive.unlink()
if not (root/"payload/tools").is_dir():
    raise SystemExit("Incomplete portable runtime: missing payload/tools")
