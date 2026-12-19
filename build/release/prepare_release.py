"""Downloads the package that CI tested on main for the commit of a GitHub release."""

import hashlib
from io import BytesIO
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from urllib.parse import urlencode
from zipfile import ZipFile

from package_artifact import (
    PROJECT_PATH,
    REPOSITORY,
    check_package,
    package_file_name,
    require,
    source_version,
)

CI_PATH = ".github/workflows/ci.yml"


def git(*arguments):
    return subprocess.check_output(["git", *arguments], text=True).strip()


def api(endpoint):
    return json.loads(subprocess.check_output(["gh", "api", endpoint]))


def api_pages(endpoint, key):
    output = subprocess.check_output(["gh", "api", endpoint, "--paginate", "--slurp"])
    return [item for page in json.loads(output) for item in page[key]]


def is_accepted_run(run, repository_id, commit):
    return (
        run["path"] == CI_PATH
        and run["event"] == "push"
        and run["head_branch"] == "main"
        and run["head_sha"] == commit
        and run["status"] == "completed"
        and run["conclusion"] == "success"
        and run["repository"]["id"] == repository_id
        and run["head_repository"]["id"] == repository_id
    )


def select_artifact(artifacts, run, commit):
    """Returns the newest package of the run, and the attempt that built it.

    Running only the failed jobs again tests the package of an earlier attempt.
    """
    by_attempt = {}
    for artifact in artifacts:
        match = re.fullmatch(rf"package-{commit}-attempt-(\d+)", artifact["name"])
        if match:
            attempt = int(match.group(1))
            require(attempt not in by_attempt, f"Attempt {attempt} has several packages")
            by_attempt[attempt] = artifact
    require(by_attempt, "The CI run has no package")
    attempt = max(by_attempt)
    require(attempt <= run["run_attempt"], "The package is from a later attempt than the run")
    artifact = by_attempt[attempt]
    require(not artifact["expired"], "The package has expired; run CI again for the commit")
    require(artifact["workflow_run"]["id"] == run["id"], "The package is from another run")
    require(artifact["workflow_run"]["head_sha"] == commit, "The package is from another commit")
    return artifact, attempt


def read_archive(data, digest, manifest):
    """Returns the package in the archive. `manifest` is the expected one, without the hash."""
    require(digest == "sha256:" + hashlib.sha256(data).hexdigest(), "The archive was changed")
    with ZipFile(BytesIO(data)) as archive:
        require(
            sorted(archive.namelist()) == sorted(["manifest.json", manifest["file"]]),
            "The archive has other files",
        )
        package = archive.read(manifest["file"])
        actual = json.loads(archive.read("manifest.json"))
    expected = manifest | {"sha256": hashlib.sha256(package).hexdigest()}
    require(actual == expected, f"Expected the manifest {expected}, but got {actual}")
    return package


def main():
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
    tag = event["release"]["tag_name"]
    require(os.environ["GITHUB_REPOSITORY"] == REPOSITORY, "Releases come only from " + REPOSITORY)

    commit = git("rev-parse", "--verify", f"refs/tags/{tag}^{{commit}}")
    require(commit == os.environ["GITHUB_SHA"], "The tag moved after the release was published")
    subprocess.run(["git", "merge-base", "--is-ancestor", commit, "origin/main"], check=True)
    version = source_version(git("show", f"{commit}:{PROJECT_PATH}"))
    require(tag == "v" + version, f"The tag is {tag}, but the version is {version}")

    repository = f"repos/{REPOSITORY}"
    repository_id = api(repository)["id"]
    query = urlencode({"head_sha": commit, "branch": "main", "event": "push", "per_page": 100})
    runs = [
        run
        for run in api_pages(f"{repository}/actions/workflows/ci.yml/runs?{query}", "workflow_runs")
        if is_accepted_run(run, repository_id, commit)
    ]
    require(runs, "CI has not passed on main for this commit")
    run = max(runs, key=lambda candidate: candidate["id"])
    artifacts = api_pages(
        f"{repository}/actions/runs/{run['id']}/artifacts?per_page=100",
        "artifacts",
    )
    artifact, attempt = select_artifact(artifacts, run, commit)
    data = subprocess.check_output(
        ["gh", "api", f"{repository}/actions/artifacts/{artifact['id']}/zip"]
    )
    name = package_file_name(version)
    package = read_archive(
        data,
        digest=artifact["digest"],
        manifest={
            "repository": REPOSITORY,
            "commit": commit,
            "run_id": run["id"],
            "run_attempt": attempt,
            "file": name,
        },
    )

    directory = Path(sys.argv[1])
    directory.mkdir(parents=True)
    path = directory / name
    path.write_bytes(package)
    check_package(path, version=version, commit=commit)
    print(f"{name} is from CI run {run['id']}, attempt {attempt}, at {commit}")


if __name__ == "__main__":
    main()
