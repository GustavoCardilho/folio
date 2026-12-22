# Folio 0.5: flows

Extends `2026-12-22-folio-v0.5-design.md` (section 7) at the owner's request:
sequences of steps, AI included, drawn on a canvas, "something like n8n".

## Intent

Chain what Folio does without repeating it by hand: *when a PDF arrives in
Downloads -> ask the AI what it is -> if an article, convert and summarise; if an
invoice, number it and keep a copy in Invoices*. For people who do not program:
no expressions to learn, no JSON to read, nothing that needs an account.

**Non-goals**: HTTP, code or shell steps; cycles; running while the app is
closed; sharing or a marketplace; deleting or moving the user's files.

## Approaches

- **Embed n8n**: a Node server, its own licence and hundreds of steps unrelated
  to PDFs. Rejected.
- **A linear list of steps**: simplest, but no branches, and branches are what
  make AI useful here. Kept as the way of *adding* steps ("+" after a step).
- **Own engine in Rust, React Flow canvas** (`@xyflow/react`, plus
  `@dagrejs/dagre` to tidy up; both MIT). Picked.

**One system**: a trigger rule is a flow with a trigger and one AI step. The flow
store and runner replace the automation store and runner (never released, so no
migration). "Gatilhos" stays as the simple sentence view of such flows, with
"Abrir como fluxo". The CLI command becomes `workflow`.

## Model (`crates/folio-flow`, pure: no MuPDF, no Tauri, no agents)

```ts
type Flow = { v: 1; id: string; name: string; enabled: boolean; createdBy: "user" | "chat";
  outputFolder?: string; nodes: FlowNode[]; edges: { from: string; output: string; to: string }[] };
type FlowNode = { id: string; kind: string; name?: string; params: object;
  position: { x: number; y: number }; onError: "stop" | "continue" | "branch"; retries: 0 | 1 | 2 | 3; keep: boolean };
type Item = { file?: string; kind: "pdf" | "note" | "text"; text?: string; source: string };
```

A flow is acyclic with exactly one trigger. Edges carry lists of items. A step
works on each item unless it takes them all (merge, "ask about all together").
A step runs when all its inputs settled; one that receives no items is skipped.
Several incoming edges join their items in edge order.

| Group | Steps |
|---|---|
| Quando | The triggers of section 7: event, folder, daily, manual |
| PDF | Converter em nota, Mesclar, Dividir, Extrair páginas, Girar, Marca d'água, Números de página, Proteger, Desbloquear, Extrair texto |
| IA | **Pedir à IA** (instruction, agent; gives text and any files made); **Decidir com IA** (question and 2-6 named answers, each one an output, plus "Não sei") |
| Lógica | **Se** (name, type, pages, size, text contains; two outputs), **Juntar tudo**, **Esperar minha aprovação** |
| Saída | Salvar cópia em pasta, Salvar como nota, Avisar pelo Folio, Abrir no painel |

Text fields accept chips inserted from a menu ("nome do arquivo", "texto",
"data", "resposta de <step>"), stored as `{{file.name}}`. No expressions; an
unknown variable is a validation error, and values are never re-expanded.

**Validation** returns problems tied to a step and field, in codes the UI words.
An invalid flow can be saved but not turned on.

**Runner**: a `StepRunner` trait does the work, so the core is tested with
fakes. Events per step: waiting, running (done/total), done, skipped, failed,
needs approval, needs password. Cancellable; steps run one at a time.

- Each run works in its own temporary folder. Results of the last steps, and of
  steps marked "guardar também", are copied to the output folder (default: the
  destination), never replacing: a number is added. The folder is removed at the
  end, and leftovers at the next start.
- `stop` ends the run, `continue` drops the item, `branch` sends it to the
  "Se der erro" output. Retries only for AI steps and file-access errors.
- **Passwords are never stored in a flow.** Those steps pause and ask, once per
  run. Pauses (password, approval) are announced by Folio, listed under
  "Esperando você", and do not block other flows.
- Bounds: 100 steps, 2000 items per step, 50 AI calls per run (editable per
  flow), then the run stops and says why.
- Everything in section 7 holds: one batch one run, no loops through `origin`,
  20 runs an hour, off after three failures, flows made in the chat arrive off.
- AI steps use the chat's limits. An AI answer is data: it can choose between
  the outputs that were drawn, never create steps or paths.

The last 20 runs per flow are kept with each step's status, item names, short
texts and errors. A run cut short by closing the app shows as interrupted; it is
not resumed.

## App

- Sidebar entry **Fluxos**: cards with a miniature of the flow, on/off, last
  result, "Rodar agora", and a gallery of about six templates that open filled in.
- **Editor**: palette (search, drag or Enter), canvas, inspector on the right.
  "+" on each output opens a list of the steps that fit there. Connections that
  cannot work are refused with a reason. Undo/redo, copy/paste, multi-select,
  tidy up, zoom, minimap, autosave with a visible state. Problems show on the step.
- Steps are cards in Folio's look, one hue per group, described in a sentence
  ("Dividir a cada 10 páginas").
- **Testar** runs with files the user picks, results in a temporary folder that
  can be opened. During any run the canvas is live: the active step pulses,
  finished ones turn green, edges show item counts; a click shows what went in
  and out. Earlier runs replay the same way.
- Accessible: everything also works from a list view of the same flow, which is
  what narrow windows show. Reduced motion stops pulses and edge animation.
- **Create with Folio**: "Descreva o que você quer" asks the chosen agent, which
  uses `folio-pdf workflow add --json '<flow>'`. It is validated, laid out,
  arrives off and opens in the editor for review.

CLI: `workflow list|show|add|update|validate|remove|run|enable|disable|steps`.
`steps` prints the catalogue, so the skill needs no copy of it. With
`FOLIO_AGENT=1`, `enable`, `remove` and updating a flow that is on are refused.
`run` asks the open app to run it, and is refused for origin `automation`.

## Quality

The core is covered by unit tests: validation, templating, branches, joins,
error policies, retries, cancel, pauses, limits. One test runs a real flow with
the PDF engine and a fake agent. The step catalogue is defined once, in Rust;
the UI reads it, and a test checks that each step has a form and wording.
