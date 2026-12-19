"""Checks the package that CI built, then records its hash and the CI run in manifest.json."""

import hashlib
import json
import os
from pathlib import Path
import re
import sys
import xml.etree.ElementTree as ET
from zipfile import ZipFile

REPOSITORY = "AntonC9018/FactsLib"
PACKAGE_ID = "FactsLib"
PROJECT_PATH = "src/FactsLib/FactsLib.csproj"
LINUX_ENGINE = "runtimes/linux-x64/native/libfacts.so"
WINDOWS_ENGINE = "runtimes/win-x64/native/facts.dll"
REQUIRED_FILES = {
    "README.md",
    "THIRD-PARTY-NOTICES.txt",
    "lib/net10.0/FactsLib.dll",
    "lib/net10.0/FactsLib.xml",
    LINUX_ENGINE,
    WINDOWS_ENGINE,
}
NEWEST_GLIBC = (2, 28)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def source_version(project_xml):
    versions = ET.fromstring(project_xml).findall("./PropertyGroup/Version")
    require(len(versions) == 1, "Expected one Version in the project")
    return versions[0].text


def package_file_name(version):
    return f"{PACKAGE_ID}.{version}.nupkg"


def check_engines(linux, windows):
    needed = [
        (int(major), int(minor))
        for major, minor in re.findall(rb"GLIBC_(\d+)\.(\d+)", linux)
    ]
    require(needed, "The Linux engine does not name the glibc it needs")
    require(max(needed) <= NEWEST_GLIBC, f"The Linux engine needs glibc {max(needed)}")
    require(
        b"vcruntime" not in windows.lower(),
        "The Windows engine needs the Visual C++ runtime",
    )


def check_package(path, version, commit):
    with ZipFile(path) as package:
        missing = REQUIRED_FILES - set(package.namelist())
        require(not missing, f"The package lacks {sorted(missing)}")
        check_engines(linux=package.read(LINUX_ENGINE), windows=package.read(WINDOWS_ENGINE))
        spec = ET.fromstring(package.read(f"{PACKAGE_ID}.nuspec"))
    metadata = spec.find("{*}metadata")
    require(metadata.findtext("{*}id") == PACKAGE_ID, "The package has another id")
    require(metadata.findtext("{*}version") == version, "The package has another version")
    require(
        metadata.find("{*}repository").get("commit") == commit,
        "The package was built from another commit",
    )


def main():
    directory = Path(sys.argv[1])
    version = source_version(Path(PROJECT_PATH).read_text(encoding="utf-8"))
    commit = os.environ["GITHUB_SHA"]
    package = directory / package_file_name(version)
    require(list(directory.iterdir()) == [package], f"Expected only {package.name}")
    check_package(package, version=version, commit=commit)

    manifest = {
        "repository": os.environ["GITHUB_REPOSITORY"],
        "commit": commit,
        "run_id": int(os.environ["GITHUB_RUN_ID"]),
        "run_attempt": int(os.environ["GITHUB_RUN_ATTEMPT"]),
        "file": package.name,
        "sha256": hashlib.sha256(package.read_bytes()).hexdigest(),
    }
    (directory / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")


if __name__ == "__main__":
    main()
