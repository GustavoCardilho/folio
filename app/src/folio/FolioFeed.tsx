import { useFolio } from "./folio";

/**
 * Placeholder feed. The real chat-bubble feed (shadcn Message + Bubble,
 * animated entrances, mascot avatar) replaces this file.
 */
export function FolioFeed() {
  const { messages } = useFolio();
  if (messages.length === 0) return null;
  return (
    <div className="fixed right-4 bottom-4 flex max-w-sm flex-col gap-2">
      {messages.slice(-3).map((m) => (
        <div key={m.id} className="rounded-xl border bg-card px-3 py-2 text-sm shadow-sm">
          {m.text}
        </div>
      ))}
    </div>
  );
}
