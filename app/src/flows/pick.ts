import { open } from "@tauri-apps/plugin-dialog";

/** Choose the files a flow works on. */
export async function pickFlowFiles(kinds: "pdf" | "all"): Promise<string[]> {
  if (import.meta.env?.DEV && !("__TAURI_INTERNALS__" in window)) {
    return ["/home/ana/Downloads/artigo.pdf", "/home/ana/Downloads/fatura de dezembro.pdf"];
  }
  const selected = await open({
    directory: false,
    multiple: true,
    title: "Escolher arquivos",
    filters: [
      kinds === "pdf"
        ? { name: "Arquivos PDF", extensions: ["pdf"] }
        : { name: "PDFs e notas", extensions: ["pdf", "md", "markdown"] },
    ],
  });
  if (Array.isArray(selected)) return selected;
  return typeof selected === "string" ? [selected] : [];
}
