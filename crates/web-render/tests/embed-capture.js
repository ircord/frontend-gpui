// Captures YouTube's embedded player for `tests/embed.rs`. Paste it into
// Chrome's DevTools console on the embed page; it downloads `capture.json`
// and returns the fonts and pictures the page loaded, for `res/`.
(async () => {
  const skip = "script,noscript";
  const geom = [...document.querySelectorAll("*")]
    .filter((e) => !e.closest(skip))
    .map((e) => {
      const r = e.getBoundingClientRect();
      const style = getComputedStyle(e);
      return [
        e.tagName.toLowerCase(),
        (e.getAttribute("class") || "").slice(0, 80),
        +r.x.toFixed(2),
        +r.y.toFixed(2),
        +r.width.toFixed(2),
        +r.height.toFixed(2),
        style.display,
        style.visibility,
        e.offsetWidth ?? null,
        e.offsetHeight ?? null,
      ];
    });
  const clone = document.documentElement.cloneNode(true);
  clone.querySelectorAll(skip).forEach((e) => e.remove());
  const sheets = [];
  for (const sheet of document.styleSheets) {
    if (sheet.href) {
      sheets.push({ href: sheet.href, text: await (await fetch(sheet.href)).text() });
    }
  }
  const resources = performance
    .getEntriesByType("resource")
    .map((e) => e.name)
    .filter((u) => /\.(woff2?|ttf|jpe?g|png|webp)(\?|$)/.test(u));
  const capture = {
    url: location.href,
    viewport: [innerWidth, innerHeight],
    html: "<!DOCTYPE html>\n" + clone.outerHTML,
    sheets,
    geom,
  };
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([JSON.stringify(capture)], { type: "application/json" }));
  link.download = "capture.json";
  link.click();
  return resources;
})();
