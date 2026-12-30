#!/usr/bin/env python3
"""Builds the documentation pages of wasape.com from Markdown.

    pip install markdown-it-py==4.0.0
    python3 site/build.py            # writes the pages
    python3 site/build.py --check    # fails if they are out of date

index.html, es/index.html, pricing and the thank-you pages are written by
hand; this only refreshes what is between their `build:` marks. The output is
committed, so serving the site needs no build.
"""

import html
import json
import pathlib
import re
import sys

from markdown_it import MarkdownIt

ROOT = pathlib.Path(__file__).resolve().parent
SRC = ROOT / "src"
SITE = "https://wasape.com"
REPO = "https://github.com/jeronimotech/wasape"
UPDATED = json.loads((SRC / "updated.json").read_text())
ORDER = ["claude-code", "docker", "railway", "aws-ecs", "aws-eks", "azure-container-apps", "azure-aks", "google-cloud-run", "google-gke"]
OUT: dict[str, str] = {}

UI = {
    "en": {
        "home": "", "docs": "docs/", "guides": "guides/", "pricing": "pricing/", "api": "docs/api/", "agents": "docs/agents/", "terms": "terms/", "privacy": "privacy/",
        "skip": "Skip to content", "homelabel": "wasape home", "main": "Main", "other": "Español", "otherlang": "es",
        "nav": [("Features", "#features"), ("Claude Code", "guides/claude-code/"), ("Documentation", "docs/"), ("Deploy", "guides/"), ("Pricing", "pricing/")],
        "signin": "Sign in", "on": "On this page", "all": "All the guides", "crumb": "You are here", "docsname": "Documentation", "guidesname": "Deploy wasape",
        "checked": "How we checked this", "updated": "Updated", "md": "Read as Markdown", "edit": "Suggest a change", "copy": "Copy", "copied": "Copied",
        "legal": 'wasape is an unofficial project. It is not affiliated with, endorsed by or sponsored by WhatsApp LLC or Meta Platforms, Inc. "WhatsApp" is a trademark of WhatsApp LLC, used here only to describe compatibility. Using unofficial clients may violate WhatsApp\'s Terms of Service and can get numbers banned; you are responsible for how you use this software.',
        "tag": "Open-source, self-hostable WhatsApp API with its own engine in Rust.", "project": "Project", "source": "Source code", "issues": "Issues", "specs": "Protocol specs", "apiref": "API reference", "foragents": "For AI agents", "termsname": "Terms of service", "privacyname": "Privacy policy",
    },
    "es": {
        "home": "es/", "docs": "es/docs/", "guides": "es/guias/", "pricing": "es/precios/", "api": "docs/api/", "agents": "es/docs/agentes/", "terms": "es/terminos/", "privacy": "es/privacidad/",
        "skip": "Saltar al contenido", "homelabel": "Inicio de wasape", "main": "Principal", "other": "English", "otherlang": "en",
        "nav": [("Funciones", "es/#funciones"), ("Claude Code", "es/guias/claude-code/"), ("Documentación", "es/docs/"), ("Desplegar", "es/guias/"), ("Precios", "es/precios/")],
        "signin": "Entrar", "on": "En esta página", "all": "Todas las guías", "crumb": "Estás aquí", "docsname": "Documentación", "guidesname": "Desplegar wasape",
        "checked": "Cómo comprobamos esto", "updated": "Actualizada", "md": "Leer en Markdown", "edit": "Sugerir un cambio", "copy": "Copiar", "copied": "Copiado",
        "legal": 'wasape es un proyecto no oficial. No tiene relación con WhatsApp LLC ni con Meta Platforms, Inc., ni cuenta con su respaldo o patrocinio. "WhatsApp" es una marca registrada de WhatsApp LLC, usada aquí solo para describir compatibilidad. Usar clientes no oficiales puede violar los Términos de Servicio de WhatsApp y hacer que bloqueen tus números; tú respondes por el uso que le des.',
        "tag": "API de WhatsApp de código abierto, para alojar tú mismo, con motor propio en Rust.", "project": "Proyecto", "source": "Código fuente", "issues": "Reportes", "specs": "Notas del protocolo", "apiref": "Referencia de la API (en inglés)", "foragents": "Para agentes de IA", "termsname": "Términos del servicio", "privacyname": "Tratamiento de datos",
    },
}

