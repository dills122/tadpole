# site branch: tadpole.shrimpworks.dev

This branch is the whole website for Tadpole, https://tadpole.shrimpworks.dev. It holds **only** static files. It is **not** `main`, so a site change never starts a macOS CI run (CI runs on pull requests and pushes to `main` only).

Note for the owner: Cloudflare Pages serves every file in the output directory, so this README is also public at `/README.md`. It contains no secret.

| Path | What it is |
|---|---|
| `index.html`, `how-it-works/`, `download/`, `trust/`, `faq/`, `404.html` | The pages. Plain HTML and CSS, no JavaScript, no external fonts or analytics. Each page carries its own copy of the header and footer; change all six together. |
| `assets/` | `style.css` (tokens at the top), the logo (copied from `docs/brand/svg` on `main`), and `img/`: the menu bar popover pictures (copied from `docs/usability/popover-readability/` on `main`) and the brand social preview. |
| `design-note.md` | Purpose, audience, type scale, colour tokens with measured contrast, spacing, motion and the hero idea. Read it before changing the look. |
| `appcast.xml` | The Sparkle update feed. **A placeholder: the release script overwrites it on every release.** Never edit it by hand. |
| `_headers` | Cloudflare Pages response headers (a strict content security policy, `nosniff`, no referrer). |

## One-time Cloudflare Pages setup (owner, in the dashboard)

You do these clicks once. Nothing here needs a token, an API key or a secret, and no one else configures Cloudflare.

1. Cloudflare dashboard: **Workers & Pages** > **Create** > **Pages** > **Connect to Git**. Install Cloudflare's GitHub app on your account and choose **Only select repositories** > `dills122/tadpole`.
2. Project name: `tadpole` (this only picks the `*.pages.dev` name).
3. **Production branch: `site`.** (Not `main`.) You must have pushed that branch first; it exists once this PR's base branch does.
4. **Build command: leave blank.** **Build output directory: `/`** (the repo root). If the dashboard will not take `/`, try `.`; the docs do not say which spelling it wants (see below).
5. Save and deploy. The first deploy publishes whatever is on `site`.
6. Project > **Custom domains** > add `tadpole.shrimpworks.dev`. The domain's DNS is on Cloudflare, so the CNAME is added for you after you confirm. Do **not** create the CNAME by hand first (the docs say that gives a 522 error).
7. Project > **Settings** > **Build** > **Branch control**: set **Preview branch** to **None**. Otherwise every other branch and pull request in this repository (this repository has a great many `ao/` branches) would start a Pages build and use up your free builds.
8. Check: open https://tadpole.shrimpworks.dev/ and https://tadpole.shrimpworks.dev/appcast.xml.

The release script (later) commits only `appcast.xml` to `site` and pushes `site`. It never pushes to `main`. Each push to `site` is one Pages build.

## Vendor facts checked on 2026-12-09

**VERIFIED** = read on the vendor's page that day. **UNVERIFIED** = not found stated there; do not rely on it.

### Cloudflare Pages

| Fact | Status | Source |
|---|---|---|
| Free plan: 500 builds per month, 1 build at a time, builds time out after 20 minutes | VERIFIED | https://developers.cloudflare.com/pages/platform/limits/ |
| Free plan: up to 20,000 files per site; 25 MiB per file | VERIFIED | same page |
| Free plan: 100 custom domains per project | VERIFIED | same page |
| Bandwidth limit for static assets | UNVERIFIED (no figure on the limits or serving pages) | |
| Production branch can be a branch other than the default: Settings > Build > Branch control > Production branch | VERIFIED | https://developers.cloudflare.com/pages/configuration/git-integration/github-integration/ and https://developers.cloudflare.com/pages/configuration/branch-build-controls/ |
| A branch must have been pushed before you can pick it as production branch | VERIFIED | https://developers.cloudflare.com/pages/get-started/git-integration/ |
| Pushes to other branches create preview deployments; "Preview branch: None" turns automatic preview builds off | VERIFIED | https://developers.cloudflare.com/pages/configuration/preview-deployments/ and the branch-build-controls page |
| Build command may be left blank when there is no build step | VERIFIED | https://developers.cloudflare.com/pages/configuration/build-configuration/ |
| Output directory value `/` | UNVERIFIED (docs show only `dist`/`public` style values; the root directory setting defaults to the repo root) | |
| Custom domain on a zone already in Cloudflare: the CNAME is added automatically; a hand-made CNAME first gives a 522 | VERIFIED | https://developers.cloudflare.com/pages/configuration/custom-domains/ |
| Default static response header `Cache-Control: public, max-age=0, must-revalidate`, plus `Etag` on 200 responses; `_headers` can override or add headers | VERIFIED | https://developers.cloudflare.com/pages/configuration/serving-pages/ and https://developers.cloudflare.com/pages/configuration/headers/ |
| `/download/index.html` redirects to `/download/` (so `download/index.html` is the page at `/download/`) | VERIFIED for the redirect; serving `/download/` from that file is implied, not stated | https://developers.cloudflare.com/pages/configuration/serving-pages/ |
| Exact permissions the Cloudflare GitHub app asks for | UNVERIFIED (not listed in the docs read; the install screen on GitHub shows them) | |
| Content-Type Pages sends for `.xml` | UNVERIFIED | |

### Sparkle fetching `https://tadpole.shrimpworks.dev/appcast.xml`

| Fact | Status | Source |
|---|---|---|
| The feed must be served over HTTPS; HTTP is blocked by default by App Transport Security | VERIFIED | https://sparkle-project.org/documentation/app-transport-security/ |
| A normal https host needs no ATS exception in `Info.plist` | UNVERIFIED (inferred from the page above; it also says "test updating") | same page |
| The appcast request's User-Agent has the form `<AppName>/<version> Sparkle/<sparkle version>` | VERIFIED | Sparkle source, `SPUUserAgent+Private.m` on the 2.x branch |
| System profiling is off by default (`SUEnableSystemProfiling` NO); when on, it adds query parameters | VERIFIED | https://sparkle-project.org/documentation/customization/ and https://sparkle-project.org/documentation/system-profiling/ |
| How Sparkle treats redirects when fetching the appcast | UNVERIFIED. **Serve the appcast directly, with no redirect, until tried.** | |
| Whether HTTP cache headers affect the appcast fetch (the archive download uses `NSURLRequestReloadIgnoringLocalCacheData`; the appcast call was not found) | UNVERIFIED | |
| Required Content-Type for `appcast.xml` | UNVERIFIED (Sparkle parses the body as XML; no MIME check was found in `SUAppcast.m`) | |
| Whether the appcast fetch needs the network-client entitlement in a sandboxed app | UNVERIFIED (Tadpole is not sandboxed; the docs only say the downloader XPC service is needed for sandboxed apps without that entitlement) | https://sparkle-project.org/documentation/sandboxing/ |

The slice 1 update test (one real update, on the owner's Mac) is the place to settle every UNVERIFIED Sparkle row.

## What this branch must never hold

No deploy token, no Cloudflare API key, no Sparkle private key (it lives only in your login keychain), no credentials of any kind. Design: [`docs/design/updates.md`](https://github.com/dills122/tadpole/blob/main/docs/design/updates.md) on `main`.
