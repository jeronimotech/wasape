# wasape.com

Static website for wasape: plain HTML and CSS, no build step, no external requests.

Currently served from Railway (project `jeronimo-wasape`, service `wasape-landing`): a
`caddy:2-alpine` image with this folder copied to `/srv`. The GitHub Pages notes below are an
alternative for forks.

```
site/
  index.html        English (main)
  es/index.html     Spanish
  assets/style.css  all styles
  assets/mark.svg   logo mark
  favicon.svg
  CNAME             wasape.com
```

Preview locally: open `index.html` in a browser, or run `python3 -m http.server -d site 8000`
from the repo root and go to http://localhost:8000.

## Deploy with GitHub Pages

1. In the repository settings, go to **Pages** and set **Source** to **GitHub Actions**.
2. Add a workflow such as `.github/workflows/pages.yml`:

```yaml
name: site
on:
  push:
    branches: [main]
    paths: ["site/**"]
  workflow_dispatch:
permissions:
  contents: read
  pages: write
  id-token: write
concurrency:
  group: pages
  cancel-in-progress: true
jobs:
  deploy:
    runs-on: ubuntu-latest
    environment:
      name: github-pages
      url: ${{ steps.deployment.outputs.page_url }}
    steps:
      - uses: actions/checkout@v4
      - uses: actions/configure-pages@v5
      - uses: actions/upload-pages-artifact@v3
        with:
          path: site
      - id: deployment
        uses: actions/deploy-pages@v4
```

3. DNS for `wasape.com` (apex): `A` records to `185.199.108.153`, `185.199.109.153`,
   `185.199.110.153`, `185.199.111.153` (and optionally the `AAAA` records
   `2606:50c0:8000::153` … `2606:50c0:8003::153`), plus `CNAME www → jeronimotech.github.io`.
   Then set the custom domain to `wasape.com` in **Pages** and enable **Enforce HTTPS**.
   With the Actions source, the custom domain set in settings is what counts; `CNAME` is kept for reference.
4. `wasape.co`: GitHub Pages serves one custom domain per site, so redirect `wasape.co`
   (and `www.wasape.co`) to `https://wasape.com` with the registrar's URL redirect.

## Editing

- Keep `index.html` and `es/index.html` in step: same sections, same facts.
- Only list a feature under "Works today" once it is verified against live accounts;
  everything else goes under the roadmap.
- Keep the disclaimer band and footer notice. Don't use WhatsApp or Meta logos or branding.
