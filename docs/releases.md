# Releases

1. Change `Version` in `dotnet/Directory.Build.props`, merge it, and wait until CI passes on `main`.
2. Publish a GitHub release with the tag `v<Version>` on that commit. The tag alone does nothing.

The release builds nothing. It publishes the package that CI built and tested for that commit on
`main`. CI signs each such package with a [GitHub attestation][attestation], and the release checks
the signature. CI keeps packages for 90 days; after that, release a new commit.

## Setup

- The repository variable `NUGET_USER` is the NuGet.org account.
- The GitHub environment `release` has the owner as a required reviewer. Without one, anyone who can
  push a tag can publish any file, because GitHub runs the `release.yml` of the tagged commit.
- NuGet.org has a [trusted publishing policy][trusted-publishing] for the repository, the workflow
  `release.yml` and the environment `release`, so there is no API key to store.

[attestation]: https://docs.github.com/actions/concepts/security/artifact-attestations
[trusted-publishing]: https://learn.microsoft.com/nuget/nuget-org/trusted-publishing
