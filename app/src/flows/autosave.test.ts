import { expect, test } from "bun:test";

import { createAutosaver, type SaveState } from "./autosave";

const later = (ms: number) => new Promise((done) => setTimeout(done, ms));

test("many changes are one save, and the last one wins", async () => {
  const saved: number[] = [];
  const saver = createAutosaver<number>(async (v) => void saved.push(v), () => {}, 10);
  saver.change(1);
  saver.change(2);
  expect(saver.state).toBe("pending");
  await later(30);
  expect(saved).toEqual([2]);
  expect(saver.state).toBe("saved");
  expect(await saver.flush()).toBe(true);
  expect(saved).toEqual([2]);
});

test("a change during a save is saved after it, never at the same time", async () => {
  let active = 0;
  const saved: number[] = [];
  const saver = createAutosaver<number>(
    async (v) => {
      active += 1;
      expect(active).toBe(1);
      await later(15);
      active -= 1;
      saved.push(v);
    },
    () => {},
    1,
  );
  saver.change(1);
  const first = saver.flush();
  saver.change(2);
  expect(await first).toBe(true);
  expect(await saver.flush()).toBe(true);
  expect(saved).toEqual([1, 2]);
});

test("work that could not be saved is kept and can be tried again", async () => {
  const states: SaveState[] = [];
  let broken = true;
  const saved: number[] = [];
  const saver = createAutosaver<number>(
    async (v) => {
      if (broken) throw new Error("disk full");
      saved.push(v);
    },
    (s) => states.push(s),
    1,
  );
  saver.change(1);
  expect(await saver.flush()).toBe(false);
  expect(saver.state).toBe("failed");
  broken = false;
  expect(await saver.flush()).toBe(true);
  expect(saved).toEqual([1]);
  expect(states).toEqual(["pending", "saving", "failed", "saving", "saved"]);
});
