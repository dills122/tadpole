# Cloudflare setup for the Tadpole site (OpenTofu)

Owner decision X1 (2026-12-09): build the Cloudflare side with OpenTofu instead of clicking through the dashboard. Owner decision X2 (2026-12-09, amends X1): the OpenTofu state lives in a **private Cloudflare R2 bucket**, through OpenTofu's S3-compatible backend, not in a local file. Decision Q1 (2026-12-09): the site is `https://tadpole.shrimpworks.dev/` and the appcast is `https://tadpole.shrimpworks.dev/appcast.xml`. Disk images may stay GitHub release files.

This directory describes the setup, and it has had one real run. On 2026-12-10 a worker, with the owner's written permission for that one task (decision X3, recorded in [docs/brief.md](../../docs/brief.md#extra-decisions-not-numbered-questions)), ran `tofu init`, `plan` and `apply` against the owner's real account; see "First real run (2026-12-10)" below. Everything below still marked [unverified] was not exercised in that run. The state and the three resources now exist in the account.

## What it creates

| # | Resource | What it does |
|---|----------|--------------|
| 1 | `cloudflare_pages_project.tadpole` | A Pages project named `tadpole`, connected to the GitHub repository `dills122/tadpole`. **Production branch `site`** (never `main`). No build command, output directory `/`, root directory `/`. Only the production branch builds; previews are off. |
| 2 | `cloudflare_pages_domain.tadpole` | Attaches `tadpole.shrimpworks.dev` to that project. This is what makes Pages accept the hostname. |
| 3 | `cloudflare_dns_record.tadpole` | A **proxied CNAME** `tadpole.shrimpworks.dev` → `<project>.pages.dev` in the `shrimpworks.dev` zone. |

Not created by OpenTofu: the R2 bucket that holds the state (step 2, by hand, once), the GitHub connection (step 3), the site content (another worker builds it on the `site` branch), the bare apex `shrimpworks.dev` (not involved).

## Three secrets, and where each one lives

| Secret | Environment variable | Used by | Never in |
|--------|---------------------|---------|----------|
| Cloudflare API token (Pages + DNS) | `CLOUDFLARE_API_TOKEN` | the Cloudflare provider | Git, tfvars, outputs, the state |
| R2 access key id | `AWS_ACCESS_KEY_ID` | the state backend | Git, tfvars, `backend.tf`, `-backend-config` files |
| R2 secret access key | `AWS_SECRET_ACCESS_KEY` | the state backend | the same |

One more variable is not a secret but holds the account id, so it is also set in the shell and not in a file: `AWS_ENDPOINT_URL_S3=https://<ACCOUNT_ID>.r2.cloudflarestorage.com`. No worker has any of these values. The account id and zone id variables in `terraform.tfvars` are marked `sensitive` and every output is marked `sensitive`, so they do not print in plan output; read an output on purpose with `tofu output -raw <name>`.

