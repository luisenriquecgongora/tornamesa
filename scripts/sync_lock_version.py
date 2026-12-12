"""Sets the app's own version in src-tauri/Cargo.lock to the one in Cargo.toml.

release-please bumps Cargo.toml on every release but cannot edit Cargo.lock (its
TOML updater does not change entries inside the [[package]] list), so the lock
falls one version behind and `cargo test --locked` refuses to run. This changes
only the `version` line of the package named in Cargo.toml; dependencies stay
locked. Prints what it did; exits 0 when nothing needed changing.
"""
import re
import sys
from pathlib import Path


def package_name_and_version(cargo_toml: str) -> tuple[str, str]:
    section = cargo_toml.split("[package]", 1)[1].split("\n[", 1)[0]
    name = re.search(r'^name\s*=\s*"([^"]+)"', section, re.M).group(1)
    version = re.search(r'^version\s*=\s*"([^"]+)"', section, re.M).group(1)
    return name, version


def sync(lock: str, name: str, version: str) -> tuple[str, bool]:
    pattern = re.compile(r'(\[\[package\]\]\nname = "' + re.escape(name) + r'"\nversion = ")([^"]+)(")')
    match = pattern.search(lock)
    if not match:
        raise SystemExit(f"package {name} not found in Cargo.lock")
    if match.group(2) == version:
        return lock, False
    return pattern.sub(lambda m: m.group(1) + version + m.group(3), lock, count=1), True


def main(root: Path) -> int:
    toml_path, lock_path = root / "src-tauri" / "Cargo.toml", root / "src-tauri" / "Cargo.lock"
    name, version = package_name_and_version(toml_path.read_text(encoding="utf-8"))
    lock = lock_path.read_text(encoding="utf-8")
    new, changed = sync(lock, name, version)
    if changed:
        lock_path.write_text(new, encoding="utf-8", newline="\n")
    print(f"Cargo.lock: {name} {'set to' if changed else 'already'} {version}")
    return 0


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent.parent))
