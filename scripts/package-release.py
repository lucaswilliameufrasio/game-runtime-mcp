"""Package a native release binary into a reproducible ZIP and SHA-256 file."""

import argparse
import hashlib
from pathlib import Path
import re
import stat
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("target", choices=["linux-x86_64", "macos-arm64", "windows-x86_64"])
    parser.add_argument("output", type=Path)
    arguments = parser.parse_args()

    root = Path(__file__).resolve().parent.parent
    manifest = (root / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'^version = "([0-9]+\.[0-9]+\.[0-9]+)"$', manifest, re.MULTILINE)
    if not match:
        parser.error("workspace release version not found")

    expected_binary = "game-runtime-mcp.exe" if arguments.target == "windows-x86_64" else "game-runtime-mcp"
    if arguments.binary.name != expected_binary or not arguments.binary.is_file():
        parser.error(f"provide the built {expected_binary} executable")
    arguments.output.mkdir(parents=True, exist_ok=True)
    name = f"game-runtime-mcp-{match[1]}-{arguments.target}.zip"
    archive = arguments.output / name
    files = [
        (arguments.binary, expected_binary, 0o755),
        (root / "LICENSE", "LICENSE", 0o644),
        (root / "CHANGELOG.md", "CHANGELOG.md", 0o644),
        (root / "docs" / "install-binary.md", "INSTALL.md", 0o644),
    ]
    with ZipFile(archive, "w", compression=ZIP_DEFLATED, compresslevel=9) as package:
        for source, destination, permissions in files:
            entry = ZipInfo(destination, date_time=(1980, 1, 1, 0, 0, 0))
            entry.create_system = 3
            entry.external_attr = (stat.S_IFREG | permissions) << 16
            package.writestr(entry, source.read_bytes(), compress_type=ZIP_DEFLATED, compresslevel=9)
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    (arguments.output / f"{name}.sha256").write_bytes(f"{digest}  {name}\n".encode("ascii"))
    print(f"{digest}  {archive}")


if __name__ == "__main__":
    main()
