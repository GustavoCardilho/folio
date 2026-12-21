import "./styles.css";

import {
  convertFiles,
  getConfig,
  onConversionProgress,
  onNativeFileDrop,
  openInObsidian,
  pickPdfFiles,
  pickVaultFolder,
  saveConfig,
} from "./api.ts";
import { strings } from "./i18n.ts";
import {
  applyProgressEvent,
  clearFinishedRows,
  createInitialState,
  DEFAULT_FOLDER,
  enqueueRows,
  isActiveStatus,
  isFinishedStatus,
  partitionPdfPaths,
  resetRowForRetry,
} from "./state.ts";
import type { AppState, FileRow } from "./types.ts";

let jobCounter = 0;
function nextJobId(): string {
  jobCounter += 1;
  return `job-${Date.now()}-${jobCounter}`;
}

function formatError(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  return String(err);
}

const state: AppState = createInitialState();
const root = document.getElementById("app") as HTMLDivElement;
let pendingConfigSave: Promise<void> | null = null;

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function setNotice(kind: "info" | "error", message: string): void {
  state.notice = { kind, message };
  render();
}

function clearNotice(): void {
  if (state.notice) {
    state.notice = null;
    render();
  }
}

async function handlePickVault(folderOverride?: string): Promise<void> {
  try {
    const selected = await pickVaultFolder(state.config.vault);
    if (!selected) return;

    const folder = (folderOverride ?? state.config.folder).trim() || DEFAULT_FOLDER;
    state.config = await saveConfig({ vault: selected, folder });
    state.notice = null;
    render();
  } catch (err) {
    setNotice("error", `${strings.notices.saveConfigError} ${formatError(err)}`);
  }
}

async function handleFolderChange(newFolder: string): Promise<void> {
  const normalized = newFolder.trim() || DEFAULT_FOLDER;
  if (normalized === state.config.folder) {
    render();
    return;
  }

  if (!state.config.vault) {
    state.config = { ...state.config, folder: normalized };
    render();
    return;
  }

  const saveOp = saveConfig({
    vault: state.config.vault,
    folder: normalized,
  })
    .then((saved) => {
      state.config = saved;
      render();
    })
    .catch((err) => {
      setNotice("error", `${strings.notices.saveConfigError} ${formatError(err)}`);
    })
    .finally(() => {
      if (pendingConfigSave === saveOp) {
        pendingConfigSave = null;
      }
    });

  pendingConfigSave = saveOp;
  await saveOp;
}

async function submitPdfPaths(rawPaths: string[]): Promise<void> {
  if (pendingConfigSave) {
    await pendingConfigSave;
  }
  if (!state.config.vault) return;

  const { pdfs, ignoredCount } = partitionPdfPaths(rawPaths);

  if (pdfs.length === 0) {
    setNotice(
      "info",
      ignoredCount > 0
        ? strings.notices.ignoredNonPdf(ignoredCount)
        : strings.notices.noPdfDropped,
    );
    return;
  }

  state.notice =
    ignoredCount > 0
      ? { kind: "info", message: strings.notices.ignoredNonPdf(ignoredCount) }
      : null;

  const { rows, items } = enqueueRows(state.rows, pdfs, nextJobId);
  state.rows = rows;
  render();

  try {
    await convertFiles({
      files: items,
      keepAlignment: state.options.keepAlignment,
      noImages: state.options.noImages,
      overwrite: state.options.overwrite,
    });
  } catch (err) {
    const msg = formatError(err);
    for (const item of items) {
      state.rows = applyProgressEvent(state.rows, {
        id: item.id,
        source: item.path,
        status: "error",
        note: null,
        title: null,
        figures: null,
        warnings: [],
        error: msg,
      });
    }
    setNotice("error", `${strings.notices.convertError} ${msg}`);
  }
}

async function handleChooseFiles(): Promise<void> {
  try {
    const paths = await pickPdfFiles();
    if (paths.length > 0) {
      await submitPdfPaths(paths);
    }
  } catch (err) {
    setNotice("error", `${strings.notices.convertError} ${formatError(err)}`);
  }
}