ORG = {"@type": "Organization", "@id": SITE + "/#org", "name": "wasape", "url": SITE + "/", "logo": SITE + "/assets/icon-512.png", "sameAs": [REPO]}


def esc(s: str) -> str:
    return html.escape(s, quote=True)


def slug(text: str) -> str:
    text = re.sub(r"<[^>]+>|`", "", text).lower()
    for a, b in zip("áéíóúñü", "aeiounu"):
        text = text.replace(a, b)
    return re.sub(r"[^a-z0-9]+", "-", re.sub(r"^\d+\.\s*", "", text)).strip("-")


def load(path: pathlib.Path) -> tuple[dict, str]:
    _, head, body = path.read_text().split("---\n", 2)
    meta = dict(line.split(": ", 1) for line in head.strip().splitlines())
    lang = path.parent.name

    def part(m: re.Match) -> str:
        text = (SRC / "parts" / f"{m[1]}.{lang}.md").read_text().strip()
        return re.sub(r"\{\{([\w-]+)\}\}", part, text)

    return meta, re.sub(r"\{\{([\w-]+)\}\}", part, body).strip()


def color(code: str, lang: str) -> str:
    out = []
    for line in code.split("\n"):
        m = re.match(r"^(\s*)(#.*)$", line) or re.match(r"^(.*?\s{2,})(#.*)$", line)
        out.append(f'{esc(m[1])}<span class="c">{esc(m[2])}</span>' if m and lang in ("sh", "yaml") else esc(line))
    return "\n".join(out)


def render(text: str, source: str | None = None) -> tuple[str, list[tuple[str, str]]]:
    md = MarkdownIt("commonmark", {"html": False}).enable("table")
    toc: list[tuple[str, str]] = []
    tokens = md.parse(text)
    for i, t in enumerate(tokens):
        if t.type == "heading_open":
            inline = tokens[i + 1].content
            t.attrSet("id", slug(inline))
            if t.tag == "h2":
                toc.append((slug(inline), re.sub(r"^\d+\.\s*", "", inline).replace("`", "")))
        for c in t.children or []:
            if c.type == "link_open" and source:
                href = str(c.attrGet("href"))
                if not re.match(r"https?:|/|#", href):
                    c.attrSet("href", f"{source}/{href}")
    md.add_render_rule("fence", lambda self, tk, i, o, e: f'<pre tabindex="0"><code>{color(tk[i].content.rstrip(chr(10)), tk[i].info.strip())}</code></pre>\n')
    body = md.renderer.render(tokens, md.options, {})
    body = body.replace("<table>", '<div class="scroll"><table>').replace("</table>", "</table></div>")
    return body, toc


