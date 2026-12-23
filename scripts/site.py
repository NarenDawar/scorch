"""Builds the website into target/site from site/ and the Markdown docs.

Needs `pip install markdown-it-py`. GitHub runs this on every push that changes the docs.
"""

import html
import json
import random
import re
import shutil
from pathlib import Path

from markdown_it import MarkdownIt

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "target" / "site"
URL = "https://narendawar.github.io/scorch/"
REPO = "https://github.com/NarenDawar/scorch"
# Proves to IndexNow (Bing and others) that a "please crawl this" ping comes from us.
INDEXNOW_KEY = "7c1f0a52be8d4d0f9b36e2a4c85d1e97"

HOME_TITLE = "Scorch: a programming language that compiles to Minecraft datapacks"
HOME_DESCRIPTION = (
    "Write Minecraft Java datapacks with functions, loops and arrays. Scorch is a free, open "
    "source compiler that turns typed code into few, fast mcfunction commands.")

# slug: (source, menu name, title, description)
PAGES = {
    "language": (
        "docs/language.md", "Language",
        "Scorch language guide: arrays, macros and recursion in Minecraft datapacks",
        "How to use arrays, recursion, exported functions and run-time values in commands when "
        "you write a Minecraft datapack in the Scorch language."),
    "command-facts": (
        "docs/command-facts.md", "Command facts",
        "How Minecraft commands really behave: scoreboard math, limits and cost",
        "Measured on Minecraft Java 26.4.1: how scoreboard division rounds, function recursion "
        "depth, what counts toward the command limit, macro cost and pack format."),
    "arena": (
        "examples/arena/README.md", "Arena",
        "Arena: a wave survival datapack for Minecraft Java 26.4.1",
        "A free vanilla datapack: survive ten waves of mobs around the spot where you stand, with "
        "a boss bar, rewards and ravagers. Written in the Scorch language."),
    "errors": (
        "docs/errors.md", "Errors",
        "Scorch compiler error codes",
        "Every error code of the Scorch datapack compiler, what it means and an example that "
        "causes it."),
    "development": (
        "docs/development.md", "Development",
        "Inside the Scorch compiler: optimizations, benchmarks and tests",
        "How the Scorch compiler optimizes Minecraft datapacks, how it compares with hand-written "
        "mcfunction files, and how it is tested against the real game."),
    "codegen": (
        "docs/codegen.md", "Code generation",
        "How Scorch turns code into mcfunction files",
        "How functions, loops, arrays, recursion and macros become Minecraft commands: score "
        "holders, function files, calls and storage."),
    "semantics": (
        "docs/semantics.md", "Measurements",
        "Measured command semantics of Minecraft Java 26.4.1",
        "Raw measurements of scoreboard operations, execute, function, return, macro and storage "
        "commands on a vanilla Minecraft Java 26.4.1 server."),
}
MENU = ["language", "arena", "command-facts"]

TOKENS = {
    "sco": re.compile(
        r'(?P<c>//[^\n]*|#\[\w+\])|(?P<s>"[^"\n]*")|(?P<n>\b\d+\b)|(?P<k>\b(?:export|fn|let|var|'
        r"const|if|else|while|for|in|return|break|continue|run|true|false|int|bool)\b)"),
    "mcfunction": re.compile(
        r'(?P<c>^\#[^\n]*)|(?P<s>"[^"\n]*"|\$\(\w+\))|(?P<k>^[$/]?[a-z]+\b|(?<=run )[a-z]+\b)|'
        r"(?P<n>(?<= )-?\d+\b)", re.M),
}


def highlight(code, lang):
    """HTML for a piece of code (plain text in, escaped text out)."""
    pattern = TOKENS.get(lang)
    if not pattern:
        return html.escape(code)
    parts, end = [], 0
    for match in pattern.finditer(code):
        parts.append(html.escape(code[end:match.start()]))
        parts.append(f'<span class="{match.lastgroup}">{html.escape(match.group())}</span>')
        end = match.end()
    return "".join(parts) + html.escape(code[end:])


