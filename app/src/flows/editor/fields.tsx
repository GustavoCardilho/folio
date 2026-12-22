import { useEffect, useId, useState, type ReactNode } from "react";
import { FolderOpen, ImageUp, Plus, X } from "lucide-react";

import { pickOutputFolder, pickWatermarkImage } from "@/api";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { answersBefore, choicesOf, ifOperators, setParam, uniqueId } from "../graph";
import type { FlowNode, ParamSpec } from "../types";
import {
  KIND_WORDS,
  NUMBERING_WORDS,
  problemText,
  stepTitle as titleOf,
  stepWords,
  VARIABLE_WORDS,
  type ParamWords,
} from "../wording";
import { ChipInput, type ChipOption } from "./ChipInput";
import { useEditor } from "./context";

export const SELECT_CLASS =
  "h-8 w-full min-w-0 rounded-lg border border-input bg-background px-2 text-sm outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 aria-invalid:border-warning dark:bg-popover";

/** Label, control, hint and what is wrong with it, tied together for readers. */
export function Field({
  label,
  hint,
  problem,
  inline,
  children,
}: {
  label: string;
  hint?: ReactNode;
  problem?: string;
  inline?: boolean;
  children: (ids: { id: string; labelId: string; describedBy?: string; invalid: boolean }) => ReactNode;
}) {
  const id = useId();
  const noteId = `${id}-note`;
  const note = problem ?? hint;
  return (
    <div className={cn("flex flex-col gap-1.5", inline && "flex-row flex-wrap items-center justify-between")}>
      <label id={`${id}-label`} htmlFor={id} className="text-sm font-medium">
        {label}
      </label>
      {children({ id, labelId: `${id}-label`, describedBy: note ? noteId : undefined, invalid: problem !== undefined })}
      {note ? (
        <p id={noteId} className={cn("w-full text-xs text-pretty text-muted-foreground", problem && "font-medium text-foreground")}>
          {problem ? <span aria-hidden="true" className="mr-1.5 inline-block size-1.5 rounded-full bg-warning align-middle" /> : null}
          {note}
        </p>
      ) : null}
    </div>
  );
}

/** A number being typed is not a number yet: it is only kept once it is one. */
export function NumberInput({
  value,
  onChange,
  min,
  max,
  integer,
  scale = 1,
  ...props
}: {
  value: number | null;
  onChange: (value: number | null) => void;
  min?: number;
  max?: number;
  integer?: boolean;
  /** The field shows the value divided by this. */
  scale?: number;
  id?: string;
  placeholder?: string;
  "aria-describedby"?: string;
  "aria-invalid"?: boolean;
  className?: string;
}) {
  const toText = (n: number | null) => (n === null ? "" : String(n / scale).replace(".", ","));
  const [text, setText] = useState(toText(value));
  const [typing, setTyping] = useState(false);
  const shown = toText(value);
  useEffect(() => {
    if (!typing) setText(shown);
  }, [shown, typing]);
  return (
    <Input
      {...props}
      inputMode={integer ? "numeric" : "decimal"}
      value={text}
      onFocus={() => setTyping(true)}
      onBlur={() => setTyping(false)}
      onChange={(event) => {
        const typed = event.currentTarget.value;
        setText(typed);
        if (typed.trim() === "") return onChange(null);
        const number = Number(typed.trim().replace(",", ".")) * scale;
        if (!Number.isFinite(number)) return;
        const whole = integer ? Math.round(number) : number;
        onChange(Math.min(max ?? Infinity, Math.max(min ?? -Infinity, whole)));
      }}
    />
  );
}

function PathInput({ image, value, onChange, ...props }: { image: boolean; value: string; onChange: (v: string) => void; id: string; placeholder?: string; "aria-describedby"?: string; "aria-invalid"?: boolean }) {
  const Icon = image ? ImageUp : FolderOpen;
  const pick = () => (image ? pickWatermarkImage("Escolher a imagem") : pickOutputFolder(value || null, "Escolher a pasta"));
  return (
    <div className="flex gap-1.5">
      <Input {...props} value={value} title={value || undefined} spellCheck={false} onChange={(e) => onChange(e.currentTarget.value)} />
      <Button
        variant="outline"
        size="icon"
        aria-label={image ? "Escolher a imagem" : "Escolher a pasta"}
        onClick={() => void pick().then((path) => path && onChange(path)).catch(() => {})}
      >
        <Icon />
      </Button>
    </div>
  );
}

const SWATCHES = [
  { hex: "#444444", label: "Cinza escuro" },
  { hex: "#888888", label: "Cinza" },
  { hex: "#d74a21", label: "Coral" },
  { hex: "#db2c2b", label: "Vermelho" },
  { hex: "#2563eb", label: "Azul" },
];

