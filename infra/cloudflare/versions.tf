terraform {
  # Written and validated with OpenTofu 1.12.5. Any 1.x from 1.12 on is accepted; 2.0 is not.
  required_version = "~> 1.12"

  required_providers {
    cloudflare = {
      source = "cloudflare/cloudflare"
      # Exact pin: the v5 provider changes between minor releases. 5.30.0 was the newest
      # release on 2026-12-09. Raise it on purpose, then run `tofu plan` and read the diff.
      version = "= 5.30.0"
    }
  }
}

# No credentials here. The provider reads the API token from the CLOUDFLARE_API_TOKEN
# environment variable in the shell that runs `tofu`. It is never a variable, never a file.
provider "cloudflare" {}
