import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";

/**
 * Round 5 header layout contract, asserted at the source level (the
 * repo's established pattern for structural UI guarantees — see
 * security-config.test.ts and the telegram i18n invariant tests):
 *
 * - Downloads page: .header-zone-left (filter pills) comes before
 *   .header-zone-right, and the sort select, the simultaneous-downloads
 *   select and the Cancel all button live inside the RIGHT zone.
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

describe("downloads header two-zone layout (round 5)", () => {
  const leftIdx = downloadsPage.indexOf("header-zone-left");
  const rightIdx = downloadsPage.indexOf("header-zone-right");
  // The header block ends where the selection row begins.
  const headerEnd = downloadsPage.indexOf("selection-row", rightIdx);
  const rightZone = downloadsPage.slice(rightIdx, headerEnd);
  const leftZone = downloadsPage.slice(leftIdx, rightIdx);

  it("renders the left zone before the right zone", () => {
    expect(leftIdx).toBeGreaterThan(-1);
    expect(rightIdx).toBeGreaterThan(leftIdx);
  });

  it("keeps the filter pills in the left zone only", () => {
    expect(leftZone).toContain("filter-pills");
    expect(rightZone).not.toContain("filter-pills");
  });

  it("puts the sort and simultaneous-downloads selects in the right zone", () => {
    expect(rightZone).toContain("downloads.sort_label");
    expect(rightZone).toContain("max_concurrent_downloads");
    expect(rightZone).toContain("downloads.stats_line");
  });

  it("puts the Cancel all button in the right zone", () => {
    expect(rightZone).toContain("cancel-all-btn");
    expect(rightZone).toContain("downloads.cancel_all");
    expect(rightZone).toContain("cancelAllDownloads");
  });

  it("no longer uses the round-4 .header-controls container", () => {
    expect(downloadsPage).not.toContain('class="header-controls"');
    expect(downloadsPage).not.toContain(".header-controls {");
  });
});

describe("AppToolbar segments in the leading zone (round 5)", () => {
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
