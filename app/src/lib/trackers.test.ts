import { describe, expect, it } from "vitest";
import { dedupeTrackers, trackerKey } from "./trackers";

describe("dedupeTrackers", () => {
  it("keeps the first copy of an exact duplicate", () => {
    const r = dedupeTrackers(["udp://a.org:1337/announce", "udp://b.org:80/announce", "udp://a.org:1337/announce"]);
    expect(r.list).toEqual(["udp://a.org:1337/announce", "udp://b.org:80/announce"]);
    expect(r.duplicates).toEqual(["udp://a.org:1337/announce"]);
  });

  it("treats case, a trailing slash and default http(s) ports as the same tracker", () => {
    const r = dedupeTrackers([
      "http://Tracker.Example.org/announce",
      "http://tracker.example.org:80/announce/",
      "https://t.example.org:443/announce",
      "https://t.example.org/announce",
    ]);
    expect(r.list).toEqual(["http://Tracker.Example.org/announce", "https://t.example.org:443/announce"]);
    expect(r.duplicates).toHaveLength(2);
  });

  it("keeps the same host on another protocol or port", () => {
    const r = dedupeTrackers(["udp://a.org:1337/announce", "http://a.org:1337/announce", "udp://a.org:6969/announce"]);
    expect(r.list).toHaveLength(3);
    expect(r.duplicates).toEqual([]);
  });

  it("drops blanks and compares text that isn't a URL as typed", () => {
    expect(dedupeTrackers(["  ", "not a url", "NOT A URL"]).list).toEqual(["not a url"]);
    expect(trackerKey(" udp://a.org:1/announce ")).toBe("udp://a.org:1/announce");
  });
});
