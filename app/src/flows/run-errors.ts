/** What a run says when something fails, in words. The rest is small print. */
const WORDS: Record<string, string> = {
  encrypted: "Este PDF tem senha. Ponha o passo “Tirar a senha” antes.",
  convert_failed: "Não consegui converter este PDF.",
  denied: "A IA tentou fazer algo que o Folio não deixa. Mude o pedido e tente de novo.",
  empty_answer: "A IA não respondeu nada. Tente explicar o pedido de outro jeito.",
  empty_text: "Não achei texto neste PDF. Ele pode ser escaneado.",
  invalid_options: "Um ajuste deste passo não serve para este arquivo.",
  no_agent: "Nenhuma IA está pronta neste computador. Abra o chat para ver como conectar.",
  no_file: "O que chegou neste passo não é um arquivo.",
  not_a_pdf: "Este arquivo não é um PDF de verdade.",
  unreadable: "Não consegui abrir este arquivo.",
  range_empty: "Diga quais páginas usar.",
  range_invalid_part: "Não entendi as páginas pedidas.",
  range_out_of_bounds: "Este PDF não tem as páginas pedidas.",
  range_reversed: "Um intervalo de páginas está ao contrário.",
  page_out_of_range: "Este PDF não tem essa página.",
  too_many_parts: "Daria arquivos demais. Use partes maiores.",
  unsupported_text: "Alguns caracteres desse texto não dão para escrever no PDF.",
  invalid_image: "Não consegui usar essa imagem. Tente um PNG ou JPEG.",
  write_failed: "Não consegui salvar o arquivo. Veja se há espaço e se a pasta existe.",
  missing: "O arquivo não está mais no lugar.",
  not_encrypted: "Este PDF não tem senha.",
  already_protected: "Este PDF já tem senha.",
  signed_out: "Sua IA está desconectada. Abra o chat para ver como entrar.",
  not_installed: "Essa IA não está instalada neste computador.",
  limit: "Sua IA chegou ao limite de uso. Tente mais tarde.",
  model: "Sua IA não aceitou o modelo escolhido.",
  unknown_step: "Este Folio não conhece este passo.",
};

const PATTERNS: [RegExp, string][] = [
  [/^AI call limit reached/, "O fluxo chegou ao limite de pedidos à IA. Dá para mudar o limite nos ajustes do fluxo."],
  [/\(limit \d+\)/, "São itens demais para um passo só. Cabem até 2000."],
  [/^(wrong password)/, "A senha não abriu o PDF."],
  [/^(password required)/, "Faltou a senha."],
  [/^(cancelled|run cancelled)/, "Parado antes de terminar."],
  [/^failed to copy output/, "Não consegui guardar o resultado na pasta."],
  [/^failed to create temporary/, "Não consegui preparar uma pasta para o fluxo. Veja se há espaço no disco."],
];

export function runErrorText(raw: string): { text: string; detail?: string } {
  const access = /^file access error: /.test(raw);
  const ai = /^AI error: /.test(raw);
  const message = raw.replace(/^(file access error|AI error): /, "");
  const [, code, rest] = message.match(/^([a-z_]+)(?:: ([\s\S]*))?$/) ?? [];
  if (code && Object.hasOwn(WORDS, code)) return { text: WORDS[code], detail: rest || undefined };
  for (const [pattern, text] of PATTERNS) if (pattern.test(message)) return { text };
  if (access) return { text: "Não consegui mexer em um arquivo. Ele pode estar aberto em outro programa.", detail: message };
  if (ai) return { text: "A IA não conseguiu terminar.", detail: message };
  // Already a sentence for people, or something new: shown as it came.
  return { text: "Este passo não deu certo.", detail: message };
}
