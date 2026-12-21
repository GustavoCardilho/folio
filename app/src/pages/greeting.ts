/** Greeting for the hour of the day (0–23), in Folio's voice. */
export function greetingFor(hour: number): string {
  if (hour >= 5 && hour < 12) return "Bom dia!";
  if (hour >= 12 && hour < 18) return "Boa tarde!";
  return "Boa noite!";
}

/** Pick an item that differs from the previous pick, when there is a choice. */
export function pickDifferent<T>(items: readonly T[], previous: T | undefined, random = Math.random): T {
  const pool = items.length > 1 ? items.filter((item) => item !== previous) : items;
  return pool[Math.floor(random() * pool.length)];
}