function ColorInput({ value, onChange, labelledBy }: { value: string; onChange: (v: string) => void; labelledBy: string }) {
  return (
    <div role="group" aria-labelledby={labelledBy} className="flex flex-wrap items-center gap-2">
      {SWATCHES.map((swatch) => (
        <button
          key={swatch.hex}
          type="button"
          aria-label={swatch.label}
          aria-pressed={value.toLowerCase() === swatch.hex}
          title={swatch.label}
          onClick={() => onChange(swatch.hex)}
          className="size-6 rounded-full border border-foreground/15 outline-none focus-visible:ring-3 focus-visible:ring-ring/50 aria-pressed:ring-2 aria-pressed:ring-primary aria-pressed:ring-offset-2 aria-pressed:ring-offset-background"
          style={{ backgroundColor: swatch.hex }}
        />
      ))}
      <label className="inline-flex items-center gap-1.5 rounded-lg border px-2 py-1 text-xs text-muted-foreground">
        <input type="color" value={/^#[0-9a-f]{6}$/i.test(value) ? value : "#888888"} onChange={(e) => onChange(e.currentTarget.value)} className="size-4 cursor-pointer border-0 bg-transparent p-0" />
        Outra
      </label>
    </div>
  );
}

function ChoiceList({ node, spec, value }: { node: FlowNode; spec: ParamSpec; value: ReturnType<typeof choicesOf> }) {
  const { catalogue, edit } = useEditor();
  const save = (next: typeof value, tag?: string) => edit((f) => setParam(catalogue, f, node.id, spec.name, next), tag);
  const min = spec.min ?? 2;
  const max = spec.max ?? 6;
  return (
    <div className="flex flex-col gap-1.5">
      {value.map((choice, i) => (
        <div key={choice.id} className="flex gap-1">
          <Input
            aria-label={`Resposta ${i + 1}`}
            aria-invalid={!choice.label.trim() || undefined}
            value={choice.label}
            maxLength={spec.maxLength ? Math.floor(spec.maxLength / 2) : undefined}
            placeholder={`Resposta ${i + 1}`}
            onChange={(e) => {
              const label = e.currentTarget.value;
              save(value.map((c) => (c.id === choice.id ? { ...c, label } : c)), `choice:${node.id}:${choice.id}`);
            }}
          />
          <Button
            variant="ghost"
            size="icon"
            aria-label={`Tirar a resposta ${choice.label || i + 1}`}
            disabled={value.length <= min}
            onClick={() => save(value.filter((c) => c.id !== choice.id))}
          >
            <X />
          </Button>
        </div>
      ))}
      <p className="text-xs text-muted-foreground">Se a IA não souber, segue pelo caminho “Não sei”.</p>
      {value.length < max ? (
        <Button
          variant="outline"
          size="sm"
          className="self-start"
          onClick={() => save([...value, { id: uniqueId("resposta_1", value.map((c) => c.id)), label: "" }])}
        >
          <Plus data-icon="inline-start" />
          Outra resposta
        </Button>
      ) : null}
    </div>
  );
}

function Options({ words, values, value, onChange, labelledBy }: { words: ParamWords; values: string[]; value: string[]; onChange: (v: string[]) => void; labelledBy: string }) {
  return (
    <div role="group" aria-labelledby={labelledBy} className="flex flex-wrap gap-1.5">
      {values.map((option) => {
        const on = value.includes(option);
        return (
          <button
            key={option}
            type="button"
            aria-pressed={on}
            onClick={() => onChange(on ? value.filter((v) => v !== option) : [...value, option])}
            className="rounded-full border px-2.5 py-1 text-xs transition-colors outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 aria-pressed:border-primary aria-pressed:bg-primary/10 aria-pressed:font-medium"
          >
            {words.options?.[option]}
          </button>
        );
      })}
    </div>
  );
}

const time = (typed: string): string => {
  const match = typed.trim().match(/^(\d{1,2})\s*[:h.]?\s*(\d{2})?$/i);
  return match ? `${match[1].padStart(2, "0")}:${match[2] ?? "00"}` : typed.trim();
};

function TimeInput({ value, onChange, ...props }: { value: string; onChange: (v: string) => void; id: string; "aria-describedby"?: string; "aria-invalid"?: boolean }) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  return (
    <Input
      {...props}
      className="w-24 tabular-nums"
      value={text}
      placeholder="09:00"
      onChange={(e) => setText(e.currentTarget.value)}
      onBlur={() => {
        const next = time(text);
        setText(next);
        if (next !== value) onChange(next);
      }}
      onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
    />
  );
}