async function handleRetryRow(row: FileRow): Promise<void> {
  state.rows = resetRowForRetry(state.rows, row.id);
  render();

  try {
    await convertFiles({
      files: [{ id: row.id, path: row.source }],
      keepAlignment: state.options.keepAlignment,
      noImages: state.options.noImages,
      overwrite: state.options.overwrite,
    });
  } catch (err) {
    const msg = formatError(err);
    state.rows = applyProgressEvent(state.rows, {
      id: row.id,
      source: row.source,
      status: "error",
      note: null,
      title: null,
      figures: null,
      warnings: [],
      error: msg,
    });
    setNotice("error", `${strings.notices.convertError} ${msg}`);
  }
}

async function handleOpenInObsidian(notePath: string): Promise<void> {
  try {
    await openInObsidian(notePath);
  } catch (err) {
    setNotice(
      "error",
      `${strings.notices.openObsidianError} ${formatError(err)}`,
    );
  }
}

function renderNotice(): HTMLElement | null {
  if (!state.notice) return null;

  const banner = el(
    "div",
    state.notice.kind === "error" ? "notice notice-error" : "notice",
  );
  banner.setAttribute("role", state.notice.kind === "error" ? "alert" : "status");

  const text = el("span", undefined, state.notice.message);
  const dismiss = el(
    "button",
    "btn btn-quiet btn-sm",
    strings.notices.dismissButton,
  );
  dismiss.type = "button";
  dismiss.addEventListener("click", clearNotice);

  banner.append(text, dismiss);
  return banner;
}

function renderOnboarding(): HTMLElement {
  const container = el("main", "onboarding");
  const card = el("section", "onboarding-card");

  const brand = el("div", "brand-mark", strings.appName);
  const heading = el("h1", "onboarding-title", strings.onboarding.heading);
  const desc = el("p", "onboarding-desc", strings.onboarding.description);

  const folderField = el("div", "field");
  const folderLabel = el("label", "field-label", strings.onboarding.folderLabel);
  folderLabel.htmlFor = "onboarding-folder";

  const folderInput = el("input", "input");
  folderInput.id = "onboarding-folder";
  folderInput.type = "text";
  folderInput.value = state.config.folder;
  folderInput.placeholder = strings.onboarding.folderPlaceholder;
  folderInput.addEventListener("input", () => {
    state.config.folder = folderInput.value;
  });

  const folderHint = el("p", "field-hint", strings.onboarding.folderHint);
  folderField.append(folderLabel, folderInput, folderHint);

  const actions = el("div", "onboarding-actions");
  const pickBtn = el(
    "button",
    "btn btn-primary",
    strings.onboarding.pickVaultButton,
  );
  pickBtn.type = "button";
  pickBtn.addEventListener("click", () => {
    void handlePickVault(folderInput.value);
  });

  const configHint = el("p", "config-hint", strings.onboarding.configLocationHint);
  actions.append(pickBtn, configHint);

  card.append(brand, heading, desc);
  const notice = renderNotice();
  if (notice) card.append(notice);
  card.append(folderField, actions);
  container.append(card);
  return container;
}

function renderStatusPill(status: FileRow["status"]): HTMLElement {
  const pill = el("span", `status-pill status-${status}`);
  if (status === "converting") {
    const spinner = el("span", "spinner");
    spinner.setAttribute("aria-hidden", "true");
    pill.append(spinner);
  }
  pill.append(document.createTextNode(strings.queue.status[status]));
  return pill;
}

