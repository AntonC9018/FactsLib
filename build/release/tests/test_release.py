import hashlib
from io import BytesIO
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import package_artifact
import prepare_release
from package_artifact import LINUX_ENGINE, REPOSITORY, REQUIRED_FILES, WINDOWS_ENGINE

COMMIT = "a" * 40
VERSION = "0.1.0"
FILE = f"FactsLib.{VERSION}.nupkg"
PROJECT = f"<Project><PropertyGroup><Version>{VERSION}</Version></PropertyGroup></Project>"


def zip_bytes(files):
    output = BytesIO()
    with ZipFile(output, "w") as archive:
        for name, content in files.items():
            archive.writestr(name, content)
    return output.getvalue()


def package_files(version=VERSION, commit=COMMIT):
    files = dict.fromkeys(REQUIRED_FILES, b"content")
    files[LINUX_ENGINE] = b"GLIBC_2.2.5\0GLIBC_2.28\0"
    files[WINDOWS_ENGINE] = b"KERNEL32.dll\0"
    files["FactsLib.nuspec"] = f"""
        <package xmlns="http://schemas.microsoft.com/packaging/2013/05/nuspec.xsd"><metadata>
          <id>FactsLib</id><version>{version}</version><repository commit="{commit}" />
        </metadata></package>"""
    return files


class PackageTests(unittest.TestCase):
    def check(self, files):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / FILE
            path.write_bytes(zip_bytes(files))
            package_artifact.check_package(path, version=VERSION, commit=COMMIT)

    def test_complete_package_is_accepted(self):
        self.check(package_files())

    def test_wrong_packages_are_refused(self):
        without_windows = package_files()
        del without_windows[WINDOWS_ENGINE]
        cases = {
            "lacks": without_windows,
            r"glibc \(2, 34\)": package_files() | {LINUX_ENGINE: b"GLIBC_2.2.5\0GLIBC_2.34\0"},
            "Visual C": package_files() | {WINDOWS_ENGINE: b"VCRUNTIME140.dll\0"},
            "another version": package_files(version="0.2.0"),
            "another commit": package_files(commit="b" * 40),
        }
        for message, files in cases.items():
            with self.subTest(message), self.assertRaisesRegex(ValueError, message):
                self.check(files)


