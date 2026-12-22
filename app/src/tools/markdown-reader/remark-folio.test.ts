import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";

import { remarkFolio } from "./remark-folio";

function render(markdown: string): string {
  const html = renderToStaticMarkup(
    createElement(ReactMarkdown, { remarkPlugins: [remarkGfm, remarkFolio], children: markdown }),
  );
  // React's server renderer adds preload hints for images; the app never uses it.
  return html.replace(/<link rel="preload"[^>]*>/g, "");
}

describe("wikilinks and embeds", () => {
  test("a link shows its alias, its target or its heading", () => {
    expect(render("[[note|alias]]")).toBe('<p><a data-wiki="note">alias</a></p>');
    expect(render("[[sub/note]]")).toBe('<p><a data-wiki="sub/note">sub/note</a></p>');
    expect(render("[[note#Part]]")).toBe('<p><a data-wiki="note#Part">note › Part</a></p>');
    expect(render("| a |\n| - |\n| [[n\\|b]] |")).toContain('<a data-wiki="n">b</a>');
  });

  test("a figure takes the caption on the next line", () => {
    expect(render("![[assets/x/fig-1.png]]\n*Figure 1: a \\* b.*")).toBe(
      '<figure><img src="assets/x/fig-1.png" alt=""/><figcaption>Figure 1: a * b.</figcaption></figure>',
    );
    expect(render("![[a.png|300]]")).toBe('<figure><img src="a.png" alt="" width="300"/></figure>');
    expect(render("text ![[a.png|Alt]] text")).toBe('<p>text <img src="a.png" alt="Alt"/> text</p>');
    expect(render("![[other note]]")).toContain('<a data-wiki="other note">');
  });

  test("code and escaped brackets are untouched", () => {
    expect(render("`[[a]]`")).toBe("<p><code>[[a]]</code></p>");
    expect(render("```text\n![[a.png]] <sub>x</sub>\n> [!note]\n```")).toBe(
      '<pre><code class="language-text">![[a.png]] &lt;sub&gt;x&lt;/sub&gt;\n&gt; [!note]\n</code></pre>',
    );
    expect(render("see \\[\\[1\\]\\] and \\[[2]\\]")).toBe("<p>see [[1]] and [[2]]</p>");
  });

  test("incomplete ones are text, and links still work", () => {
    for (const raw of ["[[a", "[[]]", "[[a\nb]]", "![[", "[[a]"]) expect(render(raw)).not.toContain("<a");
    expect(render("[a](b.md) ![c](d.png) e[^1]\n\n[^1]: f")).toContain('<a href="b.md">a</a> <img src="d.png" alt="c"/>');
  });
});

describe("callouts", () => {
  test("the first line is the title, the rest is the body", () => {
    expect(render("> [!abstract] Abstract\n> H<sub>2</sub>O *x*\n>\n> second")).toBe(
      '<aside data-callout="abstract">\n<p data-callout-title="">Abstract</p>\n<p>H<sub>2</sub>O <em>x</em></p>\n<p>second</p>\n</aside>',
    );
  });

  test("a missing title comes from the type, and a sign makes it fold", () => {
    expect(render("> [!NOTE]\n> x")).toContain('<p data-callout-title="">Nota</p>');
    expect(render("> [!custom]")).toContain(">Custom</p>");
    expect(render("> [!tip]- T\n> x")).toContain('<details data-callout="tip">');
    expect(render("> [!tip]+ T\n> x")).toContain('<details data-callout="tip" open="">');
  });

  test("quotes and escaped markers stay quotes", () => {
    expect(render("> hi")).toBe("<blockquote>\n<p>hi</p>\n</blockquote>");
    expect(render("> \\[!note] hi")).toContain("<blockquote>");
  });
});

