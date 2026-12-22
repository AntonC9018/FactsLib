from io import BytesIO
import unittest
from zipfile import ZipFile

from check_package import LINUX_ENGINE, REQUIRED_FILES, WINDOWS_ENGINE, check_package

GOOD_PACKAGE = dict.fromkeys(REQUIRED_FILES, b"") | {LINUX_ENGINE: b"GLIBC_2.2.5\0GLIBC_2.28\0"}


def check(files):
    package = BytesIO()
    with ZipFile(package, "w") as archive:
        for name, content in files.items():
            archive.writestr(name, content)
    check_package(package)


class CheckPackageTests(unittest.TestCase):
    def test_good_package_is_accepted(self):
        check(GOOD_PACKAGE)

    def test_wrong_packages_are_refused(self):
        missing_analyzer = dict(GOOD_PACKAGE)
        del missing_analyzer["analyzers/dotnet/cs/FactsLib.SourceGenerator.dll"]
        cases = {
            "lacks": {LINUX_ENGINE: b"GLIBC_2.28\0"},
            "FactsLib.SourceGenerator.dll": missing_analyzer,
            "does not name": GOOD_PACKAGE | {LINUX_ENGINE: b""},
            r"glibc \(2, 34\)": GOOD_PACKAGE | {LINUX_ENGINE: b"GLIBC_2.2.5\0GLIBC_2.34\0"},
            "Visual C": GOOD_PACKAGE | {WINDOWS_ENGINE: b"VCRUNTIME140.dll\0"},
        }
        for message, files in cases.items():
            with self.subTest(message), self.assertRaisesRegex(ValueError, message):
                check(files)
