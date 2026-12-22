import { useLayoutEffect, useRef, useState, type ClipboardEvent, type KeyboardEvent } from "react";
import { Plus } from "lucide-react";

import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { cn } from "@/lib/utils";
import { CHIP_CLASS, LOST_CHIP_CLASS, type StepTitle } from "../TemplateText";
import { isKnownVariable, parseTemplate, variableLabel, writeVariable, type TemplateSyntax } from "../template-text";

export interface ChipOption {
  key: string;
  label: string;
  hint?: string;
}

/** What the field holds, read back from what is on screen. */
function read(root: { childNodes: Iterable<Node> }, syntax: TemplateSyntax, partial = false): string {
  let text = "";
  const children = [...root.childNodes];
  children.forEach((child, i) => {
    if (child.nodeType === Node.TEXT_NODE) {
      text += child.textContent ?? "";
      return;
    }
    if (!(child instanceof HTMLElement)) return;
    if (child.dataset.variable !== undefined) text += writeVariable(child.dataset.variable, syntax);
    else if (child.tagName === "BR") text += i === children.length - 1 && !partial ? "" : "\n";
    else text += (text && !text.endsWith("\n") ? "\n" : "") + read(child, syntax);
  });
  return text.replace(/[\u00a0]/g, " ").replace(/\u200b/g, "");
}

/**
 * A text field where information, such as the name of the file, is a chip.
 * The browser owns what is inside while the user types; it is only drawn again
 * when the value comes from somewhere else, such as undo.
 */
