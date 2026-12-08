import { describe, expect, it } from "vitest";
import {
  classifyTelegramMedia,
  telegramMediaMatchesFilter,
  sortTelegramMedia,
  type TelegramMediaSort,
} from "./telegram-bridge";

describe("classifyTelegramMedia (ITEM 11)", () => {
  it("classifies documents by MIME type first", () => {
    expect(classifyTelegramMedia({ media_type: "document", file_name: "x.bin", mime_type: "image/png" })).toBe("photo");
    expect(classifyTelegramMedia({ media_type: "document", file_name: "x.bin", mime_type: "video/mp4" })).toBe("video");
    expect(classifyTelegramMedia({ media_type: "document", file_name: "x.bin", mimeType: "audio/mpeg" })).toBe("audio");
    // MIME wins over a misleading extension
    expect(classifyTelegramMedia({ media_type: "document", file_name: "clip.mp4", mime_type: "image/jpeg" })).toBe("photo");
  });

  it("falls back to filename extension when MIME is missing", () => {
    for (const name of ["a.jpg", "a.JPEG", "a.png", "a.gif", "a.webp", "a.bmp"]) {
      expect(classifyTelegramMedia({ media_type: "document", file_name: name }), name).toBe("photo");
    }
    for (const name of ["a.mp4", "a.mkv", "a.mov", "a.webm", "a.avi"]) {
      expect(classifyTelegramMedia({ media_type: "document", file_name: name }), name).toBe("video");
    }
    expect(classifyTelegramMedia({ media_type: "document", file_name: "notes.pdf" })).toBe("document");
    expect(classifyTelegramMedia({ media_type: "document", file_name: "archive.zip" })).toBe("document");
    expect(classifyTelegramMedia({ media_type: "document", file_name: "noext" })).toBe("document");
  });

  it("keeps native media types in their own class", () => {
    expect(classifyTelegramMedia({ media_type: "photo", file_name: "photo_1.jpg" })).toBe("photo");
    expect(classifyTelegramMedia({ media_type: "video", file_name: "v.mp4" })).toBe("video");
    expect(classifyTelegramMedia({ media_type: "audio", file_name: "s.mp3" })).toBe("audio");
  });
});

describe("telegramMediaMatchesFilter (ITEM 11)", () => {
  const docVideo = { media_type: "document", file_name: "lesson.mkv" };
  const docPhoto = { media_type: "document", file_name: "scan.png", mime_type: "image/png" };
  const docPdf = { media_type: "document", file_name: "book.pdf" };

  it("puts document-media into the Photos/Videos tabs", () => {
    expect(telegramMediaMatchesFilter(docVideo, "video")).toBe(true);
    expect(telegramMediaMatchesFilter(docVideo, "photo")).toBe(false);
    expect(telegramMediaMatchesFilter(docPhoto, "photo")).toBe(true);
    expect(telegramMediaMatchesFilter(docPhoto, "video")).toBe(false);
    expect(telegramMediaMatchesFilter(docPdf, "photo")).toBe(false);
    expect(telegramMediaMatchesFilter(docPdf, "video")).toBe(false);
  });

  it("Files (document) tab keeps showing everything as before", () => {
    expect(telegramMediaMatchesFilter(docVideo, "document")).toBe(true);
    expect(telegramMediaMatchesFilter(docPhoto, "document")).toBe(true);
    expect(telegramMediaMatchesFilter(docPdf, "document")).toBe(true);
    expect(telegramMediaMatchesFilter({ media_type: "photo", file_name: "p.jpg" }, "document")).toBe(false);
  });

  it("all tab matches everything; native types are not re-classified", () => {
    expect(telegramMediaMatchesFilter(docPdf, "all")).toBe(true);
    expect(telegramMediaMatchesFilter({ media_type: "video", file_name: "v.mp4" }, "video")).toBe(true);
    expect(telegramMediaMatchesFilter({ media_type: "video", file_name: "v.mp4" }, "photo")).toBe(false);
  });
});

describe("sortTelegramMedia (ITEM 6)", () => {
  const items = [
    { file_name: "b.mp4", file_size: 300, date: 100 },
    { file_name: "a.mp4", file_size: 100, date: 300 },
    { file_name: "c.mp4", file_size: 200, date: 200 },
  ];
  const names = (sort: TelegramMediaSort) => sortTelegramMedia(items, sort).map((i) => i.file_name);

  it("sorts newest / oldest / name / size", () => {
    expect(names("newest")).toEqual(["a.mp4", "c.mp4", "b.mp4"]);
    expect(names("oldest")).toEqual(["b.mp4", "c.mp4", "a.mp4"]);
    expect(names("name")).toEqual(["a.mp4", "b.mp4", "c.mp4"]);
    expect(names("size")).toEqual(["b.mp4", "c.mp4", "a.mp4"]);
  });

  it("does not mutate the input array", () => {
    const copy = [...items];
    sortTelegramMedia(items, "name");
    expect(items).toEqual(copy);
  });
});