describe("html", () => {
  test("sub and sup work in every inline place", () => {
    expect(render("10<sup>-6</sup> *E*<sub>*a*</sub>")).toBe("<p>10<sup>-6</sup> <em>E</em><sub><em>a</em></sub></p>");
    expect(render("x<sup>a<sub>b</sub></sup>")).toBe("<p>x<sup>a<sub>b</sub></sup></p>");
    expect(render("## H<sub>2</sub>O")).toBe('<h2 id="s-h2o">H<sub>2</sub>O</h2>');
    expect(render("| CO<sub>2</sub> |\n| - |\n| **x<sup>2</sup>** |")).toContain("<strong>x<sup>2</sup></strong>");
    expect(render("![[a.png]]\n*CO<sub>2</sub>*")).toContain("<figcaption>CO<sub>2</sub></figcaption>");
  });

  test("unpaired, crossed or decorated tags are text", () => {
    expect(render("a<sub>b")).toBe("<p>a&lt;sub&gt;b</p>");
    expect(render("a</sub>b")).toBe("<p>a&lt;/sub&gt;b</p>");
    expect(render("<sub>a<sup>b</sub>c</sup>")).toBe("<p>&lt;sub&gt;a<sup>b&lt;/sub&gt;c</sup></p>");
    expect(render('a<sub class="x">b</sub>')).toBe("<p>a&lt;sub class=&quot;x&quot;&gt;b&lt;/sub&gt;</p>");
  });

  test("Folio's aligned paragraph", () => {
    expect(
      render('<p align="center"><strong><em>A &amp; B</em></strong><br>&lt;x&gt; H<sub>2</sub> <code>*c*</code></p>'),
    ).toBe(
      '<p data-align="center"><strong><em>A &amp; B</em></strong><br/>\n&lt;x&gt; H<sub>2</sub> <code>*c*</code></p>',
    );
    expect(render('<p align="right">x</p>')).toBe('<p data-align="right">x</p>');
    expect(render('<p align="center">&amp;lt;</p>')).toBe('<p data-align="center">&amp;lt;</p>');
  });

  test("any other html is text", () => {
    for (const html of [
      "<script>alert(1)</script>",
      '<img src=x onerror="alert(1)">',
      '<p align="center" onclick="x">a</p>',
      '<p align="center"><a href="javascript:x">a</a></p>',
      '<p align="center"><strong>a</p>',
      '<p align="center">a</p><script>x</script>',
      "<iframe src='https://a.b'></iframe>",
      "<svg onload=alert(1)>",
      "<!-- comment -->",
      "a <b onclick=x>b</b>",
    ]) {
      const output = render(html);
      expect(output.replace(/<\/?p( data-html="")?>/g, "")).not.toContain("<");
    }
  });
});

describe("headings", () => {
  test("ids are prefixed and unique", () => {
    const html = render("# App\n\n## Método\n\n## Método\n\n## 数学");
    for (const id of ["s-app", "s-metodo", "s-metodo-2", "s-数学"]) expect(html).toContain(`id="${id}"`);
  });
});

describe("fixtures", () => {
  const dir = path.resolve(import.meta.dir, "../../../../fixtures");
  const files = readdirSync(dir).filter((name) => name.endsWith(".expected.md"));

  test("are found", () => expect(files.length).toBeGreaterThan(0));

  for (const name of files) {
    test(name, () => {
      const markdown = readFileSync(path.join(dir, name), "utf8").replace(/^---\n[\s\S]*?\n---\n/, "");
      const html = render(markdown);
      const prose = html.replace(/<pre>[\s\S]*?<\/pre>/g, "");
      expect(prose).not.toMatch(/\[\[|\]\]|\[!|\[\^|&lt;\/?(su[bp]|p)/);
      expect(html).toContain('<aside data-callout="abstract">');
      expect(html.match(/<figcaption>/g)?.length ?? 0).toBe(markdown.match(/^!\[\[/gm)?.length ?? 0);
      expect(html.match(/<table>/g)?.length ?? 0).toBe(markdown.match(/^\| -/gm)?.length ?? 0);
      expect(html.match(/<sub>/g)?.length ?? 0).toBe(markdown.match(/<sub>/g)?.length ?? 0);
    });
  }
});
