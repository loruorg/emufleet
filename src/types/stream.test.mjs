import assert from "node:assert/strict";
import test from "node:test";

import { FRAME_HEADER_LEN, parseFrame } from "./stream.ts";

/** A frame message as `src-tauri/src/stream/wire.rs` writes it. */
function message({ kind, width, height, body = [] }) {
  const buffer = new ArrayBuffer(FRAME_HEADER_LEN + body.length);
  const view = new DataView(buffer);
  view.setUint8(0, 1);
  view.setUint8(1, kind);
  view.setUint8(2, 1);
  const u32 = [7, 3, width, height, 1080, 2400, 123456, 210, 4];
  u32.forEach((value, index) => {
    view.setUint32(4 + index * 4, value, true);
  });
  view.setFloat32(40, 1.5, true);
  view.setFloat32(44, 2, true);
  new Uint8Array(buffer, FRAME_HEADER_LEN).set(body);
  return buffer;
}

test("a PNG frame reads back every header field and its bytes", () => {
  const frame = parseFrame(
    message({ kind: 1, width: 1080, height: 2400, body: [9, 8, 7] }),
  );
  assert.equal(frame.pixels, "png");
  assert.equal(frame.streamId, 7);
  assert.equal(frame.seq, 3);
  assert.equal(frame.sourceWidth, 1080);
  assert.equal(frame.sourceHeight, 2400);
  assert.equal(frame.byteLen, 123456);
  assert.equal(frame.captureMs, 210);
  assert.equal(frame.waitMs, 4);
  assert.equal(frame.effectiveFps, 1.5);
  assert.equal(frame.requestedFps, 2);
  assert.equal(frame.backedOff, true);
  assert.deepEqual([...frame.body], [9, 8, 7]);
});

test("an RGBA frame must carry exactly its pixels", () => {
  const good = parseFrame(
    message({ kind: 2, width: 2, height: 1, body: new Array(8).fill(1) }),
  );
  assert.equal(good.pixels, "rgba");
  assert.equal(good.body.byteLength, 8);
  const short = parseFrame(
    message({ kind: 2, width: 2, height: 1, body: [1, 2, 3] }),
  );
  assert.equal(short, null);
});

test("an unchanged frame is the header alone", () => {
  const frame = parseFrame(message({ kind: 0, width: 0, height: 0 }));
  assert.equal(frame.pixels, "unchanged");
  assert.equal(frame.body.byteLength, 0);
});

test("a message this version cannot read is dropped", () => {
  assert.equal(parseFrame(new ArrayBuffer(10)), null);
  const unknown = message({ kind: 9, width: 0, height: 0 });
  assert.equal(parseFrame(unknown), null);
  const future = message({ kind: 1, width: 0, height: 0 });
  new DataView(future).setUint8(0, 2);
  assert.equal(parseFrame(future), null);
});