function renderFileRow(row: FileRow): HTMLLIElement {
  const li = el("li", "file-row");

  const main = el("div", "file-row-main");

  const meta = el("div", "file-meta");
  const displayTitle = row.title?.trim() ? row.title : row.fileName;
  const titleEl = el("div", "file-title", displayTitle);
  titleEl.title = row.source;
  meta.append(titleEl);

  const subParts: HTMLElement[] = [];
  if (row.title && row.title.trim() !== row.fileName) {
    const src = el("span", "file-source-name", row.fileName);
    src.title = row.source;
    subParts.push(src);
  }
  if (row.figures !== null) {
    subParts.push(el("span", undefined, strings.queue.figureCount(row.figures)));
  }
  if (row.status === "skipped") {
    subParts.push(el("span", undefined, strings.queue.skippedHint));
  }
  if (subParts.length > 0) {
    const sub = el("div", "file-sub");
    subParts.forEach((part, idx) => {
      if (idx > 0) sub.append(el("span", undefined, "·"));
      sub.append(part);
    });
    meta.append(sub);
  }

  const actions = el("div", "file-actions");
  actions.append(renderStatusPill(row.status));

  if (row.note && (row.status === "written" || row.status === "skipped")) {
    const openBtn = el(
      "button",
      "btn btn-sm",
      strings.queue.openInObsidianButton,
    );
    openBtn.type = "button";
    openBtn.addEventListener("click", () => {
      void handleOpenInObsidian(row.note!);
    });
    actions.append(openBtn);
  }

  if (row.status === "error") {
    const retryBtn = el("button", "btn btn-sm", strings.queue.retryButton);
    retryBtn.type = "button";
    retryBtn.addEventListener("click", () => {
      void handleRetryRow(row);
    });
    actions.append(retryBtn);
  }

  main.append(meta, actions);
  li.append(main);

  if (row.warnings.length > 0) {
    const box = el("div", "row-callout row-warnings");
    box.append(el("div", "row-warnings-title", strings.queue.warningsLabel));
    const ul = el("ul");
    for (const warning of row.warnings) {
      ul.append(el("li", undefined, warning));
    }
    box.append(ul);
    li.append(box);
  }

  if (row.status === "error" && row.error) {
    const errBox = el("div", "row-callout row-error", row.error);
    li.append(errBox);
  }

  return li;
}

function renderOptionToggle(
  id: string,
  label: string,
  checked: boolean,
  onChange: (value: boolean) => void,
): HTMLLabelElement {
  const wrapper = el("label", "toggle");
  wrapper.htmlFor = id;

  const input = el("input");
  input.type = "checkbox";
  input.id = id;
  input.checked = checked;
  input.addEventListener("change", () => {
    onChange(input.checked);
  });

  wrapper.append(input, document.createTextNode(label));
  return wrapper;
}