The names `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY` are what the backend reads when `access_key` and `secret_key` are not set (https://raw.githubusercontent.com/opentofu/opentofu/v1.12.5/website/docs/language/settings/backends/s3.mdx, the `access_key` and `secret_key` entries) [verified in docs]. If you have other AWS settings in your shell (`AWS_PROFILE`, a `~/.aws` profile), unset them for this run so they cannot win over the R2 keys [unverified].

## What was checked, and what was not

Read on 2026-12-09. **Verified** = read in the cited page or measured here. **Unverified** = needs a real run on your account.

### Part 1 (X1): the Pages site

| # | Question | Result | Source (exact URL read) |
|---|----------|--------|-------------------------|
| 1 | Can the provider create a Pages project with a GitHub source and a non-default production branch? | **Verified in docs and by `tofu validate`.** `cloudflare_pages_project` takes `production_branch`, and `source = { type = "github", config = { owner, repo_name, production_branch, ... } }`. `tofu validate` accepts this configuration against the real 5.30.0 schema. **Unverified:** that the API accepts it without `owner_id` / `repo_id` (both optional in the schema; see Troubleshooting). | https://raw.githubusercontent.com/cloudflare/terraform-provider-cloudflare/main/docs/resources/pages_project.md |
| 2 | Is one manual authorization of the Cloudflare GitHub app still needed? | **Yes, verified in docs.** The provider doc says a `source` block needs a GitHub account already connected to Cloudflare. Cloudflare says the first connection sends you to GitHub to authorize the **Cloudflare Workers and Pages** app once, and the app must also be installed on the GitHub account that owns the repository. There is no API for this. Where to click: step 3. **Unverified:** that leaving the dashboard wizard before "Begin setup" keeps the authorization and install (check on GitHub, step 3). | https://raw.githubusercontent.com/cloudflare/terraform-provider-cloudflare/main/docs/resources/pages_project.md and https://developers.cloudflare.com/pages/configuration/git-integration/github-integration/ and https://developers.cloudflare.com/pages/get-started/git-integration/ |
| 3 | How are the custom domain and DNS record created and verified? Is a bare apex involved? | **Verified in docs.** `cloudflare_pages_domain` attaches the hostname and does **not** create DNS, so `cloudflare_dns_record` creates the proxied CNAME to the project's `pages.dev` name. A CNAME made before the domain is attached gives a 522 error, so the record depends on the domain resource. Our name is a subdomain; the apex is not used. Verification: the `domain_status` output (`initializing`, `pending`, then `active` once the certificate is issued), then the `curl` check in step 8. CAA records on the zone can block certificate issue. **Unverified:** the real status sequence and its timing. | https://raw.githubusercontent.com/cloudflare/terraform-provider-cloudflare/main/docs/resources/pages_domain.md and https://raw.githubusercontent.com/cloudflare/terraform-provider-cloudflare/main/docs/resources/dns_record.md and https://developers.cloudflare.com/pages/configuration/custom-domains/ |
| 4 | Pages free-tier limits | **Verified.** 500 builds a month, 1 build at a time, 20 minute build timeout, 100 custom domains per project, 100 projects per account, 20,000 files, 25 MiB per file, deployments kept 30 days (the 100 newest and the current production one). Static requests are free and unlimited. The build limit is why previews are off: the repository has many `ao/*` branches. | https://developers.cloudflare.com/pages/platform/limits/ and https://developers.cloudflare.com/pages/functions/pricing/ |
| 5 | Current provider major version | **Verified: v5.** Newest release 5.30.0, published 2026-12-05 03:21 UTC (2026-12-04 22:21 America/Toronto); the OpenTofu registry also lists it as its newest 5.x. v5 renamed resources, so v4 examples online do not apply (`cloudflare_record` is now `cloudflare_dns_record`). | https://api.github.com/repos/cloudflare/terraform-provider-cloudflare/releases/latest and https://registry.opentofu.org/v1/providers/cloudflare/cloudflare/versions |

### Part 2 (X2): state in R2

| # | Question | Result | Source (exact URL read) |
|---|----------|--------|-------------------------|
| X2-1 | The exact backend block R2 needs | **Verified in docs** for OpenTofu 1.12.5 (the pinned line is `~> 1.12`). `bucket`, `key`, `region = "auto"`, `skip_credentials_validation`, `skip_metadata_api_check`, `skip_region_validation`, `skip_requesting_account_id`, `skip_s3_checksum` and `use_path_style` all `true`, and the endpoint `https://<ACCOUNT_ID>.r2.cloudflarestorage.com`. All of these arguments exist in the OpenTofu 1.12.5 backend page, which also says the endpoint can come from `AWS_ENDPOINT_URL_S3`; that is why `backend.tf` has no `endpoints` argument and no account id. The Cloudflare page's example puts `access_key` and `secret_key` in the block; this repo does not (the OpenTofu page says not to use them). `backend.tf` is the result. **Unverified:** that `tofu init` accepts it against a real bucket (not run; `tofu validate` does not read the backend). | https://developers.cloudflare.com/terraform/advanced-topics/remote-backend/ and https://raw.githubusercontent.com/opentofu/opentofu/v1.12.5/website/docs/language/settings/backends/s3.mdx and https://developers.cloudflare.com/r2/api/tokens/ (endpoint form) |
| X2-2 | Bootstrap: the bucket must exist before the backend works | **Chosen: one-time dashboard step (step 2).** The R2 subscription and the R2 key pair can only be made in the dashboard (or by the API token endpoints), so the bucket is made in the same visit: two forms, no code. Not chosen: a second tiny OpenTofu root with local state (it would bring back a local state file, which X2 removes, and needs a third token); `wrangler r2 bucket create` (needs wrangler installed and another login or token). The `wrangler` and `curl` forms exist if you prefer them (see the Cloudflare page). | https://developers.cloudflare.com/terraform/advanced-topics/remote-backend/ (Create R2 bucket) and https://developers.cloudflare.com/r2/buckets/create-buckets/ |
| X2-3 | Does state locking work on R2? | **Documented yes; unverified in practice.** OpenTofu's native lock (`use_lockfile = true`) writes a lock object with `If-None-Match`. R2 documents that conditional headers on `PutObject` are evaluated atomically: of several writers with `If-None-Match: *` on a missing key, at most one succeeds and the others get `412 PreconditionFailed`. `DeleteObject` (the unlock) is supported. R2 does **not** support bucket versioning (`PutBucketVersioning` is listed unsupported), so there is no state history and no pile of lock versions. OpenTofu's DynamoDB option does not apply. **If locking fails** on the first run (an error about the lock or a precondition): set `use_lockfile = false` in `backend.tf`, say so in the PR, and run one `tofu` command at a time (you are the only user, so the risk is small). | https://raw.githubusercontent.com/opentofu/opentofu/v1.12.5/website/docs/language/settings/backends/s3.mdx and https://developers.cloudflare.com/r2/api/s3/api/ (Conditional operations, and the supported-operations table) |
| X2-4 | R2 free tier, and is a card on file needed? | **Free tier verified:** 10 GB-month of standard storage, 1 million Class A and 10 million Class B operations a month, free egress. A state file is a few kilobytes. **Card: unverified.** The docs say you need "an R2 subscription", added by completing a checkout flow, that R2 "is free to get started", and that you must purchase R2 before you can make an R2 API token. They do not say whether the checkout asks for a card. Expect it may; the dashboard will show you. Beyond the free tier, standard storage is $0.0185 per GB-month for subscriptions started on or after 2027-01-01 (we will use well under 1 MB). | https://developers.cloudflare.com/r2/pricing/ and https://developers.cloudflare.com/r2/get-started/ and https://developers.cloudflare.com/r2/api/tokens/ |
| X2-5 | Sensitive values, and the minimal R2 token | **Verified in docs.** Keys come from the environment only (table above). The minimal R2 token is an **Account API token** with permission **Object Read & Write**, scoped to **the one bucket** `tadpole-tofu-state`. It can read, write and list objects in that bucket, and nothing else (no bucket creation, no Admin permissions, no other bucket). Its token page shows the Access Key ID and Secret Access Key once. **Unverified:** that Object Read & Write includes deleting the lock object (the page says "read, write, and list objects"); if the first apply cannot release the lock, the error will name `DeleteObject`, and the only wider choice is Admin Read & Write, so ask before taking it. | https://developers.cloudflare.com/r2/api/tokens/ |

Two notes from the Cloudflare pages that you may want to know:

- Cloudflare now says new Git-connected apps should use Workers Builds (Workers static assets) and not Pages (https://developers.cloudflare.com/pages/get-started/git-integration/). The decision for Pages stands (X1, Q1); this is a note for a later review, not a blocker.
- A Pages project connected through Git cannot be switched to Direct Upload later (same page).

Also checked here: `tofu fmt -check` and `tofu validate` pass with OpenTofu 1.12.5 and provider 5.30.0, with no credentials. `tofu init`, `plan` and `apply` were **not** run for the X2 change: the backend needs your R2 keys.

## The two tokens (exactly what each needs)

**1. Cloudflare API token** (`CLOUDFLARE_API_TOKEN`), one custom token, **two** permissions, nothing else:

| Scope | Permission (dashboard name) | Access |
|-------|-----------------------------|--------|
| Account | Cloudflare Pages | **Edit** |
| Zone | DNS | **Edit** |

Resources: account = your one account only (not "All accounts"); zone = **Specific zone → shrimpworks.dev** (not "All zones"). No Account Settings, no Zone Settings, no Zone Read, no Workers, no R2, no User permissions. Set an expiry a few days out, and delete the token after the apply (step 9). Sources: https://developers.cloudflare.com/fundamentals/api/reference/permissions/ (the list of names) and the provider's "Accepted Permissions" for each resource. **Unverified:** the provider docs also name "Pages Metadata Read", which is not in Cloudflare's token list; "Cloudflare Pages: Edit" should cover it. If `tofu plan` fails with a 403 that names a missing permission, add only that one and note it in this file.

**2. R2 token** (gives `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`): an **Account API token** in the R2 section, permission **Object Read & Write**, scoped to the bucket `tadpole-tofu-state` only (X2-5 above). This one is not deleted after each run; it is what lets `tofu` reach the state. Keep the key pair in your password manager, not in a file in the repository. Give it an expiry or rotate it every so often; to rotate, make a new token, update the shell, delete the old token.

## Run steps

Run everything in your own terminal. OpenTofu is `/opt/homebrew/bin/tofu`.

**1. Find the ids.** Dashboard → Workers & Pages overview: the **Account ID** on the right. Dashboard → the `shrimpworks.dev` site, overview: the **Zone ID** on the right.

**2. R2, once: subscription, bucket and key pair.**

1. Dashboard → **Storage & databases → R2 → Overview**. If you have no R2 subscription, complete the checkout (free to start; a card may be asked for [unverified]).
2. **Create bucket** → name `tadpole-tofu-state` (lowercase letters, numbers, hyphens; 3 to 63 characters), leave location on automatic, **do not** turn on public access (no `r2.dev` URL, no custom domain). Buckets are private by default.
3. R2 Overview → **Account Details → API Tokens → Manage** → **Create Account API token** → permission **Object Read & Write** → scope it to the bucket `tadpole-tofu-state` only → create. Copy the **Access Key ID** and **Secret Access Key** now; the secret is shown once.
4. If you want another bucket name, change `bucket` in `backend.tf` to match.

**3. Connect GitHub once (the one other dashboard step).**

1. Dashboard → **Workers & Pages** → **Create application** → at the bottom, the link **Get started** / **Continue to Pages** → **Import an existing Git repository** → **GitHub**.
2. GitHub opens. **Authorize** the "Cloudflare Workers and Pages" app, then **install** it on your `dills122` account. Choose **Only select repositories → tadpole**.
3. Back in Cloudflare you can stop at the repository list. **Do not click Begin setup**; OpenTofu creates the project. Check that the repository list actually shows `tadpole` before you leave. On the first real run the API refused to create the project (HTTP 401, error 8000011, "internal issue with your Cloudflare Pages Git installation") until the owner re-checked and reconnected the GitHub connection in the dashboard; after that the same plan applied. The exact fix the owner made was not recorded, so treat "authorized and installed once" as not proven by itself: if you see 8000011, redo this step (reauthorize or reinstall the app, with `tadpole` selected) and run `tofu plan` and `apply` again. No wizard needs to be finished and no project needs to be made by hand.
4. Check on GitHub: https://github.com/settings/apps/authorizations (authorized) and https://github.com/settings/installations (installed, with `tadpole`).

**4. Make the Cloudflare API token.** Dashboard → profile → **API Tokens** → **Create Token** → **Create Custom Token**. Add the two permissions in the table above, set the two resource scopes, set an expiry, create it, copy it once.

**5. Prepare the variables.**

```sh
cd infra/cloudflare
cp terraform.tfvars.example terraform.tfvars   # untracked; Git ignores it
# edit terraform.tfvars: put in the Account ID and the Zone ID (no keys, no tokens)
```

**6. Put the secrets in the shell environment.** zsh or bash (each `read` prompts and does not echo):

```sh
read -rs CLOUDFLARE_API_TOKEN;      export CLOUDFLARE_API_TOKEN
read -rs AWS_ACCESS_KEY_ID;         export AWS_ACCESS_KEY_ID
read -rs AWS_SECRET_ACCESS_KEY;     export AWS_SECRET_ACCESS_KEY
export AWS_ENDPOINT_URL_S3="https://<ACCOUNT_ID>.r2.cloudflarestorage.com"
```

fish: `read -sx CLOUDFLARE_API_TOKEN`, `read -sx AWS_ACCESS_KEY_ID`, `read -sx AWS_SECRET_ACCESS_KEY`, `set -x AWS_ENDPOINT_URL_S3 https://<ACCOUNT_ID>.r2.cloudflarestorage.com`.

**7. Init, plan, read the plan, apply.**

```sh
tofu init
tofu plan -out=tfplan
```

`tofu init` connects to the bucket and finds no state (nothing has been applied, so there is nothing to migrate). Read the plan. It must show exactly **3 resources to add, 0 to change, 0 to destroy**: the project (production branch `site`, source `dills122/tadpole`), the domain `tadpole.shrimpworks.dev`, and the CNAME. The CNAME target shows "known after apply" because it comes from the project. Anything else, stop and do not apply. Then:

```sh
tofu apply tfplan
unset CLOUDFLARE_API_TOKEN      # fish: set -e CLOUDFLARE_API_TOKEN
```

**8. Verify.** (The site shows content only after a first deployment. Creating the project does not start a build: push to the `site` branch, or retry a deployment in the dashboard. Until then the name answers HTTP 522, not a 404; see "First real run".)

```sh
tofu output -raw domain_status               # should reach "active"; re-run `tofu refresh` while it says pending
dig +short tadpole.shrimpworks.dev           # Cloudflare addresses, because the record is proxied
curl -sI https://tadpole.shrimpworks.dev/    # a valid TLS certificate and an HTTP status
```

Also in the dashboard: Workers & Pages → `tadpole` → **Custom domains** shows `tadpole.shrimpworks.dev` as active, and **Settings → Build → Branch control** shows production branch `site`. R2 → `tadpole-tofu-state` shows the object `cloudflare-pages/terraform.tfstate`.

**9. Clean up.** Delete the Cloudflare API token (Dashboard → API Tokens), or let it expire, and unset the shell variables (`unset AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_ENDPOINT_URL_S3`). Make a new Cloudflare token the next time you run this.

## First real run (2026-12-10)

Run by a worker under decision X3 with the owner's R2 keys and API token in the environment. Results, with no ids or secrets:

| Item | Result |
|------|--------|
| `tofu init` against the R2 bucket | **Worked** with `backend.tf` unchanged [measured]. |
| State locking, `use_lockfile = true` | **Worked** on `plan` and `apply`; the fallback `use_lockfile = false` was not needed [measured]. |
| Token permissions | **Enough**: Pages Edit and DNS Edit gave no 403 on plan or apply [measured]. |
| Plan | Exactly 3 to add, 0 to change, 0 to destroy; no Pages project named `tadpole` existed beforehand [measured]. |
| First apply | **Failed** on the Pages project: 401, error 8000011 (see step 3 and Troubleshooting). Nothing was created. |
| Second apply, after the owner reconnected the GitHub app | **Worked**: 3 added, 0 changed, 0 destroyed [measured]. |
| `domain_status` | `error`, then `pending`, then `active`, about five minutes after the apply [measured]. |
| `dig +short` on the site name | Two Cloudflare addresses, as expected for a proxied record [measured]. |
| `curl -sI` on the site name | **HTTP 522 until the first deployment exists**, on the custom domain and on the project's `pages.dev` name alike. A new Pages project builds only on a push to the production branch (`site`), and creating the project does not push, so the first build needs a push to `site` (or a retry from the dashboard). Do not read the 522 as a DNS or domain fault [measured]. |
| `pages.dev` name | The project's name is `tadpole` but its `pages.dev` host has a short random suffix (`tadpole-<suffix>.pages.dev`), not `tadpole.pages.dev`. The CNAME target comes from the resource, so nothing needs changing, but do not type the name by hand [measured]. |

After an empty commit to `site` (owner decision X4), the production deployment succeeded and the site name, `/appcast.xml` and the `pages.dev` host all returned HTTP 200 [measured]. Cloudflare also queued a preview deployment for a pull request branch, so the Pages Preview branch setting is still to be set to None by hand. Not yet seen: the drift check after apply and the import formats (still [unverified]).

## State

State is the object `cloudflare-pages/terraform.tfstate` in the private R2 bucket `tadpole-tofu-state` (`backend.tf`). There is no local state file and nothing to back up from this directory. The state can contain the account id and the project details, so keep the bucket private and never copy the state into an issue, a log or the repository. `.gitignore` also lists `*.tfstate` as a safety net, in case a local state file is ever written by mistake.

R2 has no bucket versioning (X2-3), so there is **no state history**. The state is also easy to rebuild: if it is lost or damaged, the real resources in Cloudflare are not affected, and you rebuild the state by importing the three resources (placeholders are your ids; find the DNS record id in the dashboard or through the zone's DNS records API):

```sh
tofu import cloudflare_pages_project.tadpole '<account_id>/tadpole'
tofu import cloudflare_pages_domain.tadpole  '<account_id>/tadpole/tadpole.shrimpworks.dev'
tofu import cloudflare_dns_record.tadpole    '<zone_id>/<dns_record_id>'
```

The import formats come from the provider docs for each resource [unverified] on a real account. To keep a copy of the state yourself, `tofu state pull > some-private-file` works (the file is as sensitive as the state; keep it out of the repository).

## Undo

`tofu destroy` removes the three resources. Before that, Cloudflare's own warning applies: delete the DNS record first or the name keeps pointing at a project that no longer exists (https://developers.cloudflare.com/pages/configuration/custom-domains/#delete-a-custom-domain); `destroy` removes the CNAME and the domain in dependency order, but read its plan. It does not touch the GitHub app (remove it at https://github.com/settings/installations), the R2 bucket or the R2 token (delete them in the dashboard when you no longer need the state).

## Troubleshooting (entries not marked [measured] are still [unverified])

- **`tofu init` says access denied, or the bucket is not found.** Check `AWS_ENDPOINT_URL_S3` (account id, `.r2.cloudflarestorage.com`, no bucket name), that the key pair is from the R2 token scoped to `tadpole-tofu-state`, and that the bucket name in `backend.tf` matches. A bucket made in a jurisdiction (EU, FedRAMP, US) needs the matching `eu.`, `fedramp.` or `us.` endpoint (https://developers.cloudflare.com/r2/api/tokens/); the automatic location uses the plain endpoint [inferred].
- **`tofu init` complains about a checksum or about an AWS account or credential check.** The `skip_*` flags in `backend.tf` are there to prevent that; if one still appears, copy the exact message into the PR.
- **A lock error or a `412` on `plan` or `apply`.** See X2-3: first check that no other `tofu` run is open; if a crashed run left a lock, `tofu force-unlock <lock id>`; if locking itself is unsupported, set `use_lockfile = false`.
- **The API refuses the Pages project with a message about the repository or its id.** Look up the numeric ids with `gh api repos/dills122/tadpole --jq '.id, .owner.id'` and set `github_repo_id` and `github_owner_id` in `terraform.tfvars` as strings.
- **HTTP 401 with error 8000011 ("internal issue with your Cloudflare Pages Git installation") on creating the project.** Seen on the first real run, with the repository id and owner id set and unset alike, so setting `github_repo_id` and `github_owner_id` did not help. The GitHub connection was not usable by the API. Reauthorize or reinstall the Cloudflare Workers and Pages app (step 3) and run again; nothing is created by the failed apply, so the state stays empty.
- **The API says the GitHub account is not connected.** Step 3 did not finish. Redo it and check both GitHub pages listed there.
- **A DNS record named `tadpole` already exists.** The apply fails on the CNAME. Delete the old record in the dashboard (or import it) and apply again.
- **`domain_status` stays `pending`.** Wait a few minutes first. Then check for CAA records on `shrimpworks.dev` that do not allow Cloudflare's certificate authorities (list in the custom-domains page above).
- **Plan shows a change right after apply (drift) on `build_config` or `deployment_configs`.** The provider fills these in with defaults. Do not apply a change you do not understand; record what you saw in this file.
- **Provider upgrade.** Change the pinned version in `versions.tf` on purpose, run `tofu init -upgrade`, read the plan. The committed `.terraform.lock.hcl` pins the provider checksums.
