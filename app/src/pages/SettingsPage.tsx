import { useRef, type ReactNode } from "react";
import { Monitor } from "lucide-react";
import { AnimateIcon } from "@animate-ui/react/icons";

import { LogoMark, Wordmark } from "@/brand/Logo";
import { Moon } from "@/components/animate-ui/icons/moon";
import { Sparkles } from "@/components/animate-ui/icons/sparkles";
import { Sun } from "@/components/animate-ui/icons/sun";
import { Volume2 } from "@/components/animate-ui/icons/volume-2";
import { SavedBadge, useSavedConfirmation } from "@/components/SavedBadge";
import { Button } from "@/components/ui/button";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { useFolio, type SayInput } from "@/folio/folio";
import { playNamedSound } from "@/folio/sounds";
import { usePreferences, type ThemePreference } from "@/settings/preferences";
import packageJson from "../../package.json";
import { pickDifferent } from "./greeting";
import { PageLayout, PageSection, PropertyRow } from "./PageLayout";

const APP_VERSION: string = packageJson.version;

const THEMES: { value: ThemePreference; label: string; icon: ReactNode }[] = [
  { value: "system", label: "Sistema", icon: <Monitor /> },
  { value: "light", label: "Claro", icon: <Sun /> },
  { value: "dark", label: "Escuro", icon: <Moon /> },
];

/** What Folio says when asked to show off. */
const FOLIO_LINES: SayInput[] = [
  { tone: "celebrate", text: "Oi! Tô aqui, firme e forte. 📄✨" },
  { tone: "info", text: "Sabia que eu leio PDFs mais rápido do que você abre um café? ☕" },
  { tone: "success", text: "Teste concluído: som ok, bolha ok, carisma ok." },
  { tone: "celebrate", text: "Se eu tivesse mãos, eu batia palmas agora. 👏" },
  { tone: "info", text: "Dica: arraste PDFs direto para a janela que eu cuido do resto." },
  { tone: "warning", text: "Alerta de fofura detectado. Nada a fazer, só aproveitar." },
];

function AppearanceSection() {
  const { preferences, setPreference } = usePreferences();
  const { playSound } = useFolio();
  const themeConfirm = useSavedConfirmation();

  return (
    <PageSection title="Aparência">
      <PropertyRow label="Tema">
        <ToggleGroup
          type="single"
          value={preferences.theme}
          onValueChange={(value) => {
            if (!value) return; // clicking the selected item keeps it selected
            playSound("toggle");
            setPreference("theme", value as ThemePreference);
            themeConfirm.markSaved();
          }}
          spacing={1}
          aria-label="Tema"
          className="rounded-lg border bg-muted/60 p-0.5"
        >
          {THEMES.map((theme) => (
            <AnimateIcon key={theme.value} animateOnHover asChild>
              <ToggleGroupItem
                value={theme.value}
                className="gap-1.5 px-3 text-muted-foreground hover:bg-transparent data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
              >
                {theme.icon}
                {theme.label}
              </ToggleGroupItem>
            </AnimateIcon>
          ))}
        </ToggleGroup>
        <SavedBadge visible={themeConfirm.saved} />
      </PropertyRow>
    </PageSection>
  );
}

function SoundSection() {
  const { preferences, setPreference } = usePreferences();
  const { playSound } = useFolio();
  const { soundsEnabled, soundVolume } = preferences;
  const soundsConfirm = useSavedConfirmation();
  const volumeConfirm = useSavedConfirmation();

  return (
    <PageSection title="Sons">
      <PropertyRow label={<label htmlFor="sounds-switch">Efeitos sonoros</label>} hint="Cliques, avisos e comemorações.">
        <Switch
          id="sounds-switch"
          checked={soundsEnabled}
          onCheckedChange={(on) => {
            setPreference("soundsEnabled", on);
            soundsConfirm.markSaved();
            // Preferences reach `playSound` on the next render, so play directly.
            if (on) playNamedSound("toggle", soundVolume);
          }}
        />
        <SavedBadge visible={soundsConfirm.saved} />
      </PropertyRow>
      <PropertyRow label="Volume">
        <AnimateIcon animateOnHover asChild>
          <span className="flex w-full max-w-80 items-center gap-3">
            <Volume2 size={16} className="shrink-0 text-muted-foreground" />
            <Slider
              aria-label="Volume"
              min={0}
              max={100}
              step={1}
              disabled={!soundsEnabled}
              value={[Math.round(soundVolume * 100)]}
              onValueChange={([value]) => setPreference("soundVolume", value / 100)}
              onValueCommit={() => {
                playSound("click");
                volumeConfirm.markSaved();
              }}
            />
            <span className="w-9 shrink-0 text-right text-xs text-muted-foreground tabular-nums">
              {Math.round(soundVolume * 100)}%
            </span>
          </span>
        </AnimateIcon>
        <SavedBadge visible={volumeConfirm.saved} />
      </PropertyRow>
    </PageSection>
  );
}

function FolioSection() {
  const { say } = useFolio();
  const last = useRef<SayInput | undefined>(undefined);

  return (
    <PageSection title="Folio">
      <PropertyRow label="Testar o Folio" hint="Para ver as bolhas e ouvir os sons.">
        <AnimateIcon animateOnHover asChild>
          <Button
            variant="outline"
            onClick={() => {
              const line = pickDifferent(FOLIO_LINES, last.current);
              last.current = line;
              say(line);
            }}
          >
            <Sparkles />
            Diga alguma coisa
          </Button>
        </AnimateIcon>
      </PropertyRow>
    </PageSection>
  );
}

function AboutSection() {
  return (
    <PageSection title="Sobre">
      <div className="flex items-start gap-4 rounded-xl border bg-card p-5">
        <LogoMark size={40} />
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex items-baseline gap-2">
            <Wordmark />
            <span className="text-xs text-muted-foreground tabular-nums">versão {APP_VERSION}</span>
          </div>
          <p className="text-sm text-muted-foreground">
            Um canivete suíço para PDFs, feito com carinho. Seus arquivos nunca saem do seu computador.
          </p>
          <p className="pt-1 text-xs text-muted-foreground select-text">
            Código aberto (AGPL-3.0) em{" "}
            <span className="font-mono text-foreground/80">github.com/GustavoCardilho/folio</span>
          </p>
        </div>
      </div>
    </PageSection>
  );
}

export function SettingsPage() {
  return (
    <PageLayout icon="⚙️" title="Ajustes" description="Deixe o Folio do seu jeito.">
      <AppearanceSection />
      <SoundSection />
      <FolioSection />
      <AboutSection />
    </PageLayout>
  );
}
