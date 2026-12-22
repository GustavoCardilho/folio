import { describe, expect, test } from "bun:test";

import {
  toolView,
  transitionConsumeToolFiles,
  transitionNavigate,
  transitionOpenTool,
} from "./navigation";

describe("navigation tool file handoff", () => {
  test("openTool navigates to the tool and stores non-empty files", () => {
    const opened = transitionOpenTool("protect-pdf", ["/docs/merged.pdf", ""], 1);
    expect(opened).toEqual({
      view: toolView("protect-pdf"),
      pendingFiles: {
        toolId: "protect-pdf",
        files: ["/docs/merged.pdf"],
        seq: 1,
      },
    });
  });

  test("openTool without files navigates and clears previous pending files", () => {
    transitionOpenTool("protect-pdf", ["/a.pdf"], 1);
    const openedEmpty = transitionOpenTool("split-pdf", undefined, 2);
    expect(openedEmpty).toEqual({
      view: toolView("split-pdf"),
      pendingFiles: null,
    });
  });

  test("consumeToolFiles returns files once for the matching tool and ignores other tools", () => {
    const opened = transitionOpenTool("protect-pdf", ["/docs/a.pdf"], 1);

    const wrongTool = transitionConsumeToolFiles(opened, "split-pdf");
    expect(wrongTool.files).toBeNull();
    expect(wrongTool.next).toBe(opened);

    const consumed = transitionConsumeToolFiles(opened, "protect-pdf");
    expect(consumed.files).toEqual(["/docs/a.pdf"]);
    expect(consumed.next.pendingFiles).toBeNull();

    const second = transitionConsumeToolFiles(consumed.next, "protect-pdf");
    expect(second.files).toBeNull();
  });

  test("navigating away clears unconsumed pending files", () => {
    const opened = transitionOpenTool("protect-pdf", ["/docs/a.pdf"], 1);
    expect(transitionNavigate(opened, toolView("protect-pdf")).pendingFiles).not.toBeNull();
    expect(transitionNavigate(opened, "home").pendingFiles).toBeNull();
  });
});
