import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";

/**
 * Round 6 header layout contract, asserted at the source level (the
 * repo's established pattern for structural UI guarantees — see
 * security-config.test.ts and the telegram i18n invariant tests):
 *
 * - Downloads page: the active view is a two-column grid
 *   (.downloads-layout): the main column holds .header-zone-left
 *   (filter pills), the selection row and the card list; the RIGHT
 *   rail (.controls-rail > .controls-stack) holds the sort select,
 *   the totals, the simultaneous-downloads select and the Cancel all
 *   button as a vertical stack. The rail's column is reserved by the
 *   grid, and the rail is sticky — it cannot be overlapped or moved.
 * - Cancel all is gated by an in-app dialog: the button only opens
 *   the dialog (requestCancelAll); the backend command is invoked
 *   solely from confirmCancelAll.
 * - AppToolbar: the page segments render inside the LEADING zone
 *   (after the title); the center is an empty spacer with no segments.
 */
const downloadsPage = fs.readFileSync(path.resolve(__dirname, "+page.svelte"), "utf8");
const toolbar = fs.readFileSync(
  path.resolve(__dirname, "../../components/shell/AppToolbar.svelte"),
  "utf8",
);
const shellCss = fs.readFileSync(
  path.resolve(__dirname, "../../lib/style/macos-shell.css"),
  "utf8",
);

describe("downloads header rail layout (round 6)", () => {
  const layoutIdx = downloadsPage.indexOf("downloads-layout");
  const mainIdx = downloadsPage.indexOf("downloads-main");
  const railIdx = downloadsPage.indexOf("controls-rail");
  const stackIdx = downloadsPage.indexOf("controls-stack");
  const stack = downloadsPage.slice(stackIdx, downloadsPage.indexOf("cancel-all-dialog", stackIdx));

  it("lays the page out as main column + right rail", () => {
    expect(layoutIdx).toBeGreaterThan(-1);
    expect(mainIdx).toBeGreaterThan(layoutIdx);
    expect(railIdx).toBeGreaterThan(mainIdx);
    expect(stackIdx).toBeGreaterThan(railIdx);
  });

  it("keeps the filter pills in the main column, before the rail", () => {
    const main = downloadsPage.slice(mainIdx, railIdx);
    expect(main).toContain("filter-pills");
    expect(stack).not.toContain("filter-pills");
  });

  it("puts the sort control and simultaneous-downloads select in the rail stack", () => {
    expect(stack).toContain("SortControl");
    expect(stack).toContain("downloads.sort_label");
    expect(stack).toContain("max_concurrent_downloads");
    expect(stack).toContain("downloads.stats_line");
  });

  it("puts the Cancel all button in the rail stack", () => {
    expect(stack).toContain("cancel-all-btn");
    expect(stack).toContain("downloads.cancel_all");
  });

  it("reserves the rail column in a grid and sticks the rail in place", () => {
    expect(downloadsPage).toContain("grid-template-columns: minmax(0, 1fr) 248px");
    const railCss = downloadsPage.slice(downloadsPage.indexOf(".controls-rail {"));
    expect(railCss.slice(0, 200)).toContain("position: sticky");
    const stackCss = downloadsPage.slice(downloadsPage.indexOf(".controls-stack {"));
    expect(stackCss.slice(0, 200)).toContain("flex-direction: column");
  });

  it("no longer uses the round-5 right header zone or the round-4 container", () => {
    expect(downloadsPage).not.toContain("header-zone-right");
    expect(downloadsPage).not.toContain('class="header-controls"');
    expect(downloadsPage).not.toContain(".header-controls {");
  });
});

describe("cancel all confirm gate (round 6)", () => {
  it("the rail button only opens the dialog", () => {
    expect(downloadsPage).toContain("onclick={requestCancelAll}");
    expect(downloadsPage).not.toContain("onclick={cancelAllDownloads}");
  });

  it("the backend command is invoked only from the dialog's confirm", () => {
    const confirmFn = downloadsPage.slice(
      downloadsPage.indexOf("async function confirmCancelAll"),
      downloadsPage.indexOf("async function undoCancel"),
    );
    expect(confirmFn).toContain('"cancel_all_downloads"');
    // Exactly one call site for the command in the whole page.
    expect(downloadsPage.split('"cancel_all_downloads"').length - 1).toBe(1);
  });

  it("the dialog renders only while open and names the counts", () => {
    expect(downloadsPage).toContain("cancelAllConfirmOpen && cancelAllKey");
    expect(downloadsPage).toContain("downloads.cancel_all_do");
    expect(downloadsPage).toContain("downloads.cancel_all_keep");
  });

  it("offers Undo with the cancelled ids after a cancel", () => {
    // Round 8: the undo snapshot/invoke moved to the shared
    // cancel-undo store so Telegram cancels offer the same bar.
    const cancelUndo = fs.readFileSync(
      path.resolve(__dirname, "../../lib/stores/cancel-undo.svelte.ts"),
      "utf8",
    );
    expect(cancelUndo).toContain("undo_cancel_downloads");
    expect(downloadsPage).toContain("performUndoCancel");
    expect(downloadsPage).toContain("showUndoBar");
    // Round 8: the bar itself is the shared UndoCancelBar component,
    // fed by undo-cancel-store so every cancel surface shows it.
    expect(downloadsPage).toContain("UndoCancelBar");
    const undoBar = fs.readFileSync(
      path.resolve(__dirname, "../../components/downloads/UndoCancelBar.svelte"),
      "utf8",
    );
    expect(undoBar).toContain("downloads.undo");
    expect(undoBar).toContain("getUndoBar");
  });
});

describe("AppToolbar segments in the leading zone (round 5, unchanged)", () => {
  const leadingIdx = toolbar.indexOf("mac-titlebar-leading");
  const segmentsIdx = toolbar.indexOf("toolbar.segments");
  const centerIdx = toolbar.indexOf("mac-titlebar-center");
  const actionsIdx = toolbar.indexOf("mac-titlebar-actions");

  it("renders the segments after the leading zone opens, before the center", () => {
    expect(leadingIdx).toBeGreaterThan(-1);
    expect(segmentsIdx).toBeGreaterThan(leadingIdx);
    expect(centerIdx).toBeGreaterThan(segmentsIdx);
  });

  it("keeps the center as an empty spacer (no segments inside)", () => {
    const center = toolbar.slice(centerIdx, actionsIdx);
    expect(center).not.toContain("segmented");
    expect(center).toContain("data-tauri-drag-region");
  });

  it("gives the segments a fixed, non-shrinking slot in the shell CSS", () => {
    expect(shellCss).toContain(".mac-titlebar-segments");
    const slot = shellCss.slice(shellCss.indexOf(".mac-titlebar-segments {"));
    expect(slot.slice(0, 300)).toContain("flex: 0 0 auto");
  });
});
