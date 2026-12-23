// Sorting, filtering and jumping between gaps. The pages read fine without it.
(() => {
  const $ = (id) => document.getElementById(id);
  document.documentElement.classList.add("scripted");

  // Remember a checkbox from page to page, where the browser allows it.
  const remember = (box) => {
    if (!box) return;
    const key = "nacre-" + box.id;
    try {
      box.checked = localStorage.getItem(key) === "1";
      box.addEventListener("change", () => localStorage.setItem(key, box.checked ? "1" : "0"));
    } catch { /* not from disk, in some browsers */ }
  };
  remember($("hide"));
  remember($("gaps"));

  const table = $("files");
  if (table) {
    const body = table.tBodies[0];
    const rows = [...body.rows];
    const heads = [...table.tHead.rows[0].cells];
    const name = (row) => row.cells[0].textContent;
    const none = $("nofiles");

    heads.forEach((th, col) => {
      if (!th.dataset.sort) return;
      const button = document.createElement("button");
      button.type = "button";
      button.append(...th.childNodes);
      th.append(button);
      // the first click puts what needs work first: most untested, or least covered
      const first = th.dataset.sort === "untested" ? "descending" : "ascending";
      button.addEventListener("click", () => {
        const was = th.getAttribute("aria-sort");
        const dir = !was ? first : was === "ascending" ? "descending" : "ascending";
        heads.forEach((h) => h.removeAttribute("aria-sort"));
        th.setAttribute("aria-sort", dir);
        const sign = dir === "ascending" ? 1 : -1;
        const by = col === 0
          ? (a, b) => name(a).localeCompare(name(b))
          : (a, b) => a.cells[col].dataset.v - b.cells[col].dataset.v;
        rows.sort((a, b) => sign * by(a, b) || name(a).localeCompare(name(b)));
        body.append(...rows);
      });
    });

    const find = $("find");
    const filter = () => {
      const words = find.value.toLowerCase().split(/\s+/).filter(Boolean);
      let left = 0;
      for (const row of rows) {
        const n = name(row).toLowerCase();
        row.hidden = !words.every((w) => n.includes(w));
        left += !row.hidden;
      }
      none.hidden = left > 0;
    };
    find.addEventListener("input", filter);
    filter(); // the browser may have kept what was typed
  }

  const gaps = [...document.querySelectorAll(".g")];
  if (gaps.length) {
    const where = $("where");
    let at = -1;
    const go = (i) => {
      if (at >= 0) gaps[at].classList.remove("at");
      at = (i + gaps.length) % gaps.length;
      const line = gaps[at];
      line.classList.add("at");
      line.scrollIntoView({ block: "center" });
      where.value = `Gap ${at + 1} of ${gaps.length}`;
    };
    // Carry on from the gap last visited while it's in view, else from
    // wherever the reader has scrolled to.
    const step = (by) => {
      const y = (el) => el.getBoundingClientRect().top;
      if (at >= 0 && y(gaps[at]) > 0 && y(gaps[at]) < innerHeight) return go(at + by);
      const top = document.querySelector(".top").offsetHeight;
      const below = gaps.findIndex((g) => y(g) >= top);
      go(by > 0 ? (below < 0 ? 0 : below) : (below < 0 ? gaps.length : below) - 1);
    };
    $("next").addEventListener("click", () => step(1));
    $("prev").addEventListener("click", () => step(-1));
    addEventListener("keydown", (e) => {
      if (e.ctrlKey || e.metaKey || e.altKey || e.target.matches("input[type=search]")) return;
      if (e.key === "n") step(1);
      if (e.key === "p") step(-1);
    });
  }

  // Show on the map which lines are in view. It is by line, as the map is:
  // notes and folded pod make the page's own scale different.
  const map = $("minimap");
  if (map) {
    const lines = [...document.querySelectorAll(".l")];
    const total = +map.dataset.lines;
    const view = document.createElement("div");
    view.id = "view";
    map.append(view);
    const number = (el) => +el.id.slice(1);
    let queued = false;
    const draw = () => {
      queued = false;
      const shown = lines.filter((l) => l.offsetParent !== null);
      if (!shown.length) return;
      // first line whose bottom is below y
      const search = (y) => {
        let lo = 0, hi = shown.length - 1;
        while (lo < hi) {
          const mid = (lo + hi) >> 1;
          if (shown[mid].getBoundingClientRect().bottom > y) hi = mid; else lo = mid + 1;
        }
        return number(shown[lo]);
      };
      const from = search(document.querySelector(".top").offsetHeight);
      const to = search(innerHeight);
      // the map ends at the last line of code
      const top = Math.min(from - 1, total);
      view.style.top = `${(100 * top) / total}%`;
      view.style.height = `${(100 * (Math.min(to, total) - top)) / total}%`;
    };
    const queue = () => {
      if (!queued) { queued = true; requestAnimationFrame(draw); }
    };
    addEventListener("scroll", queue, { passive: true });
    addEventListener("resize", queue);
    $("gaps")?.addEventListener("change", queue);
    queue();
  }
})();
