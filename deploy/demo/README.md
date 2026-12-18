# Public demo server additions

These files are not part of the release bundle. They are what the public demo
server (pocrdemo.org) adds on top of a normal install from
[docs/install.md](../../docs/install.md):

- `public/`: the About, Privacy and Terms pages, served without a login at
  `/about`, `/privacy` and `/terms`. The Google sign-in screen links to them.
- `public-pages.conf`: the nginx locations for those pages. The nginx image
  includes any file mounted under `/etc/nginx/public.d/` in the main server.
- `www-redirect.conf`: sends `www.` to the bare host name, apart from the pages.
- `compose.demo.yaml`: mounts the three items above into the nginx service.
  Install it on the server as `compose.override.yaml`.

To update the demo, copy the changed files to the install directory on the
server and run `sudo docker compose up -d --force-recreate nginx`.

The `public.d` include first ships in the release after 0.4.0. A server still
on 0.4.0 needs its own copy of that release's `app.conf.template` with the
include line added, mounted over `/etc/nginx/templates/app.conf.template`;
remove that mount when upgrading.

The demo's `.env` also differs from a real install: it allows any Gmail
address (`POCR_ALLOWED_EMAIL_DOMAINS=gmail.com,...` with `OAUTH_PROVIDER=google`)
and uses the sandbox settings in install.md, "Try it with the public CDS Hooks
sandbox". Synthetic data only.
