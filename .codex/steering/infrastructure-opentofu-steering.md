# Infrastructure And OpenTofu Steering

Adapted excerpts from AI Central for `infra/cloudflare/`. Project instructions and
[dated decisions X1/X2/X3](../../docs/brief.md#extra-decisions-not-numbered-questions) win.
Workers write code only: do not load credentials, run plan/apply/destroy, mutate state,
import resources, force-unlock or change an account. X3 was a one-task waiver, not standing consent.
The commands below describe review expectations, not permission for cloud operations.

## Ownership and versions

- Keep provisioning separate from runtime configuration. Document resource and recovery ownership.
- Reuse the existing OpenTofu version policy and provider lock file; review upgrades separately.
  Do not invent a version pin or add a provider/tool install for this import.
- Shared modules need real consumers; avoid speculative abstraction layers.

## State and secrets

- Keep partial backend inputs at runtime. State belongs in the approved private R2 bucket,
  never a committed local file. Verify locking/recovery capabilities rather than assuming AWS parity.
- Never commit backend inputs, state, saved plans, `.terraform/`, `.tfvars`, tokens or credentials.
- Keep credentials and encryption material outside both the repository and its reports.
- Never print credentials, plaintext plans/state or sensitive outputs in logs or review artifacts.

## Static validation

- Use the existing credential-free static checks in [the infrastructure guide](../../infra/cloudflare/README.md).
- Formatting and validation must not contact a real backend or cloud account. Do not run init if
  it would download providers; missing local tooling is reported, not installed.
- Keep workflow permissions minimal, actions pinned by full SHA and persisted checkout credentials
  disabled unless explicitly needed. Never expose protected credentials to untrusted PR code.
- Do not add CI jobs, scanners, cost tools, live gates or apply automation for this template.

## Operator review boundaries

- An owner-run apply needs an immutable reviewed change set, explicit approval, state serialization,
  recovery instructions and a rollback boundary. These are not worker commands.
- Default ingress to deny. Bound public resource usage and document abuse controls and a kill switch.
- Keep bootstrap idempotent and free of long-lived secrets. No automatic destructive approval.
- A local static validation is not evidence that resources exist or work.
- PR evidence names versions, backend mode, expected actions, static checks, remaining risks and
  whether a live operation ran. Never upload raw plans/state as review evidence.