class ReleaseTests(unittest.TestCase):
    """Runs the whole script on a fake GitHub, which each test changes in one way."""

    def setUp(self):
        self.tag = "v" + VERSION
        self.event_commit = COMMIT
        self.is_on_main = True
        self.run_info = {
            "id": 7,
            "run_attempt": 2,
            "path": ".github/workflows/ci.yml",
            "event": "push",
            "head_branch": "main",
            "head_sha": COMMIT,
            "status": "completed",
            "conclusion": "success",
            "repository": {"id": 1},
            "head_repository": {"id": 1},
        }
        self.package = zip_bytes(package_files())
        self.manifest = {
            "repository": REPOSITORY,
            "commit": COMMIT,
            "run_id": 7,
            "run_attempt": 2,
            "file": FILE,
            "sha256": hashlib.sha256(self.package).hexdigest(),
        }
        self.extra_files = {}
        self.artifact = {
            "id": 9,
            "name": f"package-{COMMIT}-attempt-2",
            "expired": False,
            "workflow_run": {"id": 7, "head_sha": COMMIT},
        }
        self.other_artifacts = [dict(self.artifact, name="linux-x64")]

    def command_output(self, command, text=False):
        if command[:2] == ["git", "rev-parse"]:
            return COMMIT
        if command[:2] == ["git", "show"]:
            return PROJECT
        archive = zip_bytes(
            {"manifest.json": json.dumps(self.manifest), FILE: self.package} | self.extra_files
        )
        digest = "sha256:" + hashlib.sha256(archive).hexdigest()
        artifacts = [{"digest": digest} | self.artifact, *self.other_artifacts]
        endpoint = command[2].removeprefix(f"repos/{REPOSITORY}").partition("?")[0]
        return {
            "": json.dumps({"id": 1}),
            "/actions/workflows/ci.yml/runs": json.dumps([{"workflow_runs": [self.run_info]}]),
            "/actions/runs/7/artifacts": json.dumps([{"artifacts": artifacts}]),
            "/actions/artifacts/9/zip": archive,
        }[endpoint]

    def check_ancestry(self, command, check):
        self.assertEqual(["git", "merge-base", "--is-ancestor", COMMIT, "origin/main"], command)
        if not self.is_on_main:
            raise subprocess.CalledProcessError(returncode=1, cmd=command)

    def release(self):
        with tempfile.TemporaryDirectory() as directory:
            event = Path(directory) / "event.json"
            event.write_text(json.dumps({"release": {"tag_name": self.tag}}))
            output = Path(directory) / "publish"
            environment = {
                "GITHUB_EVENT_PATH": str(event),
                "GITHUB_REPOSITORY": REPOSITORY,
                "GITHUB_SHA": self.event_commit,
            }
            with (
                patch.dict(os.environ, environment),
                patch.object(sys, "argv", ["prepare_release.py", str(output)]),
                patch.object(subprocess, "check_output", self.command_output),
                patch.object(subprocess, "run", self.check_ancestry),
                patch("builtins.print"),
            ):
                prepare_release.main()
            return {path.name: path.read_bytes() for path in output.iterdir()}

    def test_tested_package_is_released(self):
        self.assertEqual({FILE: self.package}, self.release())

    def test_package_of_an_earlier_attempt_is_released_if_only_tests_ran_again(self):
        self.artifact["name"] = f"package-{COMMIT}-attempt-1"
        self.manifest["run_attempt"] = 1
        self.assertEqual({FILE: self.package}, self.release())

    def test_newest_package_is_released(self):
        self.other_artifacts = [dict(self.artifact, id=8, name=f"package-{COMMIT}-attempt-1")]
        self.assertEqual({FILE: self.package}, self.release())

    def test_runs_that_did_not_pass_on_main_are_refused(self):
        changes = {
            "path": ".github/workflows/other.yml",
            "event": "pull_request",
            "head_branch": "feature",
            "head_sha": "b" * 40,
            "status": "in_progress",
            "conclusion": "failure",
            "repository": {"id": 2},
            "head_repository": {"id": 2},
        }
        original = self.run_info
        for key, value in changes.items():
            self.run_info = original | {key: value}
            with self.subTest(key), self.assertRaisesRegex(ValueError, "has not passed"):
                self.release()

    def test_wrong_artifacts_are_refused(self):
        changes = {
            "no package": {"name": "linux-x64"},
            "later attempt": {"name": f"package-{COMMIT}-attempt-3"},
            "expired": {"expired": True},
            "another run": {"workflow_run": {"id": 8, "head_sha": COMMIT}},
            "another commit": {"workflow_run": {"id": 7, "head_sha": "b" * 40}},
            "archive was changed": {"digest": "sha256:" + "0" * 64},
        }
        original = self.artifact
        for message, change in changes.items():
            self.artifact = original | change
            with self.subTest(message), self.assertRaisesRegex(ValueError, message):
                self.release()

    def test_wrong_manifests_are_refused(self):
        original = self.manifest
        for key in original:
            self.manifest = original | {key: "other"}
            with self.subTest(key), self.assertRaisesRegex(ValueError, "Expected the manifest"):
                self.release()

    def test_extra_files_are_refused(self):
        self.extra_files = {"../script.py": b""}
        with self.assertRaisesRegex(ValueError, "other files"):
            self.release()

    def test_tag_with_another_version_is_refused(self):
        self.tag = "v0.2.0"
        with self.assertRaisesRegex(ValueError, "the version is"):
            self.release()

    def test_moved_tag_is_refused(self):
        self.event_commit = "b" * 40
        with self.assertRaisesRegex(ValueError, "tag moved"):
            self.release()

    def test_commit_outside_main_is_refused(self):
        self.is_on_main = False
        with self.assertRaises(subprocess.CalledProcessError):
            self.release()


if __name__ == "__main__":
    unittest.main()
