import assert from "node:assert/strict";
import test from "node:test";

import {
  newRecord,
  RECORD_FIELDS,
  sortedRecords,
  withRecord,
} from "./records-model.ts";

test("people stand by name and messages by time", () => {
  const device = {
    contacts: [{ name: "Zoe" }, { name: "Ada" }],
    messages: [{ at: 1 }, { at: 9 }, { at: 5 }],
  };
  assert.deepEqual(
    sortedRecords("contacts", device).map((row) => row.index),
    [1, 0],
  );
  assert.deepEqual(
    sortedRecords("messages", device).map((row) => row.index),
    [1, 2, 0],
  );
});

test("an entry changes, arrives and goes", () => {
  assert.deepEqual(withRecord(["a", "b"], 1, "c"), ["a", "c"]);
  assert.deepEqual(withRecord(["a"], null, "b"), ["a", "b"]);
  assert.deepEqual(withRecord(["a", "b"], 0, null), ["b"]);
});

test("a new entry has a value for every field that is not text", () => {
  for (const [kind, fields] of Object.entries(RECORD_FIELDS)) {
    const record = newRecord(kind, 1_000);
    for (const field of fields)
      if (!["text", "long"].includes(field.kind))
        assert.notEqual(record[field.name], undefined, `${kind}.${field.name}`);
  }
});

test("a new event starts on the hour and ends after it", () => {
  const event = newRecord("calendar", 5_000_000);
  assert.equal(event.starts_at % 3_600_000, 0);
  assert.ok(event.starts_at >= 5_000_000);
  assert.ok(event.ends_at > event.starts_at);
});
