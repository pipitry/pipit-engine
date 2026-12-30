---
name: pipit-delivery
description: Validate a Pipit engine change, prepare a GitHub PR and check crates.io release readiness.
---

1. Inspect git status, the requested scope and AGENTS.md. Never include credentials,
   unrelated edits, local SDKs or build products. Use standard Cargo and dummy audio.
2. Run just check, just audit and just test. For graph changes run just kani. Include
   exact commands, failing features and platform limitations in the PR description.
3. Make a focused conventional commit. From a clean tree run just package. Verify
   22 same-version archives including the shader CLI, never the internal auditor.
4. Only with permission, push a topic branch and use gh pr create against main.
   Check GitHub Actions with gh pr checks. Do not bypass failing required checks.
5. Release-plz prepares the version/changelog PR after green main CI. Check the
   shared workspace version, local dependency requirements and all changelogs.
   Merge only with release approval. The first publication needs a scoped registry
   token with publish-new and publish-update. After registering release.yml as
   trusted publisher for each crate, remove CARGO_REGISTRY_TOKEN for OIDC.
6. Verify all crates.io versions, tags and GitHub releases. If interrupted, inventory
   published versions before retrying; never republish immutable versions.
