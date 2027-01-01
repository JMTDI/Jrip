import { describe, expect, it } from "vitest";
import { parseWav } from "./audio";
import {
  bookTitle,
  duration,
  parseTime,
  setAlbumArtist,
  showArtists,
  swapArtistTitle,
  toNumber,
} from "./format";
import type { AlbumMetadata, TrackMeta } from "./types";

const track = (number: number, artist: string, title: string): TrackMeta => ({
  number,
  artist,
  title,
  isrc: "",
  musicbrainzRecording: "",
});

const album = (albumArtist: string, tracks: TrackMeta[]) =>
  ({ albumArtist, compilation: false, tracks }) as AlbumMetadata;

describe("times", () => {
  it("formats and parses durations", () => {
    expect(duration(65.4)).toBe("1:05");
    expect(duration(3723)).toBe("1:02:03");
    expect(parseTime("1:02:03")).toBe(3723);
    expect(parseTime("90")).toBe(90);
    expect(parseTime("1:x")).toBeNull();
    expect(parseTime("1:2:3:4")).toBeNull();
    expect(toNumber("0")).toBeNull();
    expect(toNumber("1999")).toBe(1999);
  });
});

describe("track artists", () => {
  it("moves tracks with the album artist but keeps guest artists", () => {
    const changed = setAlbumArtist(album("Band", [track(1, "Band", "a"), track(2, "Band feat. X", "b")]), "The Band");
    expect(changed.tracks.map((t) => t.artist)).toEqual(["The Band", "Band feat. X"]);
    expect(showArtists(changed)).toBe(true);
    expect(showArtists(album("A", [track(1, "A", "x")]))).toBe(false);
  });

  it("swaps artist and title", () => {
    expect(swapArtistTitle(album("V", [track(1, "Song", "Singer")])).tracks[0]).toMatchObject({
      artist: "Singer",
      title: "Song",
    });
  });
});

describe("book titles", () => {
  it("drops disc numbers", () => {
    expect(bookTitle("Treasure Island (Disc 2)")).toBe("Treasure Island");
    expect(bookTitle("Dune, CD 1 of 9")).toBe("Dune");
    expect(bookTitle("Discworld")).toBe("Discworld");
    expect(bookTitle("Disc 1")).toBe("Disc 1");
  });
});

describe("WAV previews", () => {
  it("reads 16-bit stereo samples", () => {
    const bytes = new DataView(new ArrayBuffer(52));
    const tag = (at: number, text: string) => [...text].forEach((c, i) => bytes.setUint8(at + i, c.charCodeAt(0)));
    tag(0, "RIFF");
    tag(8, "WAVE");
    tag(12, "fmt ");
    bytes.setUint32(16, 16, true);
    bytes.setUint16(20, 1, true);
    bytes.setUint16(22, 2, true);
    bytes.setUint32(24, 44100, true);
    bytes.setUint16(34, 16, true);
    tag(36, "data");
    bytes.setUint32(40, 8, true);
    [16384, -16384, 0, 32767].forEach((v, i) => bytes.setInt16(44 + i * 2, v, true));
    const pcm = parseWav(bytes.buffer);
    expect(pcm.sampleRate).toBe(44100);
    expect([...pcm.channels[0]]).toEqual([0.5, 0]);
    expect(pcm.channels[1][0]).toBe(-0.5);
  });

  it("rejects other data", () => {
    expect(() => parseWav(new ArrayBuffer(4))).toThrow();
  });
});
