// Performance: memory saving and tab freezing.
import { t } from "../../../i18n.js";
import { row, toggle, switchEl } from "../ui.js";

export function buildPerformance({ settings, invoke }) {
  const perfHead = document.createElement("h2");
  perfHead.textContent = t("Performance");
  perfHead.style.margin = "18px 0 10px";

  const perfCard = document.createElement("div");
  perfCard.className = "card";
  perfCard.style.maxWidth = "720px";

  const perfSwitch = switchEl(settings.memory_saver !== false, async (next) => {
    const saved = await invoke("settings_set", { patch: { memory_saver: next } }).catch(() => undefined);
    if (saved !== undefined) liveInput.disabled = !next;
    return saved !== undefined;
  });

  const liveInput = document.createElement("input");
  liveInput.type = "range";
  liveInput.min = "2";
  liveInput.max = "40";
  liveInput.value = String(settings.max_live_tabs ?? 12);
  liveInput.style.width = "220px";
  liveInput.disabled = settings.memory_saver === false;
  const liveValue = document.createElement("span");
  liveValue.className = "card-note";
  liveValue.textContent = liveInput.value;
  liveInput.addEventListener("input", () => {
    liveValue.textContent = liveInput.value;
  });
  let currentLive = Number(settings.max_live_tabs ?? 12);
  liveInput.addEventListener("change", async () => {
    const next = Number(liveInput.value);
    const stored = await invoke("settings_set", { patch: { max_live_tabs: next } }).catch(
      () => undefined,
    );
    if (stored === undefined) {
      liveInput.value = String(currentLive);
      liveValue.textContent = String(currentLive);
    } else {
      currentLive = next;
    }
  });
  const liveHolder = document.createElement("div");
  liveHolder.style.display = "flex";
  liveHolder.style.gap = "10px";
  liveHolder.style.alignItems = "center";
  liveHolder.append(liveInput, liveValue);

  const keepAlive = document.createElement("input");
  keepAlive.className = "hex";
  keepAlive.style.width = "320px";
  keepAlive.placeholder = "bilibili.com, mail.google.com";
  keepAlive.value = settings.keep_alive_hosts || "";
  let currentKeepAlive = keepAlive.value;
  keepAlive.addEventListener("change", async () => {
    const stored = await invoke("settings_set", {
      patch: { keep_alive_hosts: keepAlive.value },
    }).catch(() => undefined);
    if (stored === undefined) keepAlive.value = currentKeepAlive;
    else currentKeepAlive = keepAlive.value;
  });

  const markSwitch = switchEl(settings.mark_suspended !== false, async (next) => {
    const saved = await invoke("settings_set", { patch: { mark_suspended: next } }).catch(() => undefined);
    return saved !== undefined;
  });

  const freezeSwitch = switchEl(settings.freeze_background !== false, async (next) => {
    const saved = await invoke("settings_set", { patch: { freeze_background: next } }).catch(() => undefined);
    return saved !== undefined;
  });

  perfCard.append(
    row(
      t("Memory saver"),
      t("Tabs beyond the limit are suspended and reload when selected"),
      perfSwitch,
    ),
    row(t("Keep this many tabs live"), "", liveHolder),
    row(t("Never suspend these sites"), t("Comma separated hosts"), keepAlive),
    row(t("Mark suspended tabs"), t("Dashed border and grey icon"), markSwitch),
    row(
      t("Freeze background tabs"),
      t("Stops timers and animations in tabs you are not looking at; tabs playing sound are left alone"),
      freezeSwitch,
    ),
  );

  return [perfHead, perfCard];
}