function renderWorkspace(): HTMLElement {
  const container = el("main", "workspace");

  // Top bar
  const topbar = el("header", "topbar");
  const left = el("div", "topbar-left");
  left.append(el("div", "brand-mark", strings.appName));

  const vaultInfo = el("div", "vault-info");
  vaultInfo.append(el("span", "vault-sep", "/"));
  const vaultPath = el("span", "vault-path", state.config.vault ?? "");
  vaultPath.title = state.config.vault ?? "";
  vaultInfo.append(vaultPath);
  left.append(vaultInfo);

  const right = el("div", "topbar-right");
  const folderWrap = el("label", "folder-inline");
  folderWrap.htmlFor = "workspace-folder";
  folderWrap.append(document.createTextNode(strings.header.folderLabel));

  const folderInput = el("input", "input input-compact");
  folderInput.id = "workspace-folder";
  folderInput.type = "text";
  folderInput.value = state.config.folder;
  folderInput.placeholder = strings.header.folderPlaceholder;
  folderInput.addEventListener("blur", () => {
    void handleFolderChange(folderInput.value);
  });
  folderInput.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") {
      folderInput.blur();
    }
  });
  folderWrap.append(folderInput);

  const changeVaultBtn = el(
    "button",
    "btn btn-sm",
    strings.header.changeVaultButton,
  );
  changeVaultBtn.type = "button";
  changeVaultBtn.addEventListener("click", () => {
    void handlePickVault();
  });

  right.append(folderWrap, changeVaultBtn);
  topbar.append(left, right);
  container.append(topbar);

  const notice = renderNotice();
  if (notice) container.append(notice);

  // Drop zone
  const dropzone = el(
    "section",
    state.isDragging ? "dropzone is-dragging" : "dropzone",
  );
  dropzone.setAttribute("aria-label", strings.dropzone.idleTitle);
  dropzone.append(
    el(
      "h1",
      "dropzone-title",
      state.isDragging
        ? strings.dropzone.activeTitle
        : strings.dropzone.idleTitle,
    ),
    el("p", "dropzone-subtitle", strings.dropzone.subtitle),
  );

  const chooseBtn = el(
    "button",
    "btn btn-primary dropzone-action",
    strings.dropzone.chooseFilesButton,
  );
  chooseBtn.type = "button";
  chooseBtn.addEventListener("click", () => {
    void handleChooseFiles();
  });
  dropzone.append(chooseBtn);
  container.append(dropzone);

  // Options toggles
  const optionsBar = el("section", "options-bar");
  optionsBar.setAttribute("aria-label", strings.options.groupLabel);
  optionsBar.append(
    renderOptionToggle(
      "opt-keep-alignment",
      strings.options.keepAlignment,
      state.options.keepAlignment,
      (v) => {
        state.options.keepAlignment = v;
      },
    ),
    renderOptionToggle(
      "opt-no-images",
      strings.options.noImages,
      state.options.noImages,
      (v) => {
        state.options.noImages = v;
      },
    ),
    renderOptionToggle(
      "opt-overwrite",
      strings.options.overwrite,
      state.options.overwrite,
      (v) => {
        state.options.overwrite = v;
      },
    ),
  );
  container.append(optionsBar);

  // Per-file queue
  if (state.rows.length > 0) {
    const queueSection = el("section", "queue-section");
    queueSection.setAttribute("aria-live", "polite");

    const queueHeader = el("div", "queue-header");
    const activeCount = state.rows.filter((r) =>
      isActiveStatus(r.status),
    ).length;
    const summaryText =
      activeCount > 0
        ? `${strings.queue.fileCount(state.rows.length)} · ${strings.queue.activeCount(activeCount)}`
        : strings.queue.fileCount(state.rows.length);

    queueHeader.append(el("span", "queue-summary", summaryText));

    const hasFinished = state.rows.some((r) => isFinishedStatus(r.status));
    if (hasFinished) {
      const clearBtn = el(
        "button",
        "btn btn-quiet btn-sm",
        strings.queue.clearFinishedButton,
      );
      clearBtn.type = "button";
      clearBtn.addEventListener("click", () => {
        state.rows = clearFinishedRows(state.rows);
        render();
      });
      queueHeader.append(clearBtn);
    }

    const list = el("ul", "file-list");
    for (const row of state.rows) {
      list.append(renderFileRow(row));
    }

    queueSection.append(queueHeader, list);
    container.append(queueSection);
  }

  return container;
}

function render(): void {
  if (state.loading) {
    root.replaceChildren();
    return;
  }

  // Preserve focus when re-rendering while typing in the inline folder input.
  const activeId = document.activeElement?.id;
  const view = state.config.vault ? renderWorkspace() : renderOnboarding();
  root.replaceChildren(view);

  if (activeId === "workspace-folder" || activeId === "onboarding-folder") {
    const input = document.getElementById(activeId) as HTMLInputElement | null;
    if (input) {
      input.focus();
      input.setSelectionRange(input.value.length, input.value.length);
    }
  }
}

async function init(): Promise<void> {
  // Prevent the webview from navigating if a file is dropped outside native handling.
  window.addEventListener("dragover", (ev) => ev.preventDefault());
  window.addEventListener("drop", (ev) => ev.preventDefault());

  try {
    state.config = await getConfig();
  } catch (err) {
    state.notice = {
      kind: "error",
      message: `${strings.notices.loadConfigError} ${formatError(err)}`,
    };
  } finally {
    state.loading = false;
    render();
  }

  await onConversionProgress((event) => {
    state.rows = applyProgressEvent(state.rows, event);
    render();
  });

  await onNativeFileDrop({
    onDragStateChange(dragging) {
      if (!state.config.vault) return;
      if (state.isDragging !== dragging) {
        state.isDragging = dragging;
        render();
      }
    },
    onDrop(paths) {
      if (!state.config.vault) return;
      void submitPdfPaths(paths);
    },
  });
}

void init();
