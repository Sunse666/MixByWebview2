// Browsing: the habits that are not about a particular surface.
//
// The rows follow the browser this one imitates, in its order: what the mouse does, what the
// window says when it takes the whole screen, how much the system is allowed to decide, and
// finally which programs a page may hand a link to.
import { t } from "../../../i18n.js";
import { row, switchEl, selectField } from "../ui.js";

// The codes both engines accept, with "zh" kept as the stored default: it is what settings
// already hold, and the translate command maps it to zh-Hans on the way out.
const TRANSLATE_TARGETS = [
  ["zh", "Simplified Chinese"],
  ["zh-Hant", "Traditional Chinese"],
  ["en", "English"],
  ["ja", "Japanese"],
  ["ko", "Korean"],
  ["fr", "French"],
  ["de", "German"],
  ["es", "Spanish"],
  ["ru", "Russian"],
  ["pt", "Portuguese"],
  ["it", "Italian"],
  ["ar", "Arabic"],
];

export function buildBrowsing({ settings, invoke }) {
  const save = (patch) => invoke("settings_set", { patch }).catch(() => {});

  const head = document.createElement("h2");
  head.textContent = t("Browsing");
  head.style.margin = "18px 0 10px";

  const card = document.createElement("div");
  card.className = "card";
  card.style.maxWidth = "720px";

  /// A switch bound to one boolean setting.
  const switchRow = (label, key) =>
    row(label, "", switchEl(Boolean(settings[key]), (on) => save({ [key]: on })));

  // --- eye comfort --------------------------------------------------------
  // A colour picker beside the switch rather than in its own row: the tint and whether it is
  // applied are one decision, and a page tinted with a colour nobody chose is worse than no
  // tint at all. The swatch is a native colour input, so it opens the system picker.
  const tint = document.createElement("input");
  tint.type = "color";
  tint.className = "swatch";
  tint.value = settings.eye_comfort_color || "#C7EDCC";
  tint.addEventListener("change", () => save({ eye_comfort_color: tint.value }));

  const eyeBox = document.createElement("input");
  eyeBox.type = "checkbox";
  eyeBox.checked = Boolean(settings.eye_comfort);
  eyeBox.addEventListener("change", async () => {
    tint.disabled = !eyeBox.checked;
    await save({ eye_comfort: eyeBox.checked });
  });
  tint.disabled = !eyeBox.checked;

  const eyeLabel = document.createElement("span");
  eyeLabel.textContent = t("Tint the pages");
  const eyeRow = document.createElement("div");
  eyeRow.className = "row-inline";
  eyeRow.append(eyeBox, eyeLabel, tint);

  // --- external protocols ------------------------------------------------
  // One field, because the list is long and read as one sentence: the schemes a page may
  // pass to the system without a prompt. Everything not named here asks first, which is the
  // safe direction - a site cannot launch a program by naming a scheme nobody listed.
  const schemes = document.createElement("input");
  schemes.className = "hex";
  schemes.style.width = "100%";
  schemes.placeholder = "magnet, ed2k, thunder, …";
  schemes.value = settings.external_schemes || "";
  schemes.addEventListener("change", () =>
    save({ external_schemes: schemes.value.trim() }),
  );
  const schemesBlock = document.createElement("div");
  schemesBlock.className = "field-block";
  schemesBlock.append(schemes);

  // --- translation target --------------------------------------------------
  // A code typed into settings.json by hand must stay visible instead of silently showing
  // the first option as if it had been chosen.
  const currentTarget = settings.translate_to || "zh";
  const targetOptions = TRANSLATE_TARGETS.some(([value]) => value === currentTarget)
    ? TRANSLATE_TARGETS
    : [...TRANSLATE_TARGETS, [currentTarget, currentTarget]];
  const targetField = selectField(invoke, targetOptions, currentTarget, "translate_to");

  card.append(
    switchRow("Autoscroll with the middle button", "autoscroll"),
    // Not offered as a switch. Pasting on a middle click needs the clipboard read from inside
    // the page, and the command that reads it is deliberately reachable only from the app's
    // own pages: a page that could read the clipboard could read it whenever it liked, not
    // only when the reader pressed something. The row says what it would take instead of
    // offering a switch that would do nothing.
    row(
      t("A middle click pastes"),
      t("Not available: a page cannot read the clipboard without asking"),
      (() => {
        const note = document.createElement("span");
        note.className = "card-note";
        note.textContent = t("Not available");
        return note;
      })(),
    ),
    switchRow("Copy the selection as soon as it is made", "copy_on_select"),
    switchRow("Say so when a page goes fullscreen", "fullscreen_hint"),
    // The button lives in the page, not on the strip, and that is the only shape this can
    // take: picture-in-picture may only start inside a trusted click, and a click on the strip
    // belongs to a different webview - the engine refuses it. A button injected into the page
    // is clicked inside the page, so the engine allows it.
    switchRow("A button on a playing video opens picture-in-picture", "video_pip_button"),
    // Space, the arrows, m and f: the keys a desktop player has always had, and the ones a
    // browser does not add. Only while the pointer is on a video or it holds the keyboard -
    // every one of those keys belongs to the page everywhere else.
    switchRow("Space pauses, the arrows seek and m mutes", "video_keys"),
    switchRow("Say so when a video goes into picture-in-picture", "video_popup_hint"),
    // Not offered, and not because of a missing call: the small window is drawn by the
    // platform, outside every window this process owns, so its position cannot be read or set.
    row(
      t("Put the video window back where it was left"),
      t("Not available: picture-in-picture is drawn by the system"),
      (() => {
        const note = document.createElement("span");
        note.className = "card-note";
        note.textContent = t("Not available");
        return note;
      })(),
    ),
    row(
      t("Draw everything at 96 dpi"),
      t("Ignores the display's scaling; applies after a restart"),
      switchEl(Boolean(settings.ignore_system_dpi), (on) => save({ ignore_system_dpi: on })),
    ),
    eyeRow,
    row(
      t("Translate pages into"),
      t("Used by page translation and the selected-text bubble"),
      targetField,
    ),
    row(
      t("Fall back to MyMemory when translation fails"),
      t("Sends the text to a second translation service; off keeps translation at Microsoft only"),
      switchEl(settings.translate_fallback !== false, (on) => save({ translate_fallback: on })),
    ),
    row(
      t("Schemes a page may open without asking"),
      t("Separated by a comma, a semicolon or a space"),
    ),
    schemesBlock,
  );

  return [head, card];
}
