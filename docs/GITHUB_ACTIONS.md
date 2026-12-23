# GitHub Actions

The repository uses two workflows under `.github/workflows/`:

- `ci.yml` runs for pull requests and pushes to `main`.
- `release.yml` runs when a tag matching `v*` is pushed.

## Continuous integration

The CI workflow preserves the project's existing quality gates:

1. Architecture fitness functions (`make arch`).
2. Library unit tests (`cargo test --lib --locked`).
3. Windows GNU target type-check (`cargo check`).
4. Formatting check (`cargo fmt --all -- --check`).
5. Host Clippy with warnings denied.
6. Windows-target Clippy with warnings denied, deliberately non-blocking (`continue-on-error`).
7. A Windows cross-build and imported-DLL verification after the blocking test job succeeds.

The build job uploads `ichigo-unlock.exe` and its SHA-256 checksum as a 90-day workflow artifact.

## Releases

Pushing a version tag such as `v0.1.0` runs the release workflow. It checks out the full history and tags, runs the library tests, cross-compiles the Windows executable, verifies its imported DLLs, creates the versioned ZIP package and generates release notes from commit subjects since the previous `v*` tag. The workflow publishes all three files as GitHub Release assets.

GitHub-hosted runners are used; no self-hosted runner, package registry or manually configured secret is required. The built-in `GITHUB_TOKEN` receives `contents: write` for the release job.

## Planned repository URLs

The GitHub organization exists; the repository URL is the intended destination and will become active once `ichigo-unlock` is created there:

- Organization: https://github.com/FragolaTeam
- Repository: https://github.com/FragolaTeam/ichigo-unlock
- Releases: https://github.com/FragolaTeam/ichigo-unlock/releases
- Issues: https://github.com/FragolaTeam/ichigo-unlock/issues
- Pull requests: https://github.com/FragolaTeam/ichigo-unlock/pulls
- Actions: https://github.com/FragolaTeam/ichigo-unlock/actions

These are the definitive planned URLs; repository pages will resolve after the repository is created.
