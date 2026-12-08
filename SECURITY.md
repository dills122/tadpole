# Security policy

Tadpole is an alpha. It runs a background service and a `git` shim on your machine, so a bug can matter. Thank you for reporting one.

## How to report a vulnerability

Open a **private security advisory** on GitHub: go to this repository's **Security** tab, choose **Report a vulnerability**, and fill in the form. Only the maintainers can see it. Please do not open a public issue or pull request for a vulnerability.

Useful details: what you did, what you expected, what happened, the macOS and Git versions, and whether your data or files outside the worktree were affected.

## What to expect

This is a small, early project. Reports are read and answered on a best-effort basis, with no promised response time. Supported versions: only the current `main`, as no release exists yet.

## What is not a vulnerability

Tadpole is a storage feature, not a sandbox. A worktree's private edits are a copy-on-write property, not a security boundary, and Tadpole does not isolate processes or users from each other (see [how it works in depth](docs/how-it-works.md#goal-and-non-goals)). Ordinary bugs go in a normal issue.
