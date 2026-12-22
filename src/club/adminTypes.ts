import { apiErrorMessage, t } from "../i18n/index";
import { api, extractApiError } from "./adminCommon";
import { invalidateTabCache } from "./adminTabCache";

export interface AdminTypesController {
  refresh: () => Promise<void>;
}

export function mountAdminTypes(): AdminTypesController {
  const list = document.querySelector<HTMLUListElement>("#list")!;
  const code = document.querySelector<HTMLInputElement>("#code")!;
  const form = document.querySelector<HTMLFormElement>("#form")!;
  const statusEl = document.querySelector<HTMLParagraphElement>("#types-status")!;

  function clearStatus(): void {
    statusEl.hidden = true;
    statusEl.textContent = "";
    statusEl.classList.remove("status-error", "status-ok");
    statusEl.removeAttribute("role");
    statusEl.setAttribute("aria-live", "polite");
  }

  function showError(message: string): void {
    statusEl.hidden = false;
    statusEl.textContent = message;
    statusEl.classList.remove("status-ok");
    statusEl.classList.add("status-error");
    statusEl.setAttribute("role", "alert");
    statusEl.setAttribute("aria-live", "assertive");
  }

  async function refresh(): Promise<void> {
    const data = await api<{ types: { id: string; code: string }[] }>("/api/admin/aircraft-types");
    if (data.types.length === 0) {
      const empty = document.createElement("li");
      empty.className = "muted";
      empty.textContent = t("admin.types.empty");
      list.replaceChildren(empty);
      return;
    }
    list.replaceChildren(
      ...data.types.map((item) => {
        const li = document.createElement("li");
        li.className = "admin-row";
        const span = document.createElement("span");
        span.className = "admin-row-text";
        span.textContent = item.code;
        li.appendChild(span);
        return li;
      }),
    );
  }

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    clearStatus();
    try {
      const res = await fetch("/api/admin/aircraft-types", {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ code: code.value.trim() }),
      });
      if (!res.ok) {
        const raw = await extractApiError(res);
        showError(raw ? apiErrorMessage(raw) : t("admin.types.saveFailed"));
        return;
      }
      code.value = "";
      invalidateTabCache("types");
      invalidateTabCache("tails");
      await refresh();
    } catch {
      showError(t("admin.types.saveFailed"));
    }
  });

  return { refresh };
}