def slugify(text):
    """The same anchors GitHub gives headings."""
    return re.sub(r"[^\w\- ]", "", text.lower()).replace(" ", "-")


def link(target, source, prefix):
    """Points a link between Markdown files at the site, or at GitHub."""
    if re.match(r"[a-z]+:|#", target):
        return target
    path, _, anchor = target.partition("#")
    file = ((ROOT / source).parent / path).resolve()
    assert file.exists(), f"{source}: broken link {target}"
    name = file.relative_to(ROOT).as_posix()
    for slug, page in PAGES.items():
        if page[0] == name:
            return f"{prefix}{slug}/" + (f"#{anchor}" if anchor else "")
    return f"{REPO}/{'tree' if file.is_dir() else 'blob'}/master/{name}"


def render_markdown(source, prefix):
    md = MarkdownIt("commonmark").enable("table")
    tokens = md.parse((ROOT / source).read_text(encoding="utf8"))
    for i, token in enumerate(tokens):
        if token.type == "heading_open":
            token.attrSet("id", slugify(re.sub(r"[`*]", "", tokens[i + 1].content)))
        for child in token.children or []:
            if child.type == "link_open":
                child.attrSet("href", link(child.attrGet("href"), source, prefix))
    md.options["highlight"] = lambda code, lang, _: highlight(code, lang)
    body = md.renderer.render(tokens, md.options, {})
    return body.replace("<table>", '<div class="scroll" tabindex="0"><table>').replace(
        "</table>", "</table></div>")


def benchmarks():
    """The benchmark table, taken from the development notes."""
    text = (ROOT / "docs/development.md").read_text(encoding="utf8")
    rows = [[cell.strip() for cell in line.strip("|").split("|")]
            for line in re.search(r"^\| bench .*?\n\n", text, re.M | re.S).group().split("\n")[2:]
            if line]
    assert len(rows) == 12 and sum(float(row[4]) <= 1.02 for row in rows) == 10, "update the copy"
    body = "".join(f"<tr><td>{r[0]}</td><td>{r[1]}</td><td>{r[3]}</td></tr>" for r in rows)
    return ("<table><thead><tr><th>Benchmark</th><th>By hand</th><th>Scorch</th></tr></thead>"
            f"<tbody>{body}</tbody></table>")