/** One setting of a step, drawn from what the catalogue says about it. */
export function ParamField({ node, spec }: { node: FlowNode; spec: ParamSpec }) {
  const { catalogue, flow, edit, problems, stepTitle } = useEditor();
  const words: ParamWords = stepWords(node.kind).params[spec.name] ?? { label: "Outro ajuste" };
  const found = problems.get(node.id)?.find((p) => p.field === spec.name);
  const raw = node.params[spec.name] ?? spec.default;
  const text = typeof raw === "string" ? raw : typeof raw === "number" ? String(raw) : "";
  const number = typeof raw === "number" ? raw : null;
  const set = (value: unknown, tag = true) =>
    edit((f) => setParam(catalogue, f, node.id, spec.name, value), tag ? `${node.id}:${spec.name}` : undefined);

  const variables = (): ChipOption[] => [
    ...answersBefore(catalogue, flow, node.id).map((step) => ({ key: `step.${step.id}`, label: `resposta de ${titleOf(step)}` })),
    ...Object.entries(VARIABLE_WORDS).map(([key, w]) => ({ key, ...w })),
  ];

  const comparing = node.kind === "logic.if" ? String(node.params.field ?? "name") : null;
  const values = comparing !== null && spec.name === "op" ? ifOperators(comparing) : (spec.enumValues ?? []);

  if (spec.kind === "boolean") {
    return (
      <Field label={words.label} hint={words.hint} inline>
        {({ id }) => <Switch id={id} checked={raw === true} onCheckedChange={(on) => set(on, false)} />}
      </Field>
    );
  }
  return (
    <Field label={words.label} hint={words.hint} problem={found ? problemText(found.code) : undefined}>
      {({ id, labelId, describedBy, invalid }) => {
        const aria = { id, "aria-describedby": describedBy, "aria-invalid": invalid || undefined };
        if (comparing === "type" && spec.name === "value") {
          return (
            <select {...aria} className={SELECT_CLASS} value={text} onChange={(e) => set(e.currentTarget.value, false)}>
              {Object.entries(KIND_WORDS).map(([kind, w]) => (
                <option key={kind} value={kind}>{w.one === "PDF" ? "PDF" : w.one[0].toUpperCase() + w.one.slice(1)}</option>
              ))}
            </select>
          );
        }
        if ((comparing === "pages" || comparing === "size") && spec.name === "value") {
          const isSize = comparing === "size";
          return (
            <div className="flex items-center gap-2">
              <NumberInput
                {...aria}
                className="w-28"
                integer
                min={0}
                scale={isSize ? 1_000_000 : 1}
                value={text !== "" && Number.isFinite(Number(text)) ? Number(text) : null}
                onChange={(n) => set(n === null ? "" : String(n))}
              />
              <span className="text-sm text-muted-foreground">{isSize ? "MB" : "páginas"}</span>
            </div>
          );
        }
        if (words.unit === "%") {
          return (
            <div className="flex items-center gap-3">
              <Slider
                aria-labelledby={labelId}
                min={Math.round((spec.min ?? 0) * 100)}
                max={Math.round((spec.max ?? 1) * 100)}
                step={5}
                value={[Math.round((number ?? 0) * 100)]}
                onValueChange={([v]) => set(v / 100)}
              />
              <span className="w-10 text-right text-sm tabular-nums">{Math.round((number ?? 0) * 100)}%</span>
            </div>
          );
        }
        switch (spec.kind) {
          case "enum":
            return (
              <select {...aria} className={SELECT_CLASS} value={text} onChange={(e) => set(e.currentTarget.value, false)}>
                {values.map((value) => (
                  <option key={value} value={value}>{words.options?.[value] ?? "Outra opção"}</option>
                ))}
              </select>
            );
          case "string_list":
            return (
              <Options
                words={words}
                values={values}
                value={Array.isArray(raw) ? raw.filter((v) => typeof v === "string") : []}
                onChange={(v) => set(v, false)}
                labelledBy={labelId}
              />
            );
          case "choice_list":
            return <ChoiceList node={node} spec={spec} value={choicesOf(node.params, spec.name)} />;
          case "color":
            return <ColorInput value={text} onChange={set} labelledBy={labelId} />;
          case "path":
            return <PathInput {...aria} image={spec.name === "image"} value={text} onChange={set} placeholder={words.placeholder} />;
          case "time_hm":
            return <TimeInput {...aria} value={text} onChange={(v) => set(v, false)} />;
          case "number":
          case "integer":
            return (
              <div className="flex items-center gap-2">
                <NumberInput {...aria} className="w-28" integer={spec.kind === "integer"} min={spec.min} max={spec.max} value={number} placeholder={words.placeholder} onChange={set} />
                {words.unit ? <span className="text-sm text-muted-foreground">{words.unit}</span> : null}
              </div>
            );
          case "page_ranges":
            return <Input {...aria} value={text} placeholder={words.placeholder} onChange={(e) => set(e.currentTarget.value)} />;
          default: {
            const numbering = node.kind === "pdf.number_pages" && spec.name === "format";
            if (!spec.supportsTemplates && !numbering) {
              return <Input {...aria} value={text} placeholder={words.placeholder} onChange={(e) => set(e.currentTarget.value)} />;
            }
            return (
              <ChipInput
                id={id}
                labelledBy={labelId}
                describedBy={describedBy}
                invalid={invalid}
                value={text}
                onChange={set}
                multiline={spec.kind === "multiline"}
                placeholder={words.placeholder}
                stepTitle={stepTitle}
                syntax={numbering ? "numbering" : "template"}
                options={numbering ? Object.entries(NUMBERING_WORDS).map(([key, label]) => ({ key, label })) : variables()}
              />
            );
          }
        }
      }}
    </Field>
  );
}
