import { useCallback, useEffect, useRef, useState } from "react";
import { useIsPresent } from "motion/react";

import { claimFileDrops, listNotes, pickMarkdownFile } from "@/api";
import { useConfig } from "@/app/config";
import { useFolio } from "@/folio/folio";
import { copy } from "./copy";
import { isNotePath } from "./links";
import { Library, type LibraryState } from "./Library";
import { NoteView } from "./NoteView";
import { useReader } from "./reader";
import type { NoteSummary } from "./types";

/** The reader: the notes in the destination folder, or the open note. */
export function MarkdownReaderPage() {
  const { notePath, libraryVersion, openNote, closeNote, goBack } = useReader();
  const { config, loading } = useConfig();
  const { say, playSound } = useFolio();
  const [notes, setNotes] = useState<NoteSummary[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [isDragging, setIsDragging] = useState(false);
  const library = useRef<LibraryState>({ query: "", scrollTop: 0, lastOpened: null });
  const showLibrary = notePath === null;

  // List again each time the library shows: notes may have changed meanwhile.
  // The previous list stays on screen until the new one arrives.
  const destination = config.vault ? `${config.vault}\n${config.folder}` : null;
  const listed = useRef<string | null | undefined>(undefined);
  useEffect(() => {
    if (loading || !showLibrary) return;
    if (listed.current !== destination) setNotes(destination ? null : []);
    listed.current = destination;
    setError(null);
    if (!destination) return;
    let live = true;
    listNotes()
      .then((found) => live && setNotes(found))
      .catch((err) => live && setError(String(err)));
    return () => {
      live = false;
    };
  }, [loading, showLibrary, destination, attempt, libraryVersion]);

  const isPresent = useIsPresent();
  useEffect(
    () => {
      if (!isPresent) return;
      return claimFileDrops({
        accepts: isNotePath,
        onDragStateChange: setIsDragging,
        onDrop: (paths) => {
          playSound("drop");
          openNote(paths[0]);
          if (paths.length > 1) say({ tone: "info", text: copy.droppedNotes(paths.length), sound: false });
        },
      });
    },
    [isPresent, openNote, playSound, say],
  );

  const openFile = useCallback(async () => {
    try {
      const path = await pickMarkdownFile();
      if (path) openNote(path);
    } catch (err) {
      say({ tone: "error", text: copy.pickError, detail: String(err) });
    }
  }, [openNote, say]);

  return (
    <div className="relative">
      {notePath === null ? (
        <Library
          notes={notes}
          error={error}
          state={library}
          onOpen={(path) => {
            library.current.lastOpened = path;
            openNote(path);
          }}
          onOpenFile={() => void openFile()}
          onRetry={() => setAttempt((n) => n + 1)}
        />
      ) : (
        <NoteView
          path={notePath}
          variant="page"
          onNavigate={openNote}
          goBack={goBack}
          onBackToLibrary={closeNote}
          onOpenFile={() => void openFile()}
        />
      )}
      {isDragging ? (
        <div className="pointer-events-none absolute inset-3 z-20 grid place-items-center rounded-2xl border-2 border-dashed border-primary bg-background/85">
          <p className="font-heading text-2xl font-medium tracking-tight">{copy.dropActive}</p>
        </div>
      ) : null}
    </div>
  );
}
