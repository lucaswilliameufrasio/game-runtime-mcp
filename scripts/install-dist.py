"""Install the pinned cargo-dist binary using the official archive digest."""

import hashlib
from pathlib import Path, PurePosixPath
import shutil
import sys
import tarfile
import urllib.request
from zipfile import ZipFile


VERSION = "0.34.0"
ARCHIVES = {
    "x86_64-unknown-linux-gnu": "7fee44ff3ff71ed0064b32d4ec62fee6b58bd37c5887b12a86aedddc5af0c7b5",
    "aarch64-unknown-linux-gnu": "58efb33edf01342875bfd0c3ce2befa9d73075579ca1b3e5dd75b98c88f92e83",
    "aarch64-apple-darwin": "d1eec30e63eed23e5a5bd48fe96eae314799811bffca254ec1d2264638ba1890",
    "x86_64-apple-darwin": "6aa89bb1e7c18f51ae8b148ce2fc6ab00ac46ed8173d4f2ed9afa12101218773",
    "x86_64-pc-windows-msvc": "7bb53fbc998321f77a3bbb044084a52747c8ed041cf6d6a604802aa57b9c80c6",
}


def install(target: str, destination: Path) -> None:
    windows = "windows" in target
    extension = "zip" if windows else "tar.xz"
    name = "dist.exe" if windows else "dist"
    archive = f"cargo-dist-{target}.{extension}"
    destination.mkdir(parents=True, exist_ok=True)
    download = destination / archive
    url = f"https://github.com/axodotdev/cargo-dist/releases/download/v{VERSION}/{archive}"
    with urllib.request.urlopen(url, timeout=60) as response, download.open("wb") as output:
        shutil.copyfileobj(response, output)
    with download.open("rb") as file:
        if hashlib.file_digest(file, "sha256").hexdigest() != ARCHIVES[target]:
            raise SystemExit("cargo-dist archive digest mismatch")
    executable = destination / name
    if windows:
        with ZipFile(download) as zip_file:
            entry, = [entry for entry in zip_file.infolist() if PurePosixPath(entry.filename).name == name]
            with zip_file.open(entry) as source, executable.open("wb") as output:
                shutil.copyfileobj(source, output)
    else:
        with tarfile.open(download) as tar:
            member, = [entry for entry in tar.getmembers() if entry.isfile() and PurePosixPath(entry.name).name == name]
            with tar.extractfile(member) as source, executable.open("wb") as output:
                shutil.copyfileobj(source, output)
        executable.chmod(0o755)
    download.unlink()


if __name__ == "__main__":
    install(sys.argv[1], Path(sys.argv[2]))
