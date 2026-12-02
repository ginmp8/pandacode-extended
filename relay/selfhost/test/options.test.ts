import assert from "node:assert/strict";
import { test } from "node:test";
import { parseOptions } from "../options.ts";

for (const command of ["approve", "approve-code", "deny"] as const) {
  for (const id of ["-" + "A".repeat(42), "--" + "A".repeat(41)]) {
    test(`${command} accepts a request ID beginning with ${id.slice(0, 3)}`, () => {
      const flags = command === "approve" ? ["--grant", "control"] : [];
      const parsed = parseOptions([command, id, ...flags, "--state-dir", "/tmp/relay-test", "--json"], {});
      assert.ok(parsed.mode === "admin");
      assert.equal(parsed.command, command);
      assert.equal(parsed.id, id);
      assert.equal(parsed.json, true);
      if (command === "approve") assert.equal(parsed.grant, "control");
    });
  }
}

test("request IDs do not relax strict option parsing or argument validation", () => {
  const id = "-" + "A".repeat(42);
  assert.throws(() => parseOptions(["approve", id, "--unknown"], {}), { code: "ERR_PARSE_ARGS_UNKNOWN_OPTION" });
  assert.throws(() => parseOptions(["approve", "-x"], {}), { code: "ERR_PARSE_ARGS_UNKNOWN_OPTION" });
  assert.throws(() => parseOptions(["approve", id, "--grant", "full"], {}), /--grant takes control or none/);
  assert.throws(() => parseOptions(["deny", id, "extra"], {}), /usage:/);
});

test("ordinary IDs and explicit option delimiters remain supported", () => {
  for (const [args, id] of [
    [["approve", "A".repeat(43), "--grant", "control"], "A".repeat(43)],
    [["approve", "--grant", "control", "--", "-" + "A".repeat(42)], "-" + "A".repeat(42)],
    [["approve", "-" + "A".repeat(42), "--grant", "control", "--"], "-" + "A".repeat(42)],
  ] as const) {
    const parsed = parseOptions([...args], {});
    assert.ok(parsed.mode === "admin");
    assert.equal(parsed.id, id);
    assert.equal(parsed.grant, "control");
  }
});
