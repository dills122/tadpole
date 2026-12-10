# Remote state in a private Cloudflare R2 bucket, through OpenTofu's S3 backend (owner decision X2,
# 2026-12-09). The bucket must exist first (README, step 2).
#
# Nothing secret and no account id is in this file. The shell that runs `tofu` supplies:
#   AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY   the R2 key pair (bucket-scoped R2 API token)
#   AWS_ENDPOINT_URL_S3                        https://<account id>.r2.cloudflarestorage.com
# The endpoint holds the account id, so it is an environment variable and not an `endpoints` argument.
terraform {
  backend "s3" {
    bucket = "tadpole-tofu-state"
    key    = "cloudflare-pages/terraform.tfstate"

    # R2 has one region value, "auto".
    region = "auto"

    # R2 is not AWS: there is no STS, IAM, metadata service or AWS account id to ask for.
    skip_credentials_validation = true
    skip_metadata_api_check     = true
    skip_region_validation      = true
    skip_requesting_account_id  = true
    skip_s3_checksum            = true
    use_path_style              = true

    # Lock with a `.tflock` object next to the state, written with `If-None-Match`.
    # R2 documents atomic conditional writes. [unverified] until the first real run.
    use_lockfile = true
  }
}
