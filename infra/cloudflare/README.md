# Cloudflare setup for the Tadpole site (OpenTofu)

Owner decision X1 (2026-12-09): build the Cloudflare side with OpenTofu instead of clicking through the dashboard. Decision Q1 (2026-12-09): the site is `https://tadpole.shrimpworks.dev/` and the appcast is `https://tadpole.shrimpworks.dev/appcast.xml`. Disk images may stay GitHub release files.

This directory only describes the setup. **Nothing here has been applied.** No worker holds the Cloudflare token or ran `tofu plan` or `tofu apply`; you run both, in your own shell. [unverified] on a real account: every claim below that says "the plan will show" is from the provider docs and a schema check, not from a run.

## What it creates

| # | Resource | What it does |
|---|----------|--------------|
| 1 | `cloudflare_pages_project.tadpole` | A Pages project named `tadpole`, connected to the GitHub repository `dills122/treepool`. **Production branch `site`** (never `main`). No build command, output directory `/`, root directory `/`. Only the production branch builds; previews are off. |
| 2 | `cloudflare_pages_domain.tadpole` | Attaches `tadpole.shrimpworks.dev` to that project. This is what makes Pages accept the hostname. |
| 3 | `cloudflare_dns_record.tadpole` | A **proxied CNAME** `tadpole.shrimpworks.dev` → `<project>.pages.dev` in the `shrimpworks.dev` zone. |

Not created: the content (another worker builds it on the `site` branch), the bare apex `shrimpworks.dev` (not involved), the GitHub connection itself (step 2 below), anything else in the account or zone.

## What was checked, and what was not

Read on 2026-12-09. **Verified** = read in the cited page or measured here. **Unverified** = needs a real run on your account.

| # | Question | Result | Source (exact URL read) |
|---|----------|--------|-------------------------|
| 1 | Can the provider create a Pages project with a GitHub source and a non-default production branch? | **Verified in docs and by `tofu validate`.** `cloudflare_pages_project` takes `production_branch`, and `source = { type = "github", config = { owner, repo_name, production_branch, ... } }`. `tofu validate` accepts this configuration against the real 5.30.0 schema. **Unverified:** that the API accepts it without `owner_id` / `repo_id` (both are optional in the schema; see Troubleshooting). | https://raw.githubusercontent.com/cloudflare/terraform-provider-cloudflare/main/docs/resources/pages_project.md |
| 2 | Is one manual authorization of the Cloudflare GitHub app still needed? | **Yes, verified in docs.** The provider doc says a `source` block needs a GitHub account already connected to Cloudflare. Cloudflare says the first connection sends you to GitHub to authorize the **Cloudflare Workers and Pages** app once, and the app must also be installed on the GitHub account that owns the repository. There is no API for this. Where to click: step 2 below. **Unverified:** that leaving the dashboard wizard before "Begin setup" keeps the authorization and install (it should; check on GitHub, step 2). | https://raw.githubusercontent.com/cloudflare/terraform-provider-cloudflare/main/docs/resources/pages_project.md and https://developers.cloudflare.com/pages/configuration/git-integration/github-integration/ and https://developers.cloudflare.com/pages/get-started/git-integration/ |
| 3 | How are the custom domain and DNS record created and verified? Is a bare apex involved? | **Verified in docs.** `cloudflare_pages_domain` attaches the hostname. The provider doc says it does **not** create the DNS record, so `cloudflare_dns_record` creates the proxied CNAME to the project's `pages.dev` name. A CNAME made without first attaching the domain gives a 522 error, so the record depends on the domain resource. Our name is a subdomain, so the zone does not need apex setup (apex needs the zone on Cloudflare, which it already is, but it is not used here). Verification: the `domain_status` output (`initializing`, `pending`, then `active` once the certificate is issued), then the `curl` check in step 6. CAA records on the zone can block certificate issue (none known; check in the dashboard if status stays `pending`). **Unverified:** the real status sequence and how long it takes. | https://raw.githubusercontent.com/cloudflare/terraform-provider-cloudflare/main/docs/resources/pages_domain.md and https://raw.githubusercontent.com/cloudflare/terraform-provider-cloudflare/main/docs/resources/dns_record.md and https://developers.cloudflare.com/pages/configuration/custom-domains/ |
| 4 | Free-tier limits that matter | **Verified.** 500 builds a month and 1 build at a time; builds time out at 20 minutes; 100 custom domains per project; 100 projects per account; 20,000 files per site; 25 MiB per file; deployments kept 30 days (the 100 newest and the current production one are always kept). Static requests are free and unlimited. The 500-build limit is why previews are off: the repository has many `ao/*` branches. A site of plain files is far below every other limit. | https://developers.cloudflare.com/pages/platform/limits/ and https://developers.cloudflare.com/pages/functions/pricing/ |
| 5 | Current provider major version | **Verified: v5.** Newest release 5.30.0, published 2026-12-05 03:21 UTC (2026-12-04 22:21 America/Toronto). The OpenTofu registry also lists 5.30.0 as its newest 5.x. v5 renamed resources and made blocks into objects, so v4 examples found online do not apply (for example `cloudflare_record` is now `cloudflare_dns_record`). | https://api.github.com/repos/cloudflare/terraform-provider-cloudflare/releases/latest and https://registry.opentofu.org/v1/providers/cloudflare/cloudflare/versions |

