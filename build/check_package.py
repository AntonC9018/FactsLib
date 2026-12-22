"""Checks the files of a package, and what its engines need from the system."""

import re
import sys
from zipfile import ZipFile

LINUX_ENGINE = "runtimes/linux-x64/native/libfacts.so"
WINDOWS_ENGINE = "runtimes/win-x64/native/facts.dll"
REQUIRED_FILES = {
    "README.md",
    "THIRD-PARTY-NOTICES.txt",
    "lib/net10.0/FactsLib.dll",
    "lib/net10.0/FactsLib.xml",
    "analyzers/dotnet/cs/FactsLib.SourceGenerator.dll",
    "analyzers/dotnet/cs/FactsLib.Analyzers.dll",
    "analyzers/dotnet/cs/FactsLib.Shared.dll",
    "analyzers/dotnet/cs/Anton.SourceGeneration.dll",
    "analyzers/dotnet/cs/Anton.Utils.Shared.dll",
    LINUX_ENGINE,
    WINDOWS_ENGINE,
}
NEWEST_GLIBC = (2, 28)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def check_package(file):
    with ZipFile(file) as package:
        missing = REQUIRED_FILES - set(package.namelist())
        require(not missing, f"The package lacks {sorted(missing)}")
        linux = package.read(LINUX_ENGINE)
        windows = package.read(WINDOWS_ENGINE)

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


if __name__ == "__main__":
    [path] = sys.argv[1:]
    check_package(path)
