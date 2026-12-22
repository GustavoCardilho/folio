import { open } from "@tauri-apps/plugin-dialog";

/** Choose the file a rule is tried with. */
export async function pickRuleFile(kinds: "pdf" | "any"): Promise<string | null> {
  const selected = await open({
    directory: false,
    multiple: false,
    title: "Escolher um arquivo",
    filters: [
      kinds === "pdf"
        ? { name: "Arquivos PDF", extensions: ["pdf"] }
        : { name: "PDFs e notas", extensions: ["pdf", "md", "markdown"] },
    ],
  });
  return typeof selected === "string" ? selected : null;
}
