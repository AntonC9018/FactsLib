# Releases

1. Change `Version` in `src/FactsLib/FactsLib.csproj`, merge it, and wait until CI passes on `main`.
2. Publish a GitHub release with the tag `v<Version>` on that commit. The tag alone does nothing.

The release builds nothing. It publishes the package that CI built and tested for that commit, after
checking its hash. CI keeps packages for 90 days; after that, run CI again for the commit first.

## Setup

- The repository variable `NUGET_USER` is the NuGet.org account.
- The GitHub environment `release` limits who can publish.
- NuGet.org has a [trusted publishing policy][trusted-publishing] for the repository, the workflow
  `release.yml` and the environment `release`, so there is no API key to store.

[trusted-publishing]: https://learn.microsoft.com/nuget/nuget-org/trusted-publishing
