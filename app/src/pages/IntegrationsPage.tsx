import { useEffect, useRef, useState } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";

import { pickVaultFolder } from "@/api";
import { useConfig } from "@/app/config";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { SavedBadge, useSavedConfirmation } from "@/components/SavedBadge";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { useFolio } from "@/folio/folio";
import { usePreferences } from "@/settings/preferences";
import { PageLayout, PageSection, PropertyRow } from "./PageLayout";

/** Joins the output root and the subfolder for display, with the root's own separator. */
function destinationPath(vault: string, folder: string): string {
  const sep = vault.includes("\\") && !vault.includes("/") ? "\\" : "/";
  return `${vault.replace(/[\\/]+$/, "")}${sep}${folder}`;
}

function DestinationSection() {
  const { config, loading, update } = useConfig();
  const { say, playSound } = useFolio();
  const [folder, setFolder] = useState(config.folder);
  const [picking, setPicking] = useState(false);
  const vaultConfirm = useSavedConfirmation();
  const folderConfirm = useSavedConfirmation();
  // Escape cancels the edit: the blur it triggers must not save.
  const cancelEdit = useRef(false);

  // Follow the saved value (initial load, or a save that normalized it).
  useEffect(() => setFolder(config.folder), [config.folder]);

  async function chooseFolder() {
    playSound("click");
    setPicking(true);
    try {
      const picked = await pickVaultFolder(config.vault);
      if (!picked) return;
      const saved = await update({ ...config, vault: picked });
      if (saved) {
        vaultConfirm.markSaved();
        say({ tone: "success", text: "Pronto! Vou salvar tudo nessa pasta." });
      }
    } catch (err) {
      say({
        tone: "error",
        text: "Não consegui abrir o seletor de pastas.",
        detail: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setPicking(false);
    }
  }

  async function saveFolder() {
    const next = folder.trim();
    if (cancelEdit.current || next === config.folder) {
      cancelEdit.current = false;
      setFolder(config.folder);
      return;
    }
    const saved = await update({ ...config, folder: next });
    if (saved) {
      folderConfirm.markSaved();
      say({ tone: "success", text: `Subpasta salva: ${saved.folder}` });
    } else setFolder(config.folder);
  }

  return (
    <PageSection
      title="Pasta de destino"
      description="Onde eu guardo os arquivos que crio para você. Qualquer pasta serve."
    >
      <PropertyRow label="Pasta">
        <span
          className={
            config.vault
              ? "min-w-0 flex-1 truncate font-mono text-[13px]"
              : "min-w-0 flex-1 text-sm text-muted-foreground italic"
          }
          title={config.vault ? destinationPath(config.vault, config.folder) : undefined}
        >
          {loading
            ? "Carregando…"
            : config.vault
              ? destinationPath(config.vault, config.folder)
              : "Nenhuma pasta escolhida ainda"}
        </span>
        <AnimateIcon animateOnHover asChild>
          <Button
            variant={config.vault ? "outline" : "default"}
            size="sm"
            className="shrink-0"
            disabled={picking}
            onClick={chooseFolder}
          >
            <FolderOpen />
            {config.vault ? "Trocar pasta" : "Escolher pasta"}
          </Button>
        </AnimateIcon>
        <SavedBadge visible={vaultConfirm.saved} />
      </PropertyRow>
      <PropertyRow label="Subpasta" hint="Criada dentro da pasta, se não existir.">
        <Input
          value={folder}
          onChange={(e) => setFolder(e.target.value)}
          onBlur={saveFolder}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            if (e.key === "Escape") {
              cancelEdit.current = true;
              e.currentTarget.blur();
            }
          }}
          spellCheck={false}
          aria-label="Subpasta"
          className="max-w-72 font-mono text-[13px]"
        />
        <SavedBadge visible={folderConfirm.saved} />
      </PropertyRow>
      <p className="mt-3 text-xs text-muted-foreground">
        Salvo em <code className="font-mono">~/.config/folio/config.toml</code> (compartilhado com a
        CLI).
      </p>
    </PageSection>
  );
}

