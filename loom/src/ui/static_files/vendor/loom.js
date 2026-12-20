/*
 * Loom's own script for the timeline.
 */

/**
 * Places the new or changed entries waiting in `holder`, where the event stream adds
 * each one wrapped in its day and its month (see `events`), where they
 * belong in the timeline, newest first. Entries arriving close together can
 * all be waiting by the time this runs (htmx calls it after a short delay),
 * so it takes them all, in the order they came. Each one goes:
 *
 * - if its day is on the page, the card goes before the first card in it
 *   with an earlier (or the same) time, or at the end of the day;
 * - else, if its month is, the day goes before the first earlier day in it,
 *   or at the end of the month;
 * - else, the month goes before the first earlier month, or at the end of
 *   the timeline (before the button loading older months, if any).
 *
 * The timeline loads older months as it scrolls, whole months at a time.
 * While some are still to load, an entry dated before the oldest month
 * loaded isn't placed: it comes with its month, when that loads (placing it
 * now would show it twice then). A changed entry moved there just loses its
 * old card.
 *
 * Everything compares as text: the ids hold ISO dates (`day-2026-08-02`,
 * `month-2026-08`), and the cards' times are all in UTC, in the same format
 * (`2026-08-02T13:15:30Z`).
 */
function placeEntry(holder) {
  // All out of the holder first: their ids would be found instead of the
  // page's, and whatever isn't moved into the page is dropped with them.
  const months = [...holder.querySelectorAll(":scope > .month")];
  holder.replaceChildren();
  for (const month of months) {
    placeOne(month);
  }
}

/**
 * Places one new entry, in `month` (only its day, and itself in it). What
 * moves is set up by htmx right away: an entry that came in during another's
 * delay may not be yet (doing it twice is harmless).
 */
function placeOne(month) {
  const day = month.querySelector(".day");
  const card = day.querySelector(".entry");
  // A changed entry: its old card goes, wherever it was. A day or month
  // left empty is hidden by CSS.
  document.getElementById(card.id)?.remove();

  const pageDay = document.getElementById(day.id);
  if (pageDay) {
    const time = cardTime(card);
    const next = [...pageDay.querySelectorAll(":scope > .entry")].find(
      (other) => cardTime(other) <= time,
    );
    pageDay.insertBefore(card, next ?? null);
    htmx.process(card);
    return;
  }
  const pageMonth = document.getElementById(month.id);
  if (pageMonth) {
    const days = pageMonth.querySelector(".days");
    const next = [...days.querySelectorAll(":scope > .day")].find(
      (other) => other.id < day.id,
    );
    days.insertBefore(day, next ?? null);
    htmx.process(day);
    return;
  }
  const timeline = document.getElementById("timeline");
  const months = [...timeline.querySelectorAll(":scope > .month")];
  const older = timeline.querySelector(":scope > .load-older");
  const oldest = months.at(-1);
  if (older && oldest && month.id < oldest.id) {
    return; // Not loaded yet: it comes with its month.
  }
  const next = months.find((other) => other.id < month.id);
  timeline.insertBefore(month, next ?? older);
  htmx.process(month);
}

/** A card's time, as in its `<time>` element's `datetime`. */
function cardTime(card) {
  return card.querySelector(".entry-meta time").getAttribute("datetime");
}
