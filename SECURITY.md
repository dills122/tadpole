# Security policy

Tadpole is an alpha. It runs a background service and a `git` shim on your machine, so a bug can matter. Thank you for reporting one.

## How to report a vulnerability

Use GitHub's **private vulnerability reporting**: open this repository's **Security** tab, choose **Report a vulnerability**, and fill in the form. Only the maintainers can see it. Please do not open a public issue or pull request for a vulnerability.

**If you do not see a Report a vulnerability button,** the maintainers have not switched the form on yet. Please do not post details publicly. Open an issue that says only that you have a security report (no details), and a maintainer will try to arrange a private channel; this is best effort.

**If you cannot use GitHub's form** (for example you have no GitHub account): <!-- OWNER: replace the next line with the contact line you want published, or delete this paragraph. Never publish an address without the owner's word. --> `[OWNER TO FILL IN: contact line for reporters without a GitHub account]`

Useful details: what you did, what you expected, what happened, the macOS and Git versions, the Tadpole version (the `tadpole trust` report will print it once that command exists), and whether your data or files outside the worktree were affected.

## Before you report: is it the real Tadpole?

If something looks wrong with a download, check it first. The [trust page](docs/trust.md#1-is-this-the-real-tadpole) lists the signature, checksum and attestation checks for a release file, and what each one does and does not tell you. A file that fails a check is worth reporting too, and says which check failed.

## What to expect

This is a small, early project. Reports are read and answered on a best-effort basis, with no promised response time.

Supported versions: the latest alpha release, once one is published (none is yet), and the current `main`. Older alphas are not patched; the fix is to update.

## What is not a vulnerability

Tadpole is a storage feature, not a sandbox. A worktree's private edits are a copy-on-write property, not a security boundary, and Tadpole does not isolate processes or users from each other (see [how it works in depth](docs/how-it-works.md#goal-and-non-goals)). Ordinary bugs go in a normal issue.
