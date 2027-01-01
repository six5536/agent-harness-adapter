// Tests catalogue.mts. Each line under `@ts-expect-error` contains a fault that the types
// must reject, because the type check fails on a directive with no error below it.

import assert from "node:assert/strict";
import { test } from "node:test";
import { catalogue } from "./catalogue.mts";

const t = catalogue({
  current: "The list is current.",
  noWrite: "can't write {{path}}: {{reason}}",
  noRead: "can't read {{path}}",
  twice: "{{name}} and {{name}} again",
  cost: "${{value}}",
});

test("a message without a placeholder is its text", () => {
  assert.equal(t("current"), "The list is current.");
});

test("each placeholder is replaced by its value", () => {
  assert.equal(t("noWrite", { path: "/a", reason: 13 }), "can't write /a: 13");
  assert.equal(t("twice", { name: "Ada" }), "Ada and Ada again");
  assert.equal(t("cost", { value: "1.20" }), "$1.20");
});

test("a value that looks like a placeholder or a replacement pattern stays as it is", () => {
  assert.equal(t("noWrite", { path: "{{reason}}", reason: "$&" }), "can't write {{reason}}: $&");
});

test("one of several keys takes the placeholders of them all", () => {
  const texts = [true, false].map((write) =>
    t(write ? "noWrite" : "noRead", { path: "/a", reason: "full" }),
  );
  assert.deepEqual(texts, ["can't write /a: full", "can't read /a"]);
});

test("the types reject each wrong use of a catalogue", () => {
  const faults = [
    // @ts-expect-error: an unknown key.
    () => t("curent"),
    // @ts-expect-error: no values.
    () => t("noRead"),
    // @ts-expect-error: a missing placeholder.
    () => t("noWrite", { path: "/a" }),
    // @ts-expect-error: a misspelt placeholder.
    () => t("noRead", { pth: "/a" }),
    // @ts-expect-error: a superfluous placeholder.
    () => t("noRead", { path: "/a", reason: "full" }),
    // @ts-expect-error: a value for a message without a placeholder.
    () => t("current", { path: "/a" }),
    // @ts-expect-error: a value that might be undefined.
    () => t("noRead", { path: process.env.HOME }),
    // @ts-expect-error: a text of the type `string`, whose placeholders the types can't read.
    () => catalogue({ long: ["can't read", "{{path}}"].join(" ") }),
    // @ts-expect-error: a template literal with a value of the type `string` inside it.
    () => catalogue({ noRead: `can't read ${process.version}` }),
  ];
  assert.equal(faults.length, 9);
});
