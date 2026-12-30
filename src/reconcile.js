// Brings a list's children in line with its items without rebuilding it.
//
// A list repainted on every progress tick throws away the element a click started on, and
// the click never arrives: a download reports several times a second, so Pause, Cancel and
// Open in a list that was rebuilt each time were presses that did nothing. Rows are made
// once per key and updated in place here, and moved only when the order changed.

/**
 * @param {Element} container whose children are the rows
 * @param {Map} rows key -> record with an `el`; kept across calls, emptied as keys go
 * @param {Array} items in the order they should appear
 * @param {(item) => string|number} keyOf
 * @param {(item) => {el: Element}} create makes the record for a key it has not seen
 * @param {(record, item) => void} update brings the record in line with the item
 */
export function reconcile(container, rows, items, keyOf, create, update) {
  const keep = new Set();
  let slot = 0;
  for (const item of items) {
    const key = keyOf(item);
    keep.add(key);
    let record = rows.get(key);
    if (!record) {
      record = create(item);
      rows.set(key, record);
    }
    update(record, item);
    const at = container.children[slot];
    if (at !== record.el) {
      if (at) container.insertBefore(record.el, at);
      else container.append(record.el);
    }
    slot += 1;
  }
  for (const [key, record] of rows) {
    if (keep.has(key)) continue;
    record.el.remove();
    rows.delete(key);
  }
}

/** Sets text only when it differs, so an unchanged row costs no DOM work at all. */
export function setText(element, value) {
  if (element.textContent !== value) element.textContent = value;
}
