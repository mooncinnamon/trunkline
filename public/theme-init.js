// Applies the saved theme before the first paint (see src/lib/prefs.ts).
(function () {
  var t = "system";
  try {
    t = JSON.parse(localStorage.getItem("prefs") || "{}").theme || "system";
  } catch (e) {}
  if (t === "system") t = matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  document.documentElement.dataset.theme = t;
})();
