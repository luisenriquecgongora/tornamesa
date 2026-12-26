"""Gets the stem models (79 MB) into src-tauri/models/spleeter, checked by their SHA-256.

Run once after cloning, and before building an installer. Files already there and correct are kept.
Their origin and licence are in src-tauri/models/spleeter/NOTICE.md.
"""
import hashlib
import sys
import urllib.request
from pathlib import Path

FOLDER = Path(__file__).resolve().parent.parent / "src-tauri" / "models" / "spleeter"
BASE = "https://huggingface.co/Best-Practice/spleeter-4stems-onnx/resolve/486643021f18a4d057d282fff1d11b89a30e9887"
FILES = {
    "vocals": "13c7cd7a17d63ee8121dcb0f890ae7ff883b4e6235723a1e993fa5775924723e",
    "drums": "6249b765acde30520e9a5c0124aa0ffdae5c8615fa91da59b32653a3a5674764",
    "bass": "fa1c4ed68a97167c79908ee574ecf0bf97d667a9904a629a6103e5a63d8d4740",
    "other": "3dcf5740d23f1c3c7ea925865dc5f08bc823a107b7b6257d39bbb00b4997f6c4",
}


def right(path: Path, want: str) -> bool:
    return path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() == want


def main() -> int:
    for name, want in FILES.items():
        path = FOLDER / f"{name}.onnx"
        if right(path, want):
            print(f"{path.name}: already here")
            continue
        part = path.with_suffix(".part")
        urllib.request.urlretrieve(f"{BASE}/{name}.wide.fp16.onnx", part)
        if not right(part, want):
            part.unlink()
            print(f"{path.name}: the download is not the expected file", file=sys.stderr)
            return 1
        part.replace(path)
        print(f"{path.name}: downloaded")
    return 0


if __name__ == "__main__":
    sys.exit(main())
