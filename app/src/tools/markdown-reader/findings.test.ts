import { describe, expect, test } from "bun:test";

import { classifyLink } from "./links";
import { render } from "./test-render";

describe("footnotes never lose text", () => {
  test("definitions without a mark appear at the end, labelled", () => {
    const html = render("Texto[^1].\n\n[^1]: Usada.\n[^2]: Sem marca *aqui*.\n[^dois]: Outra.");
    expect(html).toContain("Notas de rodapé sem marca no texto");
    expect(html).toContain("<strong>2</strong> Sem marca <em>aqui</em>.");
    expect(html).toContain("<strong>dois</strong> Outra.");
    expect(html.match(/Usada/g)).toHaveLength(1);
    expect(html.indexOf("Usada")).toBeLessThan(html.indexOf("sem marca"));
    expect(render("Texto[^1].\n\n[^1]: Usada.")).not.toContain("sem marca");
  });

  test("a repeated label keeps every definition", () => {
    const html = render("A[^1] B[^1]\n\n[^1]: Primeira.\n[^1]: Segunda.");
    expect(html).toContain("Primeira.");
    expect(html).toContain("<strong>1</strong> Segunda.");
  });

  test("marks inside unmarked notes count, even in a circle", () => {
    const chain = render("x\n\n[^a]: Um[^b].\n[^b]: Dois.");
    expect(chain.match(/Dois\./g)).toHaveLength(1);
    const circle = render("x\n\n[^a]: Um[^b].\n[^b]: Dois[^a].");
    expect(circle).toContain("Um");
    expect(circle).toContain("Dois");
  });

  test("a mark in an aligned paragraph is a real reference", () => {
    const html = render('<p align="center"><strong>Título[^1]</strong> e [^9] <code>[^1]</code></p>\n\n[^1]: Rodapé.');
    expect(html).toContain('href="#nota-fn-1"');
    expect(html).toContain("e [^9] <code>[^1]</code>");
    expect(html).toContain("Rodapé.");
    expect(html).not.toContain("sem marca");
  });
});

test("other text that Markdown would drop stays", () => {
  expect(render("[1]: Smith\n\ntexto")).toContain("[1]: Smith");
  expect(render("[a]\n\n[a]: b.md")).not.toContain("[a]:");
  expect(render("| a |\n| - |\n| b | c |")).toContain("<td>c</td>");
});

test("a single tilde is not a strikethrough", () => {
  expect(render("5~10 and 20~30")).toBe("<p>5~10 and 20~30</p>");
  expect(render("~~fora~~")).toBe("<p><del>fora</del></p>");
});

test("a footnote link leads to the id it was written with", () => {
  const html = render("x[^ação]\n\n[^ação]: y");
  const href = /href="(#nota-fn-[^"]+)"/.exec(html)![1];
  const target = classifyLink(href);
  if (target.kind !== "anchor") throw new Error("not an anchor");
  expect([target.raw, target.id].some((id) => html.includes(`<li id="${id}"`))).toBe(true);
});
