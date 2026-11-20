// Reveal sections as they scroll in; play the film only while it is on screen; the docs' sidebar follows the reading.
(() => {
  const shown = new IntersectionObserver((entries) => {
    for (const entry of entries) if (entry.isIntersecting) { entry.target.classList.add("in"); shown.unobserve(entry.target); }
  }, { rootMargin: "0px 0px -8% 0px" });
  document.querySelectorAll(".reveal").forEach((el) => shown.observe(el));

  const film = document.querySelector(".film video");
  if (film && !matchMedia("(prefers-reduced-motion: reduce)").matches) {
    new IntersectionObserver(([entry]) => {
      if (entry.isIntersecting) { film.preload = "auto"; film.play().catch(() => {}); } else film.pause();
    }, { threshold: 0.4 }).observe(film);
  }

  // documentation: highlight the section being read, filter the sidebar, open it on phones
  const side = document.querySelector(".docs aside");
  if (!side) return;
  const links = [...side.querySelectorAll("nav a")];
  const targets = links.map((a) => document.querySelector(a.getAttribute("href"))).filter(Boolean);
  const mark = () => {
    let current = targets[0];
    for (const t of targets) if (t.getBoundingClientRect().top < 120) current = t;
    links.forEach((a) => a.classList.toggle("on", a.getAttribute("href") === `#${current?.id}`));
  };
  addEventListener("scroll", mark, { passive: true });
  mark();
  const search = side.querySelector(".search");
  search?.addEventListener("input", () => {
    const words = search.value.toLowerCase().split(/\s+/).filter(Boolean);
    for (const a of links) {
      const section = document.querySelector(a.getAttribute("href"));
      const hay = `${a.textContent} ${section?.textContent || ""}`.toLowerCase();
      a.style.display = words.every((w) => hay.includes(w)) ? "" : "none";
    }
    side.querySelectorAll("h4").forEach((h) => {
      let el = h.nextElementSibling, any = false;
      while (el && el.tagName === "A") { if (el.style.display !== "none") any = true; el = el.nextElementSibling; }
      h.style.display = any ? "" : "none";
    });
  });
  side.querySelector(".menu-toggle")?.addEventListener("click", () => side.classList.toggle("open"));
  links.forEach((a) => a.addEventListener("click", () => side.classList.remove("open")));
})();
