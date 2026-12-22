import { AnimateIcon } from "@animate-ui/react/icons";

import { House } from "@/components/animate-ui/icons/house";
import { Link } from "@/components/animate-ui/icons/link";
import { Moon } from "@/components/animate-ui/icons/moon";
import { Settings } from "@/components/animate-ui/icons/settings";
import { Sparkles } from "@/components/animate-ui/icons/sparkles";
import { Sun } from "@/components/animate-ui/icons/sun";
import { AnimatedLogoMark, Wordmark } from "@/brand/Logo";
import { Workflow } from "@/components/animate-ui/icons/workflow";
import { Badge } from "@/components/ui/badge";
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarRail,
  useSidebar,
} from "@/components/ui/sidebar";
import { useFolio } from "@/folio/folio";
import { usePreferences } from "@/settings/preferences";
import { toolsByCategory } from "@/tools/registry";
import type { AnimatedIcon } from "@/tools/types";
import { toolView, useNavigation, type ViewId } from "./navigation";

function NavItem({
  view,
  label,
  icon: Icon,
  badge,
}: {
  view: ViewId;
  label: string;
  icon: AnimatedIcon;
  badge?: string;
}) {
  const { view: current, navigate } = useNavigation();
  const { playSound } = useFolio();
  const { setOpenMobile } = useSidebar();
  const active =
    current === view ||
    (view === "flows" && current.startsWith("flow:")) ||
    (view === "agents" && current === "agents:triggers");
  return (
    <SidebarMenuItem>
      <AnimateIcon animateOnHover asChild>
        <SidebarMenuButton
          isActive={active}
          tooltip={label}
          onClick={() => {
            if (!active) playSound("click");
            navigate(view);
            // In a narrow window the sidebar covers the page it just opened.
            setOpenMobile(false);
          }}
        >
          <Icon />
          <span>{label}</span>
          {badge ? (
            <Badge variant="secondary" className="ml-auto h-4.5 px-1.5 text-[10px] font-medium">
              {badge}
            </Badge>
          ) : null}
        </SidebarMenuButton>
      </AnimateIcon>
    </SidebarMenuItem>
  );
}

function ThemeToggle() {
  const { resolvedTheme, setPreference } = usePreferences();
  const { playSound } = useFolio();
  const dark = resolvedTheme === "dark";
  const Icon = dark ? Sun : Moon;
  return (
    <SidebarMenuItem>
      <AnimateIcon animateOnHover asChild>
        <SidebarMenuButton
          tooltip={dark ? "Tema claro" : "Tema escuro"}
          onClick={() => {
            playSound("toggle");
            setPreference("theme", dark ? "light" : "dark");
          }}
        >
          <Icon />
          <span>{dark ? "Tema claro" : "Tema escuro"}</span>
        </SidebarMenuButton>
      </AnimateIcon>
    </SidebarMenuItem>
  );
}

export function AppSidebar() {
  const { navigate } = useNavigation();
  const toolGroups = toolsByCategory();
  return (
    <Sidebar collapsible="icon" variant="sidebar">
      <SidebarHeader>
        <SidebarMenu>
          <SidebarMenuItem>
            <AnimateIcon animateOnHover asChild>
              <SidebarMenuButton
                size="lg"
                onClick={() => navigate("home")}
                tooltip="Folio"
                className="gap-2.5 hover:bg-transparent active:bg-transparent"
              >
                <AnimatedLogoMark size={28} className="size-7!" />
                <Wordmark className="text-xl" />
              </SidebarMenuButton>
            </AnimateIcon>
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarHeader>

      <SidebarContent>
        <SidebarGroup className="py-1.5 group-data-[collapsible=icon]:py-1">
          <SidebarGroupContent>
            <SidebarMenu>
              <NavItem view="home" label="Início" icon={House} />
              <NavItem view="flows" label="Fluxos" icon={Workflow} />
            </SidebarMenu>
          </SidebarGroupContent>
        </SidebarGroup>

        {toolGroups.map((group) => (
          <SidebarGroup key={group.category} className="py-1.5 group-data-[collapsible=icon]:py-1">
            <SidebarGroupLabel>{group.label}</SidebarGroupLabel>
            <SidebarGroupContent>
              <SidebarMenu>
                {group.tools.map((tool) => (
                  <NavItem
                    key={tool.id}
                    view={toolView(tool.id)}
                    label={tool.name}
                    icon={tool.icon}
                    badge={tool.status === "soon" ? "em breve" : undefined}
                  />
                ))}
              </SidebarMenu>
            </SidebarGroupContent>
          </SidebarGroup>
        ))}

        <SidebarGroup className="py-1.5 group-data-[collapsible=icon]:py-1">
          <SidebarGroupLabel>Conectar</SidebarGroupLabel>
          <SidebarGroupContent>
            <SidebarMenu>
              <NavItem view="agents" label="Agentes de IA" icon={Sparkles} />
              <NavItem view="integrations" label="Integrações" icon={Link} />
            </SidebarMenu>
          </SidebarGroupContent>
        </SidebarGroup>
      </SidebarContent>

      <SidebarFooter>
        <SidebarMenu>
          <ThemeToggle />
          <NavItem view="settings" label="Ajustes" icon={Settings} />
        </SidebarMenu>
      </SidebarFooter>
      <SidebarRail />
    </Sidebar>
  );
}