def flames():
    """Three frames of a pixel fire, 60 x 8 pixels each, that repeats sideways."""
    rng = random.Random(4)
    colors = ["#f7b733", "#f99a1f", "#f47b20", "#e8501f", "#c9301c"]
    base = [rng.randint(2, 6) for _ in range(60)]
    rects = []
    for frame in range(3):
        for x in range(60):
            height = max(2, min(8, (base[x - 1] + base[x]) // 2 + rng.randint(-1, 2)))
            for y in range(height):
                color = colors[min(4, y * 5 // height)]
                rects.append(f'<rect x="{x}" y="{frame * 8 + 7 - y}" width="1" height="1" fill="{color}"/>')
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 24" width="480" height="192" '
            f'shape-rendering="crispEdges">{"".join(rects)}</svg>')


def structured_data(slug, title, description):
    if slug:
        data = {"@type": "TechArticle", "headline": title, "description": description,
                "url": f"{URL}{slug}/", "isPartOf": {"@type": "WebSite", "name": "Scorch", "url": URL}}
    else:
        data = {"@type": ["SoftwareApplication", "SoftwareSourceCode"], "name": "Scorch",
                "description": description, "url": URL, "image": URL + "assets/social-preview.png",
                "applicationCategory": "DeveloperApplication", "operatingSystem": "Windows",
                "downloadUrl": REPO + "/releases/latest", "codeRepository": REPO, "sameAs": [REPO],
                "programmingLanguage": "Rust", "license": REPO + "/blob/master/LICENSE",
                "isAccessibleForFree": True,
                "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"}}
    return json.dumps({"@context": "https://schema.org", **data}).replace("<", "\\u003c")


def page(slug, title, description, body):
    prefix = "../" if slug else ""
    address = f"{URL}{slug}/" if slug else URL
    title, description = html.escape(title), html.escape(description)
    menu = "".join(
        f'<a href="{prefix}{s}/"{" aria-current=page" if s == slug else ""}>{PAGES[s][1]}</a>' for s in MENU)
    more = "".join(f'<a href="{prefix}{s}/">{p[1]}</a>' for s, p in PAGES.items())
    home = "" if not slug else (
        f'<a href="../"><img src="../assets/wordmark-dark.svg" alt="Scorch home" width="152" height="26"></a>')
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<meta name="description" content="{description}">
<link rel="canonical" href="{address}">
<link rel="icon" type="image/svg+xml" href="{prefix}assets/logo.svg">
<link rel="stylesheet" href="{prefix}style.css">
<meta name="theme-color" content="#17100e">
<meta property="og:type" content="website">
<meta property="og:site_name" content="Scorch">
<meta property="og:title" content="{title}">
<meta property="og:description" content="{description}">
<meta property="og:url" content="{address}">
<meta property="og:image" content="{URL}assets/social-preview.png">
<meta property="og:image:width" content="1280">
<meta property="og:image:height" content="640">
<meta property="og:image:alt" content="Scorch, a small typed language for Minecraft datapacks">
<meta name="twitter:card" content="summary_large_image">
<script type="application/ld+json">{structured_data(slug, html.unescape(title), html.unescape(description))}</script>
</head>
<body{'' if slug else ' class="home"'}>
<header>{home}<nav aria-label="Main">{menu}<a href="{REPO}">GitHub</a></nav></header>
<main{' class="doc-page"' if slug else ''}>
{body}
</main>
<footer><nav aria-label="All pages">{more}<a href="{REPO}">GitHub</a></nav>
<p>MIT license. Scorch is not affiliated with Mojang or Microsoft.</p></footer>
</body>
</html>
"""


def main():
    shutil.rmtree(OUT, ignore_errors=True)
    shutil.copytree(ROOT / "docs/assets", OUT / "assets")
    (OUT / "assets/flames.svg").write_text(flames(), encoding="utf8")
    shutil.copy(ROOT / "site/style.css", OUT)

    home = (ROOT / "site/index.html").read_text(encoding="utf8")
    home = home.replace("<!-- benchmarks -->", benchmarks())
    home = re.sub(
        r'(<pre[^>]*?) data-lang="(\w+)">(.*?)</pre>',
        lambda m: f"{m[1]} tabindex=\"0\"><code>{highlight(html.unescape(m[3]), m[2])}</code></pre>",
        home, flags=re.S)
    (OUT / "index.html").write_text(page("", HOME_TITLE, HOME_DESCRIPTION, home), encoding="utf8")

    # Plain Markdown copies and an index of them, for AI tools that ask for llms.txt.
    llms = [f"# Scorch\n\n> {HOME_DESCRIPTION}\n\nSource and downloads: {REPO}\n\n## Docs\n"]
    for slug, (source, _, title, description) in PAGES.items():
        folder = OUT / slug
        folder.mkdir()
        body = f'<article class="doc">{render_markdown(source, "../")}</article>'
        (folder / "index.html").write_text(page(slug, title, description, body), encoding="utf8")
        shutil.copy(ROOT / source, OUT / f"{slug}.md")
        llms.append(f"- [{title}]({URL}{slug}.md): {description}")
    (OUT / "llms.txt").write_text("\n".join(llms) + "\n", encoding="utf8")

    addresses = [URL] + [f"{URL}{slug}/" for slug in PAGES]
    (OUT / "sitemap.xml").write_text(
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n'
        + "".join(f"<url><loc>{address}</loc></url>\n" for address in addresses) + "</urlset>\n",
        encoding="utf8")
    (OUT / f"{INDEXNOW_KEY}.txt").write_text(INDEXNOW_KEY, encoding="utf8")
    print(f"{len(addresses)} pages in {OUT}")


main()
