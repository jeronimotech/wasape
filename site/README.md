# wasape.com

Static website for wasape, with no external requests. English at the root, Spanish under `es/`.

```
site/
  index.html, pricing/, thanks/      written by hand, and their Spanish versions in es/
  src/                               guides and documentation, in Markdown
  build.py                           makes their pages, llms.txt, sitemap.xml and the rest
  assets/                            styles, fonts and images
  Caddyfile                          how it is served
```

After changing anything in `src/`, `docs/api.md` or `docs/openapi.json`:

```sh
pip install markdown-it-py==4.0.0
python3 site/build.py
```

It also checks every internal link, and CI fails if the output is out of date. The result is committed. In the pages written by hand, it refreshes only what is between `<!-- build:… -->` marks: search and social metadata, and the footer.

Preview: `python3 -m http.server -d site 8000`, then http://localhost:8000.

It is served from Railway (project `jeronimo-wasape`, service `wasape-landing`), with a `caddy:2-alpine` image.

## Editing

- Keep both languages in step: same pages, same facts. A guide is one file in `src/en/` and one in `src/es/`, with the same name.
- Prices are in `src/plans.json`, in the pages written by hand, in `src/llms.md` and in the `WASAPE_PLANS` setting of the server.
- A guide says in `checked` how it was checked. Keep it true.
- When a page changes for real, put its date in `src/updated.json`.
- Only list a feature once it is verified against live accounts.
- Keep the disclaimer band and the footer notice. Do not use WhatsApp or Meta logos or branding.