export function ChipInput({
  id,
  value,
  onChange,
  options,
  stepTitle,
  syntax = "template",
  multiline = false,
  placeholder,
  invalid,
  describedBy,
  labelledBy,
}: {
  id: string;
  value: string;
  onChange: (value: string) => void;
  options: readonly ChipOption[];
  stepTitle?: StepTitle;
  syntax?: TemplateSyntax;
  multiline?: boolean;
  placeholder?: string;
  invalid?: boolean;
  describedBy?: string;
  labelledBy: string;
}) {
  const field = useRef<HTMLDivElement>(null);
  const caret = useRef<[number, number] | null>(null);
  const chosen = useRef(false);
  const shown = useRef<string | null>(null);
  const [empty, setEmpty] = useState(value === "");

  const chip = (key: string): HTMLElement => {
    const element = document.createElement("span");
    element.dataset.variable = key;
    element.contentEditable = "false";
    element.className = cn(CHIP_CLASS, !isKnownVariable(key, stepTitle, syntax) && LOST_CHIP_CLASS);
    element.textContent = variableLabel(key, stepTitle, syntax);
    return element;
  };

  const draw = (text: string) => {
    const parts = parseTemplate(text, syntax).map((s) => (s.type === "text" ? document.createTextNode(s.value) : chip(s.key)));
    // A caret cannot stand after a chip that ends the field.
    if (parts.at(-1) instanceof HTMLElement || text.endsWith("\n")) parts.push(document.createTextNode("\u200b"));
    field.current?.replaceChildren(...parts);
    shown.current = text;
    setEmpty(text === "");
  };

  useLayoutEffect(() => {
    if (shown.current !== value) draw(value);
  });

  const changed = () => {
    if (!field.current) return;
    let text = read(field.current, syntax);
    if (!multiline) text = text.replace(/\s*\n\s*/g, " ");
    shown.current = text;
    setEmpty(text === "");
    onChange(text);
  };

  /** The caret, counted in what the field holds: drawing again keeps it. */
  const remember = () => {
    const root = field.current;
    const selection = document.getSelection();
    if (!root || !selection?.rangeCount) return;
    const range = selection.getRangeAt(0);
    if (!root.contains(range.startContainer) || !root.contains(range.endContainer)) return;
    const upTo = (node: Node, offset: number) => {
      const before = document.createRange();
      before.selectNodeContents(root);
      before.setEnd(node, offset);
      return read(before.cloneContents(), syntax, true).length;
    };
    caret.current = [upTo(range.startContainer, range.startOffset), upTo(range.endContainer, range.endOffset)];
  };

  const placeCaret = (at: number) => {
    const root = field.current;
    if (!root) return;
    root.focus();
    const range = document.createRange();
    range.selectNodeContents(root);
    range.collapse(false);
    let left = at;
    for (const child of root.childNodes) {
      const size = child instanceof HTMLElement ? read({ childNodes: [child] }, syntax).length : (child.textContent ?? "").replace(/\u200b/g, "").length;
      if (child.nodeType === Node.TEXT_NODE && left <= size) {
        range.setStart(child, left);
        range.collapse(true);
        break;
      }
      left -= size;
      if (left < 0) break;
    }
    const selection = document.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
  };

  const insert = (piece: string) => {
    const text = shown.current ?? "";
    const [start, end] = caret.current ?? [text.length, text.length];
    const next = text.slice(0, start) + piece + text.slice(end);
    draw(next);
    placeCaret(start + piece.length);
    remember();
    onChange(next);
  };

  /** Chips go away whole, in every engine. */
  const removeChip = (event: KeyboardEvent): boolean => {
    const selection = document.getSelection();
    if (!selection?.isCollapsed || !selection.anchorNode || !field.current) return false;
    const back = event.key === "Backspace";
    const { anchorNode, anchorOffset } = selection;
    let target: Node | null;
    if (anchorNode === field.current) {
      target = field.current.childNodes[back ? anchorOffset - 1 : anchorOffset] ?? null;
    } else {
      const text = anchorNode.textContent ?? "";
      const rest = back ? text.slice(0, anchorOffset) : text.slice(anchorOffset);
      if (rest.replace(/\u200b/g, "") !== "") return false;
      target = back ? anchorNode.previousSibling : anchorNode.nextSibling;
    }
    if (!(target instanceof HTMLElement) || target.dataset.variable === undefined) return false;
    target.remove();
    changed();
    return true;
  };

  return (
    <div className="flex flex-col gap-1.5">
      <div className="relative">
        <div
          ref={field}
          id={id}
          role="textbox"
          contentEditable
          suppressContentEditableWarning
          aria-multiline={multiline}
          aria-labelledby={labelledBy}
          aria-describedby={describedBy}
          aria-invalid={invalid || undefined}
          aria-placeholder={placeholder}
          spellCheck={multiline}
          onInput={changed}
          onBlur={() => {
            remember();
            // Information written by hand becomes a chip too.
            draw(shown.current ?? "");
          }}
          onKeyUp={remember}
          onMouseUp={remember}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.nativeEvent.isComposing) {
              event.preventDefault();
              if (!multiline) return;
              remember();
              insert("\n");
            }
            if ((event.key === "Backspace" || event.key === "Delete") && removeChip(event)) event.preventDefault();
          }}
          onPaste={(event: ClipboardEvent) => {
            event.preventDefault();
            const text = event.clipboardData.getData("text/plain").replace(/\r\n?/g, "\n");
            remember();
            insert(multiline ? text : text.replace(/\s*\n\s*/g, " "));
          }}
          onDrop={(event) => event.preventDefault()}
          className={cn(
            "w-full rounded-lg border border-input bg-transparent px-2.5 py-1.5 text-sm leading-6 break-words whitespace-pre-wrap transition-colors outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 aria-invalid:border-warning dark:bg-input/30",
            multiline ? "max-h-72 min-h-28 overflow-y-auto" : "min-h-9",
          )}
        />
        {empty && placeholder ? (
          <span aria-hidden="true" className="pointer-events-none absolute inset-x-2.5 top-[7px] text-sm leading-6 text-muted-foreground">
            {placeholder}
          </span>
        ) : null}
      </div>
      {options.length > 0 ? (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button
              type="button"
              className="inline-flex items-center gap-1 self-start rounded-md px-1.5 py-0.5 text-xs text-muted-foreground transition-colors outline-none hover:bg-muted hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
            >
              <Plus className="size-3" aria-hidden="true" />
              Pôr uma informação
            </button>
          </DropdownMenuTrigger>
          <DropdownMenuContent className="w-64" 
            onCloseAutoFocus={(e) => {
              if (chosen.current) e.preventDefault();
              chosen.current = false;
            }}
          >
            {options.map((option) => (
              <DropdownMenuItem key={option.key} onSelect={() => {
                  chosen.current = true;
                  // After the menu lets go of the focus, but before it fades out.
                  window.setTimeout(() => insert(writeVariable(option.key, syntax)));
                }}>
                <span className="min-w-0 flex-1 truncate">{option.label}</span>
                {option.hint ? <span className="max-w-28 truncate text-xs text-muted-foreground">{option.hint}</span> : null}
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      ) : null}
    </div>
  );
}
