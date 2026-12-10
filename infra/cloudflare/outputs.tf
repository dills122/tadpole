output "pages_hostname" {
  description = "The project's pages.dev hostname (the CNAME target)."
  value       = local.pages_hostname
}

output "site_url" {
  description = "Where the site and the appcast will be served."
  value       = "https://${var.domain}/"
}

output "appcast_url" {
  description = "Appcast address recorded in owner decision Q1 (2026-12-09)."
  value       = "https://${var.domain}/appcast.xml"
}

output "domain_status" {
  description = "Pages domain status: initializing, pending, active, deactivated, blocked or error."
  value       = cloudflare_pages_domain.tadpole.status
}
