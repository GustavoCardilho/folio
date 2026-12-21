import { describe, expect, test } from "bun:test";

import { greetingFor, pickDifferent } from "./greeting";

describe("greetingFor", () => {
  test("morning from 5 to 11", () => {
    expect(greetingFor(5)).toBe("Bom dia!");
    expect(greetingFor(11)).toBe("Bom dia!");
  });

  test("afternoon from 12 to 17", () => {
    expect(greetingFor(12)).toBe("Boa tarde!");
    expect(greetingFor(17)).toBe("Boa tarde!");
  });

  test("night from 18 until dawn", () => {
    expect(greetingFor(18)).toBe("Boa noite!");
    expect(greetingFor(23)).toBe("Boa noite!");
    expect(greetingFor(0)).toBe("Boa noite!");
    expect(greetingFor(4)).toBe("Boa noite!");
  });
});

describe("pickDifferent", () => {
  test("never repeats the previous item when there is another", () => {
    for (let i = 0; i < 50; i++) {
      expect(pickDifferent(["a", "b", "c"], "b")).not.toBe("b");
    }
  });

  test("returns the only item when there is just one", () => {
    expect(pickDifferent(["a"], "a")).toBe("a");
  });

  test("uses the given random source", () => {
    expect(pickDifferent(["a", "b", "c"], undefined, () => 0.99)).toBe("c");
  });
});