def head(lang: str, path: str, title: str, description: str, pair: str | None, ld: list, og: str = "website", markdown: bool = True) -> str:
    url = f"{SITE}/{path}"
    other = UI[lang]["otherlang"]
    links = ""
    if pair is not None:
        en, es = (path, pair) if lang == "en" else (pair, path)
        links = f'<link rel="alternate" hreflang="en" href="{SITE}/{en}">\n<link rel="alternate" hreflang="es" href="{SITE}/{es}">\n<link rel="alternate" hreflang="x-default" href="{SITE}/{en}">\n'
    if markdown:
        links += f'<link rel="alternate" type="text/markdown" href="/{path}index.md">\n'
    graph = json.dumps({"@context": "https://schema.org", "@graph": ld}, ensure_ascii=False).replace("<", "\\u003c")
    alt = f'<meta property="og:locale:alternate" content="{ {"en": "en_US", "es": "es_CO"}[other] }">\n' if pair is not None else ""
    return f"""<title>{esc(title)}</title>
<meta name="description" content="{esc(description)}">
<link rel="canonical" href="{url}">
{links}<link rel="service-desc" type="application/vnd.oai.openapi+json" href="/openapi.json">
<meta name="robots" content="index, follow, max-image-preview:large, max-snippet:-1">
<meta property="og:type" content="{og}">
<meta property="og:site_name" content="wasape">
<meta property="og:locale" content="{ {"en": "en_US", "es": "es_CO"}[lang] }">
{alt}<meta property="og:title" content="{esc(title)}">
<meta property="og:description" content="{esc(description)}">
<meta property="og:url" content="{url}">
<meta property="og:image" content="{SITE}/assets/og-{lang}.png">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta property="og:image:alt" content="{esc(UI[lang]['tag'])}">
<meta name="twitter:card" content="summary_large_image">
<script type="application/ld+json">{graph}</script>"""


def shell(lang: str, path: str, pair: str | None, head_html: str, main: str) -> str:
    u = UI[lang]
    # The longest that fits: a guide with an entry of its own is not "Deploy".
    here = max((h for _, h in u["nav"] if path.startswith(h)), key=len, default="")
    nav = "\n".join(
        f'      <a class="sec" href="/{h}"{" aria-current=page" if h == here else ""}>{t}</a>' for t, h in u["nav"]
    )
    back = "/" + (pair if pair is not None else UI[u["otherlang"]]["docs"])
    return f"""<!DOCTYPE html>
<html lang="{lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
{head_html}
<link rel="icon" href="/favicon.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="/assets/icon-180.png">
<meta name="theme-color" content="#2A1F7A">
<link rel="stylesheet" href="/assets/style.css">
<script src="/assets/copy.js" defer></script>
</head>
<body data-copy="{u['copy']}" data-copied="{u['copied']}">
<a class="skip" href="#main">{u['skip']}</a>

<header class="top">
  <div class="wrap">
    <a class="brand" href="/{u['home']}" aria-label="{u['homelabel']}"><img src="/assets/mark.svg" alt="" width="30" height="30">wasape</a>
    <nav class="nav" aria-label="{u['main']}">
{nav}
      <a class="lang" href="{back}" hreflang="{u['otherlang']}" lang="{u['otherlang']}">{u['other']}</a>
      <a href="https://app.wasape.com/panel">{u['signin']}</a>
      <a class="gh" href="{REPO}">GitHub</a>
    </nav>
  </div>
</header>

<main id="main">
{main}
</main>

{footer(lang)}
</body>
</html>
"""


def footer(lang: str) -> str:
    u = UI[lang]
    guides = "\n".join(f'          <li><a href="/{g["path"]}/">{esc(g["short"])}</a></li>' for g in GUIDES[lang])
    return f"""<footer>
  <div class="wrap">
    <div class="cols">
      <div>
        <a class="brand" href="/{u['home']}"><img src="/assets/mark.svg" alt="" width="30" height="30">wasape</a>
        <p>{u['tag']}</p>
      </div>
      <nav aria-labelledby="f-guides">
        <h2 id="f-guides">{u['guidesname']}</h2>
        <ul>
{guides}
        </ul>
      </nav>
      <nav aria-labelledby="f-proj">
        <h2 id="f-proj">{u['project']}</h2>
        <ul>
          <li><a href="/{u['docs']}">{u['docsname']}</a></li>
          <li><a href="/{u['api']}">{u['apiref']}</a></li>
          <li><a href="/{u['agents']}">{u['foragents']}</a></li>
          <li><a href="{REPO}">{u['source']}</a></li>
          <li><a href="{REPO}/tree/main/specs">{u['specs']}</a></li>
          <li><a href="{REPO}/issues">{u['issues']}</a></li>
          <li><a href="/{u['terms']}">{u['termsname']}</a></li>
          <li><a href="/{u['privacy']}">{u['privacyname']}</a></li>
        </ul>
      </nav>
    </div>
    <p class="legal">{u['legal']}</p>
  </div>
</footer>"""


