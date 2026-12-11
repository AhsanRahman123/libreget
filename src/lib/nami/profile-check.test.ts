import { describe, expect, it } from "vitest";
import type { ProfileCheck } from "$lib/api/nami";
import {
  profileCheckCheckedAt,
  profileCheckPlatformLabel,
  profileCheckRows,
  profileCheckSourceKey,
} from "./profile-check";

function check(over: Partial<ProfileCheck> = {}): ProfileCheck {
  return {
    username: "t1sfye",
    platform: "tiktok",
    profile_url: "https://www.tiktok.com/@t1sfye",
    total_posts: 56,
    photo_posts: 10,
    photo_files: 25,
    video_posts: 46,
    video_files: 46,
    other_files: null,
    already_on_disk: 56,
    new_posts: 0,
    verified: true,
    source: "enumeration",
    checked_at: 1765500000,
    message: "",
    ...over,
  };
}

describe("profileCheckRows", () => {
  it("shows total, photo/video split, already-on-disk vs new", () => {
    expect(profileCheckRows(check())).toEqual([
      { id: "total_posts", labelKey: "nami.check_total_posts", value: 56 },
      { id: "photo_posts", labelKey: "nami.check_photo_posts", value: 10 },
      { id: "photo_files", labelKey: "nami.check_photo_files", value: 25 },
      { id: "video_posts", labelKey: "nami.check_video_posts", value: 46 },
      { id: "video_files", labelKey: "nami.check_video_files", value: 46 },
      { id: "already_on_disk", labelKey: "nami.check_already_on_disk", value: 56 },
      { id: "new_posts", labelKey: "nami.check_new_posts", value: 0 },
    ]);
  });

  it("profile-stats: split rows stay and read not-known (null), never 0", () => {
    const rows = profileCheckRows(
      check({
        source: "profile-stats",
        photo_posts: null,
        photo_files: null,
        video_posts: null,
        video_files: null,
        already_on_disk: null,
        new_posts: null,
      }),
    );
    expect(rows.find((r) => r.id === "total_posts")?.value).toBe(56);
    expect(rows.find((r) => r.id === "photo_posts")?.value).toBeNull();
    expect(rows.find((r) => r.id === "video_files")?.value).toBeNull();
    expect(rows.find((r) => r.id === "new_posts")?.value).toBeNull();
  });

  it("other_files row only when the backend reports it", () => {
    expect(profileCheckRows(check()).some((r) => r.id === "other_files")).toBe(false);
    const rows = profileCheckRows(check({ other_files: 3 }));
    expect(rows.find((r) => r.id === "other_files")?.value).toBe(3);
  });
});

describe("profileCheckSourceKey (plain words, never dressed as verified)", () => {
  it("maps each source to its own label", () => {
    expect(profileCheckSourceKey("enumeration")).toBe("nami.check_source_enumeration");
    expect(profileCheckSourceKey("profile-stats")).toBe("nami.check_source_profile_stats");
    expect(profileCheckSourceKey("partial")).toBe("nami.check_source_partial");
  });
});

describe("profileCheckCheckedAt / platform label", () => {
  it("unix seconds become a Date; junk becomes null", () => {
    expect(profileCheckCheckedAt(check())?.getTime()).toBe(1765500000 * 1000);
    expect(profileCheckCheckedAt(check({ checked_at: 0 }))).toBeNull();
  });

  it("platform names read properly", () => {
    expect(profileCheckPlatformLabel("tiktok")).toBe("TikTok");
    expect(profileCheckPlatformLabel("instagram")).toBe("Instagram");
    expect(profileCheckPlatformLabel("x")).toBe("X");
    expect(profileCheckPlatformLabel("")).toBe("");
  });
});