Two notes from the Cloudflare pages that you may want to know:

- Cloudflare now says new Git-connected apps should use Workers Builds (Workers static assets) and not Pages (https://developers.cloudflare.com/pages/get-started/git-integration/). The decision for Pages stands (X1, Q1); this is a note for a later review, not a blocker.
- A Pages project connected through Git cannot be switched to Direct Upload later (same page).

Also checked here: `tofu fmt -check` and `tofu validate` pass with OpenTofu 1.12.5 and provider 5.30.0, with no credentials. `tofu plan` was **not** run (it calls the Cloudflare API).

## The API token (exactly what it needs)

One custom token, **two** permissions, nothing else:

| Scope | Permission (dashboard name) | Access |
|-------|-----------------------------|--------|
| Account | Cloudflare Pages | **Edit** |
| Zone | DNS | **Edit** |

Resources: account = your one account only (not "All accounts"); zone = **Specific zone → shrimpworks.dev** (not "All zones"). No Account Settings, no Zone Settings, no Zone Read, no Workers, no User permissions. Set an expiry a few days out, and delete the token after the apply (step 7).

Source: https://developers.cloudflare.com/fundamentals/api/reference/permissions/ (the list of names) and the provider's "Accepted Permissions" for each resource. **Unverified:** the provider docs also name "Pages Metadata Read", which is not in Cloudflare's token list; "Cloudflare Pages: Edit" should cover it. If `tofu plan` fails with a 403 that names a missing permission, add only that one and note it in this file.

The token lives only in the `CLOUDFLARE_API_TOKEN` environment variable of the shell that runs `tofu`. It is not a variable, not in a file, not in Git, not in the state.

## Run steps

Run everything in your own terminal, from this directory. OpenTofu is `/opt/homebrew/bin/tofu`.

**1. Find the two ids.** Dashboard → Workers & Pages overview: the **Account ID** is on the right. Dashboard → the `shrimpworks.dev` site, overview: the **Zone ID** is on the right.

**2. Connect GitHub once (the one dashboard step).**

1. Dashboard → **Workers & Pages** → **Create application** → at the bottom, the link **Get started** / **Continue to Pages** → **Import an existing Git repository** → **GitHub**.
2. GitHub opens. **Authorize** the "Cloudflare Workers and Pages" app, then **install** it on your `dills122` account. Choose **Only select repositories → treepool** (Cloudflare recommends limiting it to the repositories you build).
3. Back in Cloudflare you can stop at the repository list. **Do not click Begin setup**; OpenTofu creates the project.
4. Check on GitHub: https://github.com/settings/apps/authorizations (authorized) and https://github.com/settings/installations (installed, with `treepool`).

**3. Make the token.** Dashboard → profile → **API Tokens** → **Create Token** → **Create Custom Token**. Add the two permissions in the table above, set the two resource scopes, set an expiry, create it, copy it once.

**4. Prepare the variables.**

```sh
cd infra/cloudflare
cp terraform.tfvars.example terraform.tfvars   # untracked; Git ignores it
# edit terraform.tfvars: put in the Account ID and the Zone ID
```

**5. Plan, read it, then apply.** Put the token in the environment without leaving it in your shell history (the `read` line prompts and does not echo):

```sh
# zsh or bash:
read -rs CLOUDFLARE_API_TOKEN && export CLOUDFLARE_API_TOKEN
# fish instead:  read -sx CLOUDFLARE_API_TOKEN
tofu init
tofu plan -out=tfplan
```

Read the plan. It must show exactly **3 resources to add, 0 to change, 0 to destroy**: the project (production branch `site`, source `dills122/treepool`), the domain `tadpole.shrimpworks.dev`, and the CNAME. The CNAME target shows "known after apply" because it comes from the project. Anything else, stop and do not apply. Then:

```sh
tofu apply tfplan
unset CLOUDFLARE_API_TOKEN      # fish: set -e CLOUDFLARE_API_TOKEN
```

**6. Verify.** (The site shows content only after the other worker's pages are on the `site` branch; before that, you will see the placeholder `README.md` or a 404. That is expected.)

```sh
tofu output                                  # domain_status should reach "active"; re-run `tofu refresh` while it says pending
dig +short tadpole.shrimpworks.dev           # Cloudflare addresses, because the record is proxied
curl -sI https://tadpole.shrimpworks.dev/    # a valid TLS certificate and an HTTP status
```

Also in the dashboard: Workers & Pages → `tadpole` → **Custom domains** shows `tadpole.shrimpworks.dev` as active, and **Settings → Build → Branch control** shows production branch `site`.

**7. Clean up the token.** Dashboard → API Tokens → delete the token (or let it expire). Make a new one the next time you run this.

## State: local, ignored, and how to back it up

State is the file `terraform.tfstate` in this directory. Git ignores it (see `.gitignore`), and so it ignores `*.tfvars`, plans and `.terraform/`. It can contain the **account id** and the project details, so treat it as private: never commit it, never paste it into an issue or a log.

Back it up by copying `terraform.tfstate` (and `terraform.tfstate.backup`, which OpenTofu writes before each change) to a private place outside the repository after every apply: an encrypted disk image, or your password manager as an attachment. Do not put it in a public or shared folder. If you lose it, nothing breaks in Cloudflare, but OpenTofu forgets what it manages. Recover by importing the three resources (the placeholders are your ids; find the DNS record id in the dashboard or through the zone's DNS records API):

```sh
tofu import cloudflare_pages_project.tadpole '<account_id>/tadpole'
tofu import cloudflare_pages_domain.tadpole  '<account_id>/tadpole/tadpole.shrimpworks.dev'
tofu import cloudflare_dns_record.tadpole    '<zone_id>/<dns_record_id>'
```

(The import formats come from the provider docs for each resource. [unverified] on a real account.)

## Undo

`tofu destroy` removes the three resources. Before that, Cloudflare's own warning applies: delete the DNS record first or the name keeps pointing at a project that no longer exists (https://developers.cloudflare.com/pages/configuration/custom-domains/#delete-a-custom-domain); `destroy` removes the CNAME and the domain in dependency order, but read its plan. It does not touch the GitHub app; remove that at https://github.com/settings/installations.

## Troubleshooting (all [unverified] until a first real run)

- **The API refuses the project with a message about the repository or its id.** Look up the numeric ids with `gh api repos/dills122/treepool --jq '.id, .owner.id'` and set `github_repo_id` and `github_owner_id` in `terraform.tfvars` as strings.
- **The API says the GitHub account is not connected.** Step 2 did not finish. Redo it and check both GitHub pages listed there.
- **A DNS record named `tadpole` already exists.** The apply fails on the CNAME. Delete the old record in the dashboard (or import it) and apply again.
- **`domain_status` stays `pending`.** Wait a few minutes first. Then check for CAA records on `shrimpworks.dev` that do not allow Cloudflare's certificate authorities (list in the custom-domains page above).
- **Plan shows a change right after apply (drift) on `build_config` or `deployment_configs`.** The provider fills these in with defaults. Do not apply a change you do not understand; record what you saw in this file.
- **Provider upgrade.** Change the pinned version in `versions.tf` on purpose, run `tofu init -upgrade`, read the plan. The committed `.terraform.lock.hcl` pins the provider checksums.