def crumbs(lang: str, trail: list[tuple[str, str]]) -> tuple[str, dict]:
    items = [("wasape", UI[lang]["home"]), *trail]
    links = "".join(f'<li><a href="/{h}">{esc(t)}</a></li>' for t, h in items[:-1])
    ld = {"@type": "BreadcrumbList", "itemListElement": [{"@type": "ListItem", "position": n, "name": t, "item": f"{SITE}/{h}"} for n, (t, h) in enumerate(items, 1)]}
    return f'<nav class="crumbs" aria-label="{UI[lang]["crumb"]}"><ol>{links}</ol></nav>', ld


def article(lang: str, path: str, pair: str | None, meta: dict, text: str, trail: list, source: str, edit: str, kind: str = "TechArticle") -> None:
    u = UI[lang]
    body, toc = render(text, source)
    nav, crumb_ld = crumbs(lang, trail)
    contents = "".join(f'<li><a href="#{i}">{esc(t)}</a></li>' for i, t in toc)
    date = UPDATED.get(path, UPDATED["default"])
    ld = [ORG, crumb_ld, {
        "@type": kind, "headline": meta["title"], "description": meta["description"], "inLanguage": lang, "url": f"{SITE}/{path}",
        "image": f"{SITE}/assets/og-{lang}.png", "datePublished": UPDATED["default"], "dateModified": date,
        "author": {"@id": SITE + "/#org"}, "publisher": {"@id": SITE + "/#org"}, "about": {"@id": SITE + "/#software"},
    }]
    checked = f'<p class="checked"><strong>{u["checked"]}.</strong> {esc(meta["checked"])}</p>' if "checked" in meta else ""
    main = f"""<div class="wrap doc">
  <aside>
    <details><summary>{u['on']}</summary><ul>{contents}</ul></details>
  </aside>
  <article>
    {nav}
    <h1>{esc(meta['title'])}</h1>
{body}
    {checked}
    <p class="meta">{u['updated']}: <time datetime="{date}">{date}</time>. <a href="/{path}index.md">{u['md']}</a>. <a href="{edit}">{u['edit']}</a>.</p>
  </article>
</div>"""
    OUT[path + "index.html"] = shell(lang, path, pair, head(lang, path, meta["title"] + (" | wasape" if "wasape" not in meta["title"] else ""), meta["description"], pair, ld, "article"), main)
    note = f"\n\n---\n\n{u['checked']}: {meta['checked']}" if "checked" in meta else ""
    absolute = re.sub(r"\]\(/", f"]({SITE}/", text)
    OUT[path + "index.md"] = f"# {meta['title']}\n\n> {meta['description']}\n\n{absolute}{note}\n"


def refresh(file: str, name: str, content: str) -> None:
    """Replaces what is between `<!-- build:name -->` and `<!-- /build -->`."""
    text = OUT.get(file) or (ROOT / file).read_text()
    new, n = re.subn(rf"(<!-- build:{name} -->).*?(<!-- /build -->)", lambda m: f"{m[1]}\n{content}\n{m[2]}", text, flags=re.S)
    assert n == 1, f"{file}: build:{name} found {n} times"
    OUT[file] = new


def faq(page: str) -> dict:
    items = re.findall(r"<summary>(.*?)</summary>\s*<div>(.*?)</div>", page, re.S)
    text = lambda s: re.sub(r"\s+", " ", html.unescape(re.sub(r"<[^>]+>", "", s))).strip()
    return {"@type": "FAQPage", "mainEntity": [{"@type": "Question", "name": text(q), "acceptedAnswer": {"@type": "Answer", "text": text(a)}} for q, a in items]}


