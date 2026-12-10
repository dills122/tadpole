variable "cloudflare_account_id" {
  sensitive   = true
  description = "Cloudflare account id that owns the Pages project. Supplied in terraform.tfvars (untracked)."
  type        = string

  validation {
    condition     = can(regex("^[0-9a-f]{32}$", var.cloudflare_account_id))
    error_message = "The account id is 32 lowercase hex characters (Workers & Pages overview, right-hand side)."
  }
}

variable "cloudflare_zone_id" {
  sensitive   = true
  description = "Zone id of shrimpworks.dev, where the DNS record is created. Supplied in terraform.tfvars (untracked)."
  type        = string

  validation {
    condition     = can(regex("^[0-9a-f]{32}$", var.cloudflare_zone_id))
    error_message = "The zone id is 32 lowercase hex characters (shrimpworks.dev overview page, right-hand side)."
  }
}

variable "project_name" {
  description = "Name of the Pages project. It becomes <name>.pages.dev, unless that name is taken."
  type        = string
  default     = "tadpole"
}

variable "domain" {
  description = "Custom domain served by the project. A subdomain; the bare apex is not used."
  type        = string
  default     = "tadpole.shrimpworks.dev"

  validation {
    condition     = length(split(".", var.domain)) >= 3
    error_message = "domain must be a subdomain such as tadpole.shrimpworks.dev, not a bare apex."
  }
}

variable "production_branch" {
  description = "Git branch Pages publishes as production. The site branch, never main."
  type        = string
  default     = "site"

  validation {
    condition     = var.production_branch != "main"
    error_message = "The Pages production branch must not be main. Use the site branch."
  }
}

variable "github_owner" {
  description = "GitHub user or organization that owns the repository."
  type        = string
  default     = "dills122"
}

variable "github_repo" {
  description = "GitHub repository connected to the Pages project."
  type        = string
  default     = "tadpole"
}

variable "github_owner_id" {
  description = "Optional numeric GitHub owner id. Leave null unless the API asks for it (see README, Troubleshooting)."
  type        = string
  default     = null
}

variable "github_repo_id" {
  description = "Optional numeric GitHub repository id. Leave null unless the API asks for it (see README, Troubleshooting)."
  type        = string
  default     = null
}
