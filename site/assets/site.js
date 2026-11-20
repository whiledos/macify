// Reveal sections as they scroll in; play the film only while it is on screen; the docs' sidebar follows the reading.
(() => {
  const shown = new IntersectionObserver((entries) => {
    for (const entry of entries) if (entry.isIntersecting) { entry.target.classList.add("in"); shown.unobserve(entry.target); }
  }, { rootMargin: "0px 0px -8% 0px" });
  document.querySelectorAll(".reveal, .rise").forEach((el) => shown.observe(el));
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;

  const film = document.querySelector(".phone video, .film video");
  if (film && !still) {
    new IntersectionObserver(([entry]) => {
      if (entry.isIntersecting) { film.preload = "auto"; film.play().catch(() => {}); } else film.pause();
    }, { threshold: 0.4 }).observe(film);
  }

  // the display in the hero comes up and straightens as the page scrolls, like a product being lifted into view
  const monitor = document.getElementById("monitor");
  if (monitor && !still) {
    const lift = () => {
      const t = Math.min(1, Math.max(0, scrollY / (innerHeight * 0.55)));
      monitor.style.transform = `perspective(1600px) rotateX(${(1 - t) * 14}deg) scale(${0.9 + 0.1 * t})`;
    };
    addEventListener("scroll", lift, { passive: true });
    lift();
  }

  // on the home page the site's bar comes in once the live desktop has scrolled away
  const deskEl = document.querySelector(".desk"), bar = document.querySelector(".home .nav");
  if (deskEl && bar) {
    const show = () => bar.classList.toggle("shown", scrollY > deskEl.offsetHeight - 60);
    addEventListener("scroll", show, { passive: true });
    show();
  }

  // the gallery's arrows move one card at a time
  const rail = document.getElementById("rail");
  document.querySelectorAll(".rail-nav button").forEach((button) => button.addEventListener("click", () => {
    const card = rail.querySelector(".card");
    rail.scrollBy({ left: Number(button.dataset.step) * (card.offsetWidth + 22), behavior: "smooth" });
  }));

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
