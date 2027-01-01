/** Plays the short WAV previews the backend returns, without media codecs. */

export interface Pcm {
  sampleRate: number;
  channels: Float32Array<ArrayBuffer>[];
}

export function parseWav(buffer: ArrayBuffer): Pcm {
  const view = new DataView(buffer);
  const tag = (at: number) => String.fromCharCode(...new Uint8Array(buffer, at, 4));
  if (buffer.byteLength < 12 || tag(0) !== "RIFF" || tag(8) !== "WAVE") {
    throw new Error("Not a WAV file");
  }
  let count = 2;
  let sampleRate = 44100;
  for (let at = 12; at + 8 <= buffer.byteLength; ) {
    const size = view.getUint32(at + 4, true);
    if (tag(at) === "fmt ") {
      count = view.getUint16(at + 10, true);
      sampleRate = view.getUint32(at + 12, true);
      if (view.getUint16(at + 22, true) !== 16) throw new Error("Only 16-bit WAV is supported");
    } else if (tag(at) === "data") {
      const start = at + 8;
      const frames = Math.floor(Math.min(size, buffer.byteLength - start) / (2 * count));
      const channels = Array.from({ length: count }, () => new Float32Array(frames));
      for (let i = 0; i < frames; i++) {
        for (let c = 0; c < count; c++) {
          channels[c][i] = view.getInt16(start + (i * count + c) * 2, true) / 32768;
        }
      }
      return { sampleRate, channels };
    }
    at += 8 + size + (size % 2);
  }
  throw new Error("The WAV file has no audio");
}

let context: AudioContext | null = null;
let playing: AudioBufferSourceNode | null = null;

export function stop() {
  playing?.stop();
  playing = null;
}

/** Call from a click handler: the audio context must start on a user gesture. */
export async function play(wav: Promise<ArrayBuffer>) {
  context ??= new AudioContext();
  void context.resume();
  const pcm = parseWav(await wav);
  stop();
  if (!pcm.channels[0]?.length) return;
  const audio = context.createBuffer(pcm.channels.length, pcm.channels[0].length, pcm.sampleRate);
  pcm.channels.forEach((data, i) => audio.copyToChannel(data, i));
  playing = context.createBufferSource();
  playing.buffer = audio;
  playing.connect(context.destination);
  playing.start();
}