/** Obsidian's purple, used only on this card. */
const OBSIDIAN = "oklch(0.56 0.2 295)";

function ObsidianMark() {
  return (
    <svg viewBox="0 0 24 24" className="size-5" aria-hidden="true">
      <path
        d="M8.5 2.5 16 5l3 6.5-2.5 7.5L11 21.5 5.5 17 4 10.5z"
        fill="currentColor"
        opacity="0.9"
      />
      <path d="M8.5 2.5 11 21.5M16 5l-5 16.5M4 10.5l15 1" stroke="white" strokeOpacity="0.35" fill="none" />
    </svg>
  );
}

function ObsidianSection() {
  const { preferences, setPreference } = usePreferences();
  const { say, playSound } = useFolio();
  const enabled = preferences.obsidianEnabled;
  const obsidianConfirm = useSavedConfirmation();

  return (
    <PageSection title="Obsidian">
      <div
        className="relative overflow-hidden rounded-xl border bg-card p-5 transition-colors duration-200"
        style={{ borderColor: enabled ? `color-mix(in oklch, ${OBSIDIAN} 35%, transparent)` : undefined }}
      >
        <div
          aria-hidden="true"
          className="pointer-events-none absolute inset-y-0 left-0 w-1 transition-opacity duration-200"
          style={{ background: OBSIDIAN, opacity: enabled ? 1 : 0.25 }}
        />
        <div className="flex items-start gap-4">
          <span
            className="flex size-10 shrink-0 items-center justify-center rounded-lg"
            style={{ color: OBSIDIAN, background: `color-mix(in oklch, ${OBSIDIAN} 12%, transparent)` }}
          >
            <ObsidianMark />
          </span>
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2">
              <label htmlFor="obsidian-switch" className="font-medium">
                Integração com o Obsidian
              </label>
              {enabled ? (
                <Badge variant="secondary" className="text-[10px]">
                  ligada
                </Badge>
              ) : null}
              <SavedBadge visible={obsidianConfirm.saved} />
            </div>
            <p className="mt-1 text-sm text-muted-foreground">
              É opcional: você já lê suas notas aqui no Folio. Com ela ligada, as notas ganham um botão{" "}
              <strong>Abrir no Obsidian</strong>, que funciona melhor se a pasta de destino for um cofre.
            </p>
          </div>
          <Switch
            id="obsidian-switch"
            checked={enabled}
            onCheckedChange={(on) => {
              setPreference("obsidianEnabled", on);
              obsidianConfirm.markSaved();
              playSound("toggle");
              say({
                tone: "success",
                text: on ? "Obsidian conectado!" : "Ok, deixei o Obsidian de lado.",
                sound: false,
              });
            }}
            style={{ backgroundColor: enabled ? OBSIDIAN : undefined }}
            className="mt-0.5"
          />
        </div>
      </div>
    </PageSection>
  );
}

const UPCOMING = [
  { name: "Google Drive", emoji: "🗂️" },
  { name: "Notion", emoji: "📝" },
  { name: "Dropbox", emoji: "📦" },
];

function UpcomingSection() {
  return (
    <PageSection title="Em breve" description="Mais lugares para mandar seus arquivos.">
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
        {UPCOMING.map((item) => (
          <div
            key={item.name}
            className="flex items-center gap-3 rounded-xl border border-dashed px-4 py-3 text-muted-foreground"
          >
            <span className="text-xl grayscale" aria-hidden="true">
              {item.emoji}
            </span>
            <span className="text-sm">{item.name}</span>
          </div>
        ))}
      </div>
    </PageSection>
  );
}

export function IntegrationsPage() {
  return (
    <PageLayout
      icon="🔌"
      title="Integrações"
      description="Escolha para onde vão seus arquivos e conecte o Folio aos apps que você usa."
    >
      <DestinationSection />
      <ObsidianSection />
      <UpcomingSection />
    </PageLayout>
  );
}
