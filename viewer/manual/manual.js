(() => {
  "use strict";
  const byId = id => document.getElementById(id);
  const query = byId("query");
  const results = byId("results");
  const contents = byId("contents");
  const menu = byId("menu");
  const mobile = matchMedia("(max-width: 800px)");
  const hosted = ["http:", "https:"].includes(location.protocol);
  const links = [...contents.querySelectorAll("a")];
  const printIndex = contents.cloneNode(true);
  printIndex.id = "printIndex";
  document.querySelector(".intro").append(printIndex);
  const chapters = links.map(link => {
    const section = byId(link.hash.slice(1));
    const blocks = section.id === "start" ? section.firstElementChild : section;
    const lines = [...blocks.querySelectorAll("h1,h2,h3,p,li,tr,dt,dd,figcaption,pre")];
    return {link, section, lines: lines.map(line => line.innerText.replace(/\s+/g, " ").trim())};
  });

  document.body.classList.add("enhanced");
  for (const id of ["finder", "menu", "print"]) byId(id).hidden = false;
  for (const id of ["directory", "save"]) byId(id).hidden = !hosted;
  byId("print").onclick = () => window.print();

  function toggleMenu(open) {
    document.body.classList.toggle("open", open);
    menu.setAttribute("aria-expanded", String(open));
    if (open) query.focus();
  }
  menu.onclick = () => toggleMenu(!document.body.classList.contains("open"));
  mobile.addEventListener("change", () => toggleMenu(false));
  document.addEventListener("click", event => {
    if (event.target.closest("a")) toggleMenu(false);
  });
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && document.body.classList.contains("open")) {
      toggleMenu(false);
      menu.focus();
    }
  });

  // Search original text, including API spellings, without hiding any chapter.
  query.oninput = () => {
    const term = query.value.trim().toLowerCase();
    results.replaceChildren();
    contents.hidden = !!term;
    results.hidden = !term;
    byId("count").textContent = "";
    if (!term) return;
    for (const {link, lines} of chapters) {
      const match = lines.find(line => line.toLowerCase().includes(term));
      if (!match && !link.textContent.toLowerCase().includes(term)) continue;
      const hit = link.cloneNode(true);
      hit.removeAttribute("aria-current");
      if (match) {
        const start = Math.max(0, match.toLowerCase().indexOf(term) - 34);
        const hint = document.createElement("span");
        hint.textContent = (start ? "…" : "") + match.slice(start, start + 110)
          + (match.length > start + 110 ? "…" : "");
        hit.append(hint);
      }
      results.append(hit);
    }
    const n = results.childElementCount;
    byId("count").textContent = n ? n + (n === 1 ? " section" : " sections") :
      "No matching sections. Try a shorter phrase.";
    byId("sidebar").scrollTop = 0;
  };
  query.onkeydown = event => {
    if (event.key === "Enter") results.firstElementChild?.click();
  };

  let active;
  function markSection() {
    const current = chapters.filter(c => c.section.getBoundingClientRect().top <= 115).pop()
      || chapters[0];
    if (current === active) return;
    active?.link.removeAttribute("aria-current");
    current.link.setAttribute("aria-current", "location");
    active = current;
    if (mobile.matches || contents.hidden) return;
    const bounds = current.link.getBoundingClientRect();
    if (bounds.top < byId("finder").getBoundingClientRect().bottom || bounds.bottom > innerHeight) {
      byId("sidebar").scrollTop += bounds.top - innerHeight / 2;
    }
  }
  window.addEventListener("scroll", markSection, {passive: true});
  markSection();

  for (const block of document.querySelectorAll("pre")) {
    const wrap = document.createElement("div");
    const copy = document.createElement("button");
    wrap.className = "sample";
    copy.textContent = "Copy";
    block.replaceWith(wrap);
    wrap.append(copy, block);
    copy.onclick = async () => {
      try {
        await navigator.clipboard.writeText(block.textContent);
        copy.textContent = "Copied";
      } catch {
        window.getSelection().selectAllChildren(block);
        copy.textContent = "Selected · use your copy shortcut";
      }
      setTimeout(() => { copy.textContent = "Copy"; }, 2300);
    };
  }

  // Start from the shipped document so the download contains no search input
  // or runtime controls. The same script runs from disk without making requests.
  async function localAsset(path) {
    const response = await fetch(path, {mode: "same-origin"});
    if (!response.ok) throw Error("Could not load " + path);
    return response;
  }
  function asDataURL(blob) {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(reader.result);
      reader.onerror = () => reject(reader.error);
      reader.readAsDataURL(blob);
    });
  }
  const save = byId("save");
  save.onclick = async () => {
    save.disabled = true;
    byId("notice").textContent = "";
    try {
      const html = await (await localAsset("index.html")).text();
      const doc = new DOMParser().parseFromString(html, "text/html");
      const style = doc.createElement("style");
      style.textContent = await (await localAsset("manual.css")).text();
      doc.querySelector("link[rel=stylesheet]").replaceWith(style);
      const script = doc.createElement("script");
      script.textContent = await (await localAsset("manual.js")).text();
      doc.querySelector("script[src]").replaceWith(script);
      await Promise.all([...doc.images].map(async img => {
        const response = await localAsset(img.getAttribute("src"));
        img.src = await asDataURL(await response.blob());
      }));
      const file = new Blob(["<!doctype html>\n", doc.documentElement.outerHTML], {type: "text/html"});
      const link = document.createElement("a");
      link.href = URL.createObjectURL(file);
      link.download = "RustMapServer-manual.html";
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 30000);
    } catch {
      byId("notice").textContent = "Could not save the manual. Check the server connection and try again.";
    } finally {
      save.disabled = false;
    }
  };
})();
