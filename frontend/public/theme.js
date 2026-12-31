// Runs before the page draws anything, so that a chosen theme does not flash.
// A file of its own because the page allows no script inside it (ADR-58).
(function () {
  // Blocked site data makes the accessor itself throw (#339).
  var v = null;
  try {
    v = localStorage.getItem("hatchdoor.theme");
  } catch (e) {}
  document.documentElement.dataset.theme =
    v === "light" || v === "dark" ? v : "auto";
})();