GUIDES = {lang: [load(SRC / lang / f"{n}.md")[0] for n in ORDER] for lang in ("en", "es")}


def main() -> None:
    plans = json.loads((SRC / "plans.json").read_text())
    for lang, other in (("en", "es"), ("es", "en")):
        u = UI[lang]
        edit = f"{REPO}/edit/main/site/src/{lang}"
        for n in ORDER:
            meta, text = load(SRC / lang / f"{n}.md")
            pair = load(SRC / other / f"{n}.md")[0]["path"] + "/"
            path = meta["path"] + "/"
            article(lang, path, pair, meta, text, [(u["guidesname"], u["guides"]), (meta["short"], path)], "", f"{edit}/{n}.md")
        for n, key in (("guides", "guides"), ("docs", "docs"), ("agents", "agents")):
            meta, text = load(SRC / lang / f"{n}.md")
            path = u[key]
            trail = {"guides": [(u["guidesname"], path)], "docs": [(u["docsname"], path)], "agents": [(u["docsname"], u["docs"]), (u["foragents"], path)]}[n]
            article(lang, path, UI[other][key], meta, text, trail, "", f"{edit}/{n}.md")
        for n in ("terms", "privacy"):
            meta, text = load(SRC / lang / f"{n}.md")
            article(lang, u[n], UI[other][n], meta, text, [(u[n + "name"], u[n])], "", f"{edit}/{n}.md", "Article")
        # Pages written by hand.
        software = {
            "@type": "SoftwareApplication", "@id": SITE + "/#software", "name": "wasape", "url": f"{SITE}/{u['home']}", "description": u["tag"],
            "applicationCategory": "DeveloperApplication", "operatingSystem": "Linux, macOS, Docker, Kubernetes", "softwareHelp": f"{SITE}/{u['docs']}",
            "license": "https://www.apache.org/licenses/LICENSE-2.0", "isAccessibleForFree": True, "image": f"{SITE}/assets/og-{lang}.png", "publisher": {"@id": SITE + "/#org"},
            "offers": [{"@type": "Offer", "name": "Self-hosted", "price": "0", "priceCurrency": "USD"}]
            + [{"@type": "Offer", "name": f"wasape cloud {p['name'][lang]}", "price": str(p["price"]), "priceCurrency": "USD", "url": f"{SITE}/{u['pricing']}"} for p in plans],
        }
        code = {"@type": "SoftwareSourceCode", "name": "wasape", "codeRepository": REPO, "programmingLanguage": "Rust", "license": "https://www.apache.org/licenses/LICENSE-2.0"}
        site = {"@type": "WebSite", "@id": SITE + "/#site", "url": SITE + "/", "name": "wasape", "inLanguage": ["en", "es"], "publisher": {"@id": SITE + "/#org"}}
        for file, path, pair, ld in (
            (f"{u['home']}index.html", u["home"], UI[other]["home"], [ORG, site, software, code]),
            (f"{u['pricing']}index.html", u["pricing"], UI[other]["pricing"], [ORG, software]),
        ):
            page = (ROOT / file).read_text()
            title = re.search(r"<title>(.*?)</title>", page)
            desc = re.search(r'<meta name="description" content="(.*?)">', page)
            assert title and desc, file
            if "<summary>" in page:
                ld = [*ld, faq(page)]
            if path == u["pricing"]:
                ld.append(crumbs(lang, [({"en": "Pricing", "es": "Precios"}[lang], path)])[1])
            refresh(file, "head", head(lang, path, html.unescape(title[1]), html.unescape(desc[1]), pair, ld, markdown=False))
            refresh(file, "footer", footer(lang))
        thanks = {"en": "thanks/index.html", "es": "es/gracias/index.html"}[lang]
        refresh(thanks, "footer", footer(lang))

    api = (ROOT.parent / "docs/api.md").read_text()
    api = api.split("\n", 1)[1].strip()
    meta = {"title": "wasape API reference", "description": "Every endpoint, webhook and setting of wasape, the open-source WhatsApp API: sending, receiving, groups, channels, status updates, calls, accounts and running it."}
    article("en", "docs/api/", None, meta, api, [("Documentation", "docs/"), ("API reference", "docs/api/")], REPO + "/blob/main/docs", f"{REPO}/edit/main/docs/api.md")
    OUT["openapi.json"] = (ROOT.parent / "docs/openapi.json").read_text()

    # For language models: a map, and everything in one file.
    line = lambda t, p, d: f"- [{t}]({SITE}/{p}index.md): {d}"
    metas = [load(SRC / "en" / f"{n}.md")[0] for n in ORDER]
    llms = (SRC / "llms.md").read_text()
    llms = llms.replace("{{guides}}", "\n".join(line(m["title"], m["path"] + "/", m["description"]) for m in metas))
    OUT["llms.txt"] = llms
    pages = ["guides/", *(m["path"] + "/" for m in metas), "docs/agents/", "docs/api/"]
    OUT["llms-full.txt"] = llms + "".join(f"\n\n<!-- {SITE}/{p} -->\n\n{OUT[p + 'index.md']}" for p in pages)
    OUT["robots.txt"] = (SRC / "robots.txt").read_text()

    urls = []
    pairs = [(f"{UI['en'][k]}", f"{UI['es'][k]}") for k in ("home", "docs", "guides", "pricing", "agents", "terms", "privacy")]
    pairs += [(a["path"] + "/", b["path"] + "/") for a, b in zip(GUIDES["en"], GUIDES["es"])]
    for en, es in pairs:
        alt = "".join(f'<xhtml:link rel="alternate" hreflang="{h}" href="{SITE}/{p}"/>' for h, p in (("en", en), ("es", es), ("x-default", en)))
        for p in (en, es):
            urls.append(f"<url><loc>{SITE}/{p}</loc><lastmod>{UPDATED.get(p, UPDATED['default'])}</lastmod>{alt}</url>")
    urls.append(f"<url><loc>{SITE}/docs/api/</loc><lastmod>{UPDATED.get('docs/api/', UPDATED['default'])}</lastmod></url>")
    OUT["sitemap.xml"] = '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">\n' + "\n".join(urls) + "\n</urlset>\n"

    links()
    stale = [f for f, c in OUT.items() if not (ROOT / f).exists() or (ROOT / f).read_text() != c]
    if "--check" in sys.argv:
        if stale:
            sys.exit("out of date, run site/build.py: " + ", ".join(stale))
        return
    for f in stale:
        (ROOT / f).parent.mkdir(parents=True, exist_ok=True)
        (ROOT / f).write_text(OUT[f])
    print(f"{len(OUT)} files, {len(stale)} changed")


def links() -> None:
    """Every internal link and anchor leads somewhere."""
    ids = {f: set(re.findall(r'\bid="([^"]+)"', c)) for f, c in OUT.items() if f.endswith(".html")}
    bad = []
    for f, c in OUT.items():
        if not f.endswith(".html"):
            continue
        for h in re.findall(r'(?:href|src)="([^"]*)"', c):
            h = html.unescape(h).removeprefix(SITE)
            if re.match(r"https?:|mailto:|data:", h):
                continue
            target, _, anchor = h.partition("#")
            if not target:
                file = f
            elif target.startswith("/"):
                file = target[1:]
            else:
                file = str((ROOT / f).parent.joinpath(target).resolve().relative_to(ROOT))
            if file in ("", ".") or file.endswith("/"):
                file = file.strip(".") + "index.html"
            if file not in OUT and not (ROOT / file).is_file():
                bad.append(f"{f}: {h}")
            elif anchor and file in ids and anchor not in ids[file]:
                bad.append(f"{f}: {h}")
    assert not bad, "broken links:\n" + "\n".join(sorted(set(bad)))


main()
