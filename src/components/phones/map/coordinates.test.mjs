import assert from "node:assert/strict";
import test from "node:test";

import { readCoordinates, writeCoordinates } from "./coordinates.ts";

const reads = (text, latitude, longitude) => {
  const at = readCoordinates(text);
  assert.ok(at, text);
  assert.ok(Math.abs(at.latitude - latitude) < 1e-4, `${text}: ${at.latitude}`);
  assert.ok(
    Math.abs(at.longitude - longitude) < 1e-4,
    `${text}: ${at.longitude}`,
  );
};

test("two numbers are a place", () => {
  reads("52.52, 13.405", 52.52, 13.405);
  reads("52.52 13.405", 52.52, 13.405);
  reads("(-33.8688, 151.2093)", -33.8688, 151.2093);
  reads("52,13", 52, 13);
  reads("52,52 13,405", 52.52, 13.405);
});

test("degrees with minutes and seconds are a place", () => {
  reads(`52°31'12"N 13°24'18"E`, 52.52, 13.405);
  reads("33.8688° S, 70.6693° W", -33.8688, -70.6693);
});

test("the link of a map is a place", () => {
  reads("https://www.google.com/maps/@52.52,13.405,15z", 52.52, 13.405);
  reads(
    "https://www.google.com/maps/place/X/@1,2,15z/data=!3d52.52!4d13.405",
    52.52,
    13.405,
  );
  reads("https://www.openstreetmap.org/#map=12/52.52/13.405", 52.52, 13.405);
  reads("https://maps.apple.com/?ll=52.52,13.405", 52.52, 13.405);
  reads("geo:52.52,13.405?z=12", 52.52, 13.405);
});

test("names and impossible places are none", () => {
  for (const text of ["Berlin", "Paris, Texas", "91, 10", "10, 181", "7", ""])
    assert.equal(readCoordinates(text), null, text);
});

test("a place is written with five digits", () => {
  assert.equal(
    writeCoordinates({ latitude: 52.52, longitude: -13.4 }),
    "52.52000, -13.40000",
  );
});
