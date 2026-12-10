# Cloudflare Pages site for Tadpole (owner decision X1, 2026-12-09).
#
# Three resources, in this order:
#   1. the Pages project, connected to the GitHub repository, production branch `site`;
#   2. the custom domain on that project (this is what makes Pages accept the hostname);
#   3. a proxied CNAME in the shrimpworks.dev zone that points the hostname at <project>.pages.dev.
#
# The GitHub connection needs a one-time click in the dashboard first (README, step 2).

resource "cloudflare_pages_project" "tadpole" {
  account_id        = var.cloudflare_account_id
  name              = var.project_name
  production_branch = var.production_branch

  # Static files, no build step: no build command, output directory is the branch root.
  build_config = {
    destination_dir = "/"
    root_dir        = "/"
  }

  source = {
    type = "github"
    config = {
      owner                          = var.github_owner
      repo_name                      = var.github_repo
      owner_id                       = var.github_owner_id
      repo_id                        = var.github_repo_id
      production_branch              = var.production_branch
      production_deployments_enabled = true
      # Only the production branch builds. The repository has many ao/* branches and the free plan
      # allows 500 builds a month; a preview build per push would eat that for nothing.
      preview_deployment_setting = "none"
      pr_comments_enabled        = false
    }
  }
}

resource "cloudflare_pages_domain" "tadpole" {
  account_id   = var.cloudflare_account_id
  project_name = cloudflare_pages_project.tadpole.name
  name         = var.domain
}

locals {
  # The project's pages.dev hostname. Pages adds a random suffix when <name>.pages.dev is taken, so
  # the CNAME target is read from the project instead of being built from the name.
  pages_hostname = endswith(cloudflare_pages_project.tadpole.subdomain, ".pages.dev") ? cloudflare_pages_project.tadpole.subdomain : "${cloudflare_pages_project.tadpole.subdomain}.pages.dev"
}

resource "cloudflare_dns_record" "tadpole" {
  zone_id = var.cloudflare_zone_id
  name    = var.domain
  type    = "CNAME"
  content = local.pages_hostname
  proxied = true
  ttl     = 1 # 1 means automatic; required by the provider, and the only value allowed for a proxied record
  comment = "Tadpole site on Cloudflare Pages. Managed by OpenTofu (infra/cloudflare)."

  # Pages must know the hostname first. A CNAME that exists before the domain is attached
  # answers with a 522 error (Cloudflare custom-domains page).
  depends_on = [cloudflare_pages_domain.tadpole]
}
