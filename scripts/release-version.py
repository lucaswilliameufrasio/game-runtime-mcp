"""Check stable release versions, sync manifests, and validate tags before publishing."""

import argparse
import json
from pathlib import Path
import re
import subprocess
import tomllib


VERSION = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")
ROOT = Path(__file__).resolve().parent.parent
WORKSPACE = ROOT / "Cargo.toml"
CHANGELOG = ROOT / "CHANGELOG.md"
JS_PACKAGES = (ROOT / "adapters/three/package.json", ROOT / "examples/three/package.json")


def read_version(value: str) -> tuple[int, ...]:
    if not VERSION.fullmatch(value):
        raise SystemExit("Expected stable SemVer: X.Y.Z (or vX.Y.Z where accepted)")
    return tuple(map(int, value.split(".")))


def current_version() -> str:
    return tomllib.loads(WORKSPACE.read_text(encoding="utf-8"))["workspace"]["package"]["version"]


def prepare(version: str) -> None:
    requested = read_version(version)
    if requested < read_version(current_version()):
        raise SystemExit("Release version cannot be lower than the workspace version")
    tags = subprocess.check_output(["git", "tag", "--list", "v*"], cwd=ROOT, text=True)
    for tag in tags.splitlines():
        if VERSION.fullmatch(tag.removeprefix("v")) and read_version(tag[1:]) >= requested:
            raise SystemExit(f"Version must be newer than existing tag {tag}")
    content = WORKSPACE.read_text(encoding="utf-8")
    content, count = re.subn(r'(?m)^(\[workspace\.package\]\nversion = ")[^"]+"', rf'\g<1>{version}"', content)
    if count != 1:
        raise SystemExit("Expected one [workspace.package] version declaration")
    WORKSPACE.write_text(content, encoding="utf-8")
    for path in JS_PACKAGES:
        package = json.loads(path.read_text(encoding="utf-8"))
        package["version"] = version
        path.write_text(json.dumps(package, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def validate(tag: str) -> None:
    if not tag.startswith("v"):
        raise SystemExit("The release tag must start with v")
    version = tag[1:]
    read_version(version)
    if current_version() != version:
        raise SystemExit("Tag does not match the workspace version")
    for path in JS_PACKAGES:
        if json.loads(path.read_text(encoding="utf-8"))["version"] != version:
            raise SystemExit(f"{path.relative_to(ROOT)} does not match the release version")
    lock = json.loads((ROOT / "examples/three/package-lock.json").read_text(encoding="utf-8"))
    if any(value != version for value in (
        lock["version"], lock["packages"][""]["version"], lock["packages"]["../../adapters/three"]["version"],
    )):
        raise SystemExit("The Three.js npm lockfile does not match the release version")
    heading = re.compile(rf"^## \[{re.escape(version)}\] - \d{{4}}-\d{{2}}-\d{{2}}$", re.MULTILINE)
    if not heading.search(CHANGELOG.read_text(encoding="utf-8")):
        raise SystemExit(f"Missing dated changelog entry for {tag}; merge the release PR first")


def changelog(version: str) -> None:
    read_version(version)
    generated = subprocess.check_output(
        ["git-cliff", "--unreleased", "--tag", f"v{version}", "--strip", "header"],
        cwd=ROOT, text=True,
    ).strip()
    previous = CHANGELOG.read_text(encoding="utf-8")
    unreleased = re.search(r"(?ms)^## (?:[0-9.]+ — )?Unreleased\n(.*?)(?=^## |\Z)", previous)
    published = re.search(r"(?ms)^## \[.*\Z", previous)
    sections = ["# Changelog", generated]
    if unreleased and unreleased[1].strip():
        sections.append("### Release highlights\n\n" + unreleased[1].strip())
    if published:
        sections.append(published[0].strip())
    CHANGELOG.write_text("\n\n".join(sections) + "\n", encoding="utf-8")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["prepare", "changelog", "validate"])
    parser.add_argument("version")
    args = parser.parse_args()
    if args.action == "prepare":
        prepare(args.version.removeprefix("v"))
    elif args.action == "changelog":
        changelog(args.version.removeprefix("v"))
    else:
        validate(args.version)


if __name__ == "__main__":
    main()
