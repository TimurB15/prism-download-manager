import { describe, expect, it } from "vitest";
import { checkMirrors, hostOf, mirrorSources } from "./mirrors";

const MAIN = "https://releases.example.org/24.04/file.iso";

describe("checkMirrors", () => {
  it("keeps one link per server and says why the others are skipped", () => {
    const list = checkMirrors(
      MAIN,
      [
        "https://m1.example.net/ubuntu/file.iso",
        "https://releases.example.org/24.04/file.iso", // the main link again
        "https://RELEASES.example.org/mirror/file.iso", // main's server, other path
        "https://m2.example.com/file.iso",
        "https://m1.example.net/ubuntu/file.iso/", // same link as line 1
        "https://m1.example.net/other/file.iso", // line 1's server
        "ftp://old.example.org/file.iso",
      ].join("\n"),
    );
    expect(list.map((m) => m.kind)).toEqual(["source", "sameLink", "sameServer", "source", "sameLink", "sameServer", "invalid"]);
    expect(list[1]).toMatchObject({ of: "main" });
    expect(list[2]).toMatchObject({ of: "main", host: "releases.example.org" });
    expect(list[5]).toMatchObject({ of: "https://m1.example.net/ubuntu/file.iso" });
    expect(mirrorSources(list)).toEqual(["https://m1.example.net/ubuntu/file.iso", "https://m2.example.com/file.iso"]);
  });

  it("skips the servers a download already uses", () => {
    const list = checkMirrors(MAIN, "https://m1.example.net/f.iso\nhttps://m1.example.net/again.iso\nhttps://new.example.com/f.iso", ["https://m1.example.net/f.iso"]);
    expect(list.map((m) => m.kind)).toEqual(["sameLink", "sameServer", "source"]);
  });

  it("accepts commas and ignores blank lines", () => {
    expect(mirrorSources(checkMirrors(MAIN, " , https://a.org/f ,\n\n https://b.org/f "))).toEqual(["https://a.org/f", "https://b.org/f"]);
  });

  it("reads the host of http(s) links only", () => {
    expect(hostOf("https://A.org:8443/x")).toBe("a.org");
    expect(hostOf("ftp://a.org/x")).toBeNull();
    expect(hostOf("not a link")).toBeNull();
  });
});
