(() => {
  const { fetchJson, fmtTime, el, svg, statusLabel } = window.RM;
  const $ = (id) => document.getElementById(id);
  const state = {
    data: null,
    changes: null,
    latest: null,
    tags: new Set(),
    query: "",
    showCosts: false,
    showDiscovered: true,
    showChanges: true,
  };
  let wrap, root, viewport, W = 1600, H = 1000;
  let view = { k: 1, x: 0, y: 0 }, userZoom = false;
  let tipPinned = false, tipEl;
  let pinnedTips = [];
  let tipZ = 20;
  let nodes = new Map(), links = new Map();
  let linkGroups = new Map(), lineByKey = new Map();
  let draggingNode = null;
  let initialPositions = new Map();
  const mobileQuery = window.matchMedia("(max-width: 760px), (max-height: 500px)");
  const isMobile = () => mobileQuery.matches;
  const pointers = new Map();
  let pinch = null;
  let suppressTap = false;
  let lastTap = null;

  init();

  async function init() {
    wrap = $("map-wrap");
    tipEl = $("tooltip");
    try {
      state.data = await fetchJson("data.json");
    } catch (e) {
      showError(e);
      return;
    }
    W = state.data.canvas[0];
    H = state.data.canvas[1];
    initialPositions = new Map(
      state.data.nodes.map((n) => [n.id, n.position ? [...n.position] : null]),
    );
    if (state.data.changes_available) {
      try {
        state.changes = await fetchJson("changes.json");
        state.latest = (state.changes.runs || []).filter((r) => !r.baseline).at(-1) || null;
      } catch (e) {
        console.warn(e);
      }
    }
    if (state.latest) $("changes-link").hidden = false;
    else $("changes-toggle-wrap").hidden = true;
    document.title = `${state.data.title} — map`;
    $("title").textContent = state.data.title;
    renderMeta();
    renderWarnings();
    buildTags();
    bindControls();
    render();
    fitView();
    window.addEventListener("resize", () => {
      if (!userZoom) fitView();
    });
    mobileQuery.addEventListener("change", () => {
      if (!userZoom) fitView();
      else applyView();
    });
    window.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        hideTip(true);
        closeAllPinned();
      }
    });
    applyFocus();
  }

  function closeFilters() {
    document.body.classList.remove("filters-open");
    $("filters-toggle").setAttribute("aria-expanded", "false");
  }

  function fitView() {
    if (isMobile()) fitNetwork();
    else fit();
  }

  function fitNetwork() {
    if (!root) return;
    const margin = 150;
    const local = state.data.nodes.filter(
      (n) =>
        n.position &&
        Math.abs(n.position[0]) < W / 2 - margin &&
        Math.abs(n.position[1]) < H / 2 - margin,
    );
    const pts = (local.length ? local : state.data.nodes)
      .map((n) => n.position)
      .filter(Boolean)
      .map(([x, y]) => [W / 2 + x, H / 2 + y]);
    if (!pts.length) return fit();
    const minX = Math.min(...pts.map((p) => p[0]));
    const maxX = Math.max(...pts.map((p) => p[0]));
    const minY = Math.min(...pts.map((p) => p[1]));
    const maxY = Math.max(...pts.map((p) => p[1]));
    const vw = wrap.clientWidth || 390;
    const vh = wrap.clientHeight || 600;
    const pad = 48;
    view.k = clamp(Math.min((vw - pad * 2) / Math.max(1, maxX - minX), (vh - pad * 2) / Math.max(1, maxY - minY)), 0.05, 3);
    view.x = vw / 2 - ((minX + maxX) / 2) * view.k;
    view.y = vh / 2 - ((minY + maxY) / 2) * view.k;
    applyView();
  }

  function movedNodes() {
    return state.data.nodes.filter((n) => {
      const start = initialPositions.get(n.id);
      if (!start || !n.position) return false;
      return (
        Math.abs(start[0] - n.position[0]) > 0.1 ||
        Math.abs(start[1] - n.position[1]) > 0.1
      );
    });
  }

  function updateDownloadButton() {
    const btn = $("download-positions");
    const count = movedNodes().length;
    btn.disabled = count === 0;
    btn.textContent = count ? `Download positions (${count})` : "Download positions";
  }

  function downloadPositions() {
    const moved = movedNodes();
    if (!moved.length) return;
    const esc = (s) => String(s).replace(/\\/g, "\\\\").replace(/"/g, '\\"');
    const lines = [
      "# router-map moved positions",
      "# paste each pair into the matching [[router]] or [[device]] block",
      "",
    ];
    for (const n of moved) {
      lines.push(`name = "${esc(n.name)}"`);
      lines.push(`position = [${n.position[0].toFixed(1)}, ${n.position[1].toFixed(1)}]`);
      lines.push(`# router-id ${n.router_id || "unknown"}`);
      lines.push("");
    }
    const d = new Date();
    const p = (v) => String(v).padStart(2, "0");
    const name = `router-map-positions-${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}.toml`;
    const url = URL.createObjectURL(new Blob([lines.join("\n")], { type: "text/plain" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = name;
    a.click();
    URL.revokeObjectURL(url);
  }

  function renderMeta() {
    const d = state.data;
    const pairs = new Set(
      d.links.map((l) => (l.a < l.b ? `${l.a}|${l.b}` : `${l.b}|${l.a}`)),
    ).size;
    $("meta").textContent = `${d.nodes.length} nodes · ${pairs} links · ${fmtTime(d.generated_at)}`;
  }

  function renderWarnings() {
    const b = $("warnings-badge");
    if (!state.data.warnings || !state.data.warnings.length) {
      b.hidden = true;
      return;
    }
    b.hidden = false;
    b.textContent = `! ${state.data.warnings.length}`;
    b.title = state.data.warnings.join("\n");
  }

  function buildTags() {
    const box = $("tags");
    box.textContent = "";
    const tags = [...new Set(state.data.nodes.flatMap((n) => n.tags || []))].sort();
    for (const tag of tags) {
      const b = el("button", "chip", tag);
      b.type = "button";
      b.setAttribute("aria-pressed", "false");
      b.addEventListener("click", () => {
        if (state.tags.has(tag)) state.tags.delete(tag);
        else state.tags.add(tag);
        b.setAttribute("aria-pressed", String(state.tags.has(tag)));
        applyFilter();
      });
      box.append(b);
    }
  }

  function bindControls() {
    $("search").addEventListener("input", (e) => {
      state.query = e.target.value.trim().toLowerCase();
      applyFilter();
    });
    $("costs").addEventListener("change", (e) => {
      state.showCosts = e.target.checked;
      render();
    });
    $("discovered").addEventListener("change", (e) => {
      state.showDiscovered = e.target.checked;
      applyFilter();
    });
    $("changes-toggle").addEventListener("change", (e) => {
      state.showChanges = e.target.checked;
      applyChanges();
    });
    $("download-positions").addEventListener("click", downloadPositions);
    $("filters-toggle").addEventListener("click", () => {
      const open = document.body.classList.toggle("filters-open");
      $("filters-toggle").setAttribute("aria-expanded", String(open));
    });
    $("filters-close").addEventListener("click", closeFilters);
    $("filters-backdrop").addEventListener("click", closeFilters);
    $("fit-country").addEventListener("click", () => {
      userZoom = true;
      fit();
      closeFilters();
    });
    $("legend-toggle").addEventListener("click", () => {
      $("legend").classList.toggle("open");
    });
    const badge = $("warnings-badge");
    badge.addEventListener("click", () => {
      for (const w of state.data.warnings) console.warn(w);
    });
  }

  function render() {
    root = svg("svg");
    root.setAttribute("id", "map");
    root.setAttribute("role", "img");
    root.setAttribute("aria-label", "Router topology map");
    const oldRoot = $("map");
    wrap.replaceChild(root, oldRoot);
    viewport = svg("g", { class: "viewport" });
    root.append(viewport);

    document.documentElement.style.setProperty("--veil-light", String(state.data.veil_light));
    document.documentElement.style.setProperty("--veil-dark", String(state.data.veil_dark));

    drawBackground();
    const ghosts = svg("g", { class: "ghosts" });
    const linkLayer = svg("g", { class: "links" });
    const labelLayer = svg("g", { class: "link-labels" });
    const nodeLayer = svg("g", { class: "nodes" });
    viewport.append(ghosts, linkLayer, labelLayer, nodeLayer);
    nodes = new Map(state.data.nodes.map((n) => [n.id, n]));
    links = new Map();
    linkGroups = new Map();
    lineByKey = new Map();
    for (const l of state.data.links) {
      links.set(linkKey(l), l);
      const [a, b] = l.a < l.b ? [l.a, l.b] : [l.b, l.a];
      const gk = `${a}|${b}`;
      let group = linkGroups.get(gk);
      if (!group) {
        group = { key: gk, a, b, links: [] };
        linkGroups.set(gk, group);
      }
      group.links.push(l);
    }

    for (const group of linkGroups.values()) {
      const a = nodes.get(group.a), b = nodes.get(group.b);
      if (!a || !b || !a.position || !b.position) continue;
      const [x1, y1, x2, y2] = endpoints(a.position, b.position, W, H, 0);
      const cost = linkCost(group);
      const width = costWidth(cost);
      const first = group.links[0];
      const line = svg("line", {
        x1, y1, x2, y2,
        class: `link ${linkStateClass(group)} ${costClass(cost)}`,
        "stroke-width": width,
        "data-key": linkKey(first),
      });
      for (const l of group.links) lineByKey.set(linkKey(l), line);
      line.addEventListener("pointerenter", (e) => showTip("linkgroup", group, e));
      line.addEventListener("pointermove", moveTip);
      line.addEventListener("pointerleave", () => hideTip());
      line.addEventListener("pointerdown", (e) => e.stopPropagation());
      line.addEventListener("click", (e) => {
        e.stopPropagation();
        showTip("linkgroup", group, e, true);
      });
      linkLayer.append(line);

      if (state.showCosts) {
        const t = svg("text", {
          x: (x1 + x2) / 2,
          y: (y1 + y2) / 2,
          class: "cost-label",
          "text-anchor": "middle",
        });
        t.textContent = cost === null ? "–" : String(cost);
        line.__label = t;
        labelLayer.append(t);
      }
    }

    for (const n of state.data.nodes) {
      if (!n.position) continue;
      const g = svg("g", {
        class: `node kind-${n.kind} status-${n.status.state}`,
        transform: `translate(${W / 2 + n.position[0]} ${H / 2 + n.position[1]})`,
        tabindex: "0",
        role: "button",
        "aria-label": `${n.name}, ${statusLabel(n.status)}`,
        "data-id": n.id,
      });
      const size = n.icon_size || 32;
      const body = svg("g", { class: "node-body", "data-size": String(size) });
      body.append(svg("circle", { r: size / 2 + 8, class: "ring" }));
      if (n.icon) {
        body.append(svg("image", {
          href: n.icon,
          x: -size / 2,
          y: -size / 2,
          width: size,
          height: size,
          preserveAspectRatio: "xMidYMid meet",
        }));
      }
      const label = svg("text", { y: size / 2 + 19, class: "node-label", "text-anchor": "middle" });
      label.textContent = n.name;
      label.dataset.auto = String(n.kind === "discovered");
      label.dataset.priority = n.kind === "router" ? "0" : n.kind === "device" ? "1" : "2";
      body.append(label);
      g.append(body);
      g.addEventListener("pointerenter", (e) => showTip("node", n, e));
      g.addEventListener("pointermove", moveTip);
      g.addEventListener("pointerleave", () => hideTip());
      g.addEventListener("pointerdown", (e) => {
        e.stopPropagation();
        e.preventDefault();
        if (pinch) return;
        hideTip(true);
        const press = {
          n,
          g,
          startX: e.clientX,
          startY: e.clientY,
          origX: n.position[0],
          origY: n.position[1],
          viewX: view.x,
          viewY: view.y,
          mode: "press",
        };
        if (e.pointerType === "touch") {
          g.__press = press;
          g.setPointerCapture(e.pointerId);
          press.timer = setTimeout(() => {
            if (g.__press !== press || pointers.size > 1) return;
            press.mode = "drag";
            draggingNode = {
              n,
              g,
              startX: press.startX,
              startY: press.startY,
              origX: press.origX,
              origY: press.origY,
              moved: false,
            };
          }, 350);
          return;
        }
        draggingNode = {
          n,
          g,
          startX: press.startX,
          startY: press.startY,
          origX: press.origX,
          origY: press.origY,
          moved: false,
        };
        g.setPointerCapture(e.pointerId);
      });
      g.addEventListener("pointermove", (e) => {
        const press = g.__press;
        if (press) {
          const dx = e.clientX - press.startX;
          const dy = e.clientY - press.startY;
          if (press.mode === "press" && Math.hypot(dx, dy) > 8) {
            clearTimeout(press.timer);
            press.mode = "pan";
          }
          if (press.mode === "pan") {
            view.x = press.viewX + dx;
            view.y = press.viewY + dy;
            applyView();
            return;
          }
          if (press.mode === "press") return;
        }
        if (!draggingNode || draggingNode.g !== g) return;
        const dx = e.clientX - draggingNode.startX;
        const dy = e.clientY - draggingNode.startY;
        if (Math.hypot(dx, dy) > 3) draggingNode.moved = true;
        const x = clamp(draggingNode.origX + dx / view.k, -W / 2 + 35, W / 2 - 35);
        const y = clamp(draggingNode.origY + dy / view.k, -H / 2 + 35, H / 2 - 35);
        n.position = [x, y];
        g.setAttribute("transform", `translate(${W / 2 + x} ${H / 2 + y})`);
        refreshGeometry();
      });
      g.addEventListener("pointerup", () => {
        const press = g.__press;
        if (press) {
          clearTimeout(press.timer);
          g.__press = null;
          if (press.mode === "pan") g.__dragged = true;
          if (press.mode === "press") {
            // Leave the click event to open the tooltip.
          }
        }
        if (!draggingNode || draggingNode.g !== g) return;
        const moved = draggingNode.moved;
        draggingNode = null;
        if (moved) {
          g.__dragged = true;
          console.info(
            `[router-map] ${n.name} (${n.id}) position = [${n.position[0].toFixed(1)}, ${n.position[1].toFixed(1)}]`,
          );
        }
        updateDownloadButton();
      });
      g.addEventListener("pointercancel", () => {
        if (g.__press) {
          clearTimeout(g.__press.timer);
          g.__press = null;
        }
        draggingNode = null;
      });
      g.addEventListener("click", (e) => {
        e.stopPropagation();
        if (suppressTap) {
          suppressTap = false;
          return;
        }
        if (g.__dragged) {
          g.__dragged = false;
          return;
        }
        showTip("node", n, e, true);
      });
      g.addEventListener("keydown", (e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          const r = g.getBoundingClientRect();
          showTip("node", n, { clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 }, true);
        }
      });
      nodeLayer.append(g);
    }

    drawGhosts(ghosts);
    applyChanges();
    applyFilter();
    layoutLabels();
    renderLegend();
    bindPanZoom();
    applyView();
  }

  function renderLegend() {
    const box = $("legend");
    box.textContent = "";
    const breaks = state.data.link_cost_breaks || [];
    for (let i = 0; i < breaks.length; i++) {
      const row = el("div", "row");
      const line = el("i");
      line.style.background = `var(--cost-${Math.min(i, 4)})`;
      line.style.height = `${2 + i}px`;
      row.append(line, document.createTextNode(`cost ≤ ${breaks[i]}`));
      box.append(row);
    }
    for (const [label, cls] of [
      ["up", "dot ok"],
      ["unreachable", "dot static"],
      ["static device", "dot device"],
      ["discovered", "dot discovered"],
    ]) {
      const row = el("div", "row");
      row.append(el("b", cls), document.createTextNode(label));
      box.append(row);
    }
  }

  function drawBackground() {
    if (state.data.background_light) {
      viewport.append(svg("image", {
        href: state.data.background_light,
        width: W,
        height: H,
        class: "bg bg-light",
      }));
    }
    if (state.data.background_dark) {
      viewport.append(svg("image", {
        href: state.data.background_dark,
        width: W,
        height: H,
        class: "bg bg-dark",
      }));
    }
    viewport.append(svg("rect", { width: W, height: H, class: "veil" }));
    if (!state.data.background_light && !state.data.background_dark) {
      const defs = svg("defs");
      const p = svg("pattern", { id: "grid", width: "60", height: "60", patternUnits: "userSpaceOnUse" });
      p.append(svg("path", { d: "M 60 0 L 0 0 0 60", class: "grid-line" }));
      defs.append(p);
      viewport.insertBefore(defs, viewport.firstChild);
      viewport.insertBefore(svg("rect", { width: W, height: H, fill: "url(#grid)", class: "grid" }), viewport.children[1]);
    }
  }

  function endpoints(p1, p2, w, h, off) {
    const x1 = w / 2 + p1[0], y1 = h / 2 + p1[1];
    const x2 = w / 2 + p2[0], y2 = h / 2 + p2[1];
    const dx = x2 - x1, dy = y2 - y1, len = Math.hypot(dx, dy) || 1;
    const ox = (-dy / len) * off, oy = (dx / len) * off;
    return [x1 + ox, y1 + oy, x2 + ox, y2 + oy];
  }

  function linkKey(l) {
    return `${l.a}|${l.b}|${l.area}|${l.instance}|${l.version}`;
  }

  function linkStateClass(group) {
    const dirs = group.links.flatMap((l) => l.directions);
    const lsa = dirs.some((d) => (d.source || "").includes("lsa"));
    const full =
      lsa || (dirs.length > 1 && dirs.every((d) => d.state === "Full"));
    return full ? "full" : "partial";
  }

  function linkCost(group) {
    const vals = group.links
      .flatMap((l) => l.directions)
      .map((d) => d.cost)
      .filter((c) => c !== null && c !== undefined);
    return vals.length ? Math.min(...vals) : null;
  }

  function costWidth(cost) {
    const breaks = state.data.link_cost_breaks || [];
    if (cost === null) return 2;
    let i = breaks.findIndex((b) => cost <= b);
    if (i < 0) i = breaks.length;
    return 1.2 + i * 0.9;
  }

  function costClass(cost) {
    const breaks = state.data.link_cost_breaks || [];
    if (cost === null) return "cost-none";
    let i = breaks.findIndex((b) => cost <= b);
    if (i < 0) i = breaks.length - 1;
    return `cost-${i}`;
  }

  function drawGhosts(layer) {
    const run = state.latest;
    if (!run) return;
    for (const c of run.changes || []) {
      if (c.type === "node_removed" && c.context?.position) {
        const [x, y] = c.context.position;
        const g = svg("g", {
          class: "ghost",
          transform: `translate(${W / 2 + x} ${H / 2 + y})`,
        });
        g.append(svg("circle", { r: 22, class: "ghost-ring" }));
        const t = svg("text", { y: 40, class: "ghost-label", "text-anchor": "middle" });
        t.textContent = c.context.name || c.name || c.node;
        g.append(t);
        layer.append(g);
      }
      if (c.type === "link_removed" && c.context?.a_position && c.context?.b_position) {
        const [x1, y1, x2, y2] = endpoints(c.context.a_position, c.context.b_position, W, H, 0);
        layer.append(svg("line", { x1, y1, x2, y2, class: "ghost-link" }));
      }
    }
  }

  function applyChanges() {
    const run = state.latest;
    root.querySelectorAll(".node.changed, .link.changed, .changed-pulse").forEach((e) => {
      e.classList.remove("changed", "changed-pulse");
    });
    const ghosts = root.querySelector(".ghosts");
    if (ghosts) ghosts.style.display = state.showChanges ? "" : "none";
    if (!run || !state.showChanges) return;
    const changedNodes = new Set();
    const changedLinks = new Set();
    for (const c of run.changes || []) {
      if (c.node) changedNodes.add(c.node);
      if (c.a && c.b) {
        changedLinks.add(`${c.a}|${c.b}|${c.area || ""}|${c.instance || ""}|${c.version ?? ""}`);
      }
    }
    root.querySelectorAll(".node").forEach((g) => {
      if (changedNodes.has(g.dataset.id)) {
        g.classList.add("changed", "changed-pulse");
        setTimeout(() => g.classList.remove("changed-pulse"), 4000);
      }
    });
    const lines = new Set();
    for (const key of changedLinks) {
      const line = lineByKey.get(key);
      if (line) lines.add(line);
    }
    for (const line of lines) {
      line.classList.add("changed", "changed-pulse");
      setTimeout(() => line.classList.remove("changed-pulse"), 4000);
    }
  }

  function cssEscape(s) {
    return s.replace(/["\\]/g, "\\$&");
  }

  function nodeMatches(n) {
    if (n.kind === "discovered" && !state.showDiscovered) return false;
    if (state.tags.size) {
      const tags = new Set(n.tags || []);
      for (const t of state.tags) if (!tags.has(t)) return false;
    }
    if (!state.query) return true;
    const q = state.query;
    const hay = [
      n.name,
      n.desc,
      ...(n.tags || []),
      ...(n.addresses || []),
      ...(n.ospf?.instances || []).map((i) => i.name),
      ...(n.ospf?.areas || []).map((a) => `${a.name} ${a.area_id}`),
      n.transport?.host,
    ].filter(Boolean).join(" ").toLowerCase();
    return hay.includes(q);
  }

  function applyFilter() {
    if (!root) return;
    const visible = new Set();
    for (const n of state.data.nodes) {
      const g = root.querySelector(`.node[data-id="${cssEscape(n.id)}"]`);
      const ok = nodeMatches(n);
      if (ok) visible.add(n.id);
      if (g) g.classList.toggle("dim", !ok);
    }
    for (const group of linkGroups.values()) {
      const line = lineByKey.get(linkKey(group.links[0]));
      if (line) line.classList.toggle("dim", !(visible.has(group.a) && visible.has(group.b)));
    }
  }

  function clamp(v, min, max) {
    return Math.max(min, Math.min(max, v));
  }

  function refreshGeometry() {
    for (const group of linkGroups.values()) {
      const a = nodes.get(group.a), b = nodes.get(group.b);
      if (!a?.position || !b?.position) continue;
      const line = lineByKey.get(linkKey(group.links[0]));
      if (!line) continue;
      const [x1, y1, x2, y2] = endpoints(a.position, b.position, W, H, 0);
      line.setAttribute("x1", x1);
      line.setAttribute("y1", y1);
      line.setAttribute("x2", x2);
      line.setAttribute("y2", y2);
      if (line.__label) {
        line.__label.setAttribute("x", (x1 + x2) / 2);
        line.__label.setAttribute("y", (y1 + y2) / 2);
      }
    }
    layoutLabels();
  }

  function layoutLabels() {
    if (!root) return;
    const labels = [...root.querySelectorAll(".node-label")];
    if (isMobile() && view.k < 0.3) {
      labels.forEach((t) => {
        t.style.display = "none";
      });
      return;
    }
    labels.forEach((t) => {
      t.style.display = "";
    });
    labels.sort((a, b) => Number(a.dataset.priority) - Number(b.dataset.priority));
    const placed = [];
    for (const t of labels) {
      const r = t.getBoundingClientRect();
      if (!r.width || !r.height) {
        t.style.display = "none";
        continue;
      }
      const rect = { x: r.left - 2, y: r.top - 2, w: r.width + 4, h: r.height + 4 };
      const hit = placed.some(
        (p) => !(rect.x + rect.w < p.x || p.x + p.w < rect.x || rect.y + rect.h < p.y || p.y + p.h < rect.y),
      );
      t.style.display = hit ? "none" : "";
      if (!hit) placed.push(rect);
    }
  }

  function bindPanZoom() {
    let drag = null;
    let wasPinch = false;

    root.addEventListener("pointerdown", (e) => {
      pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (pointers.size === 2) {
        wasPinch = true;
        suppressTap = true;
        cancelNodePresses();
        draggingNode = null;
        drag = null;
        const [a, b] = [...pointers.values()];
        const r = root.getBoundingClientRect();
        const midX = (a.x + b.x) / 2 - r.left;
        const midY = (a.y + b.y) / 2 - r.top;
        pinch = {
          dist: Math.max(1, Math.hypot(a.x - b.x, a.y - b.y)),
          k: view.k,
          wx: (midX - view.x) / view.k,
          wy: (midY - view.y) / view.k,
        };
      }
    }, true);

    root.addEventListener("pointermove", (e) => {
      if (!pointers.has(e.pointerId)) return;
      pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (!pinch || pointers.size < 2) return;
      const [a, b] = [...pointers.values()];
      const r = root.getBoundingClientRect();
      const midX = (a.x + b.x) / 2 - r.left;
      const midY = (a.y + b.y) / 2 - r.top;
      const dist = Math.hypot(a.x - b.x, a.y - b.y);
      const k = clamp((pinch.k * dist) / pinch.dist, 0.05, 8);
      view.k = k;
      view.x = midX - pinch.wx * k;
      view.y = midY - pinch.wy * k;
      userZoom = true;
      applyView();
      e.preventDefault();
    }, true);

    root.addEventListener("pointerup", (e) => {
      pointers.delete(e.pointerId);
      if (pointers.size < 2) pinch = null;
      if (pointers.size === 0) {
        if (wasPinch) {
          suppressTap = true;
          setTimeout(() => {
            suppressTap = false;
          }, 300);
          wasPinch = false;
        }
      }
    }, true);
    root.addEventListener("pointercancel", (e) => {
      pointers.delete(e.pointerId);
      if (pointers.size < 2) pinch = null;
      if (pointers.size === 0) wasPinch = false;
    }, true);

    root.addEventListener("wheel", (e) => {
      e.preventDefault();
      userZoom = true;
      const r = root.getBoundingClientRect();
      const px = e.clientX - r.left, py = e.clientY - r.top;
      const wx = (px - view.x) / view.k, wy = (py - view.y) / view.k;
      const k = Math.min(8, Math.max(0.05, view.k * Math.exp(-e.deltaY * 0.0015)));
      view.x = px - wx * k;
      view.y = py - wy * k;
      view.k = k;
      applyView();
    }, { passive: false });

    root.addEventListener("pointerdown", (e) => {
      if (pinch) return;
      drag = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y };
      root.setPointerCapture(e.pointerId);
    });
    root.addEventListener("pointermove", (e) => {
      if (pinch || !drag) return;
      view.x = drag.vx + (e.clientX - drag.x);
      view.y = drag.vy + (e.clientY - drag.y);
      applyView();
    });
    const stop = (e) => {
      if (pinch) {
        drag = null;
        return;
      }
      if (drag && (Math.abs(e.clientX - drag.x) > 3 || Math.abs(e.clientY - drag.y) > 3)) userZoom = true;
      drag = null;
    };
    root.addEventListener("pointerup", stop);
    root.addEventListener("pointercancel", stop);
    root.addEventListener("dblclick", (e) => {
      if (isMobile()) {
        const r = root.getBoundingClientRect();
        zoomAtPoint(e.clientX - r.left, e.clientY - r.top, 1.8);
        return;
      }
      userZoom = false;
      fit();
    });
    root.addEventListener("click", (e) => {
      if (suppressTap) {
        suppressTap = false;
        return;
      }
      if (!e.target.closest(".node, .link")) {
        if (isMobile()) {
          const now = Date.now();
          const dist = lastTap
            ? Math.hypot(e.clientX - lastTap.x, e.clientY - lastTap.y)
            : Infinity;
          if (lastTap && now - lastTap.t < 300 && dist < 30) {
            const r = root.getBoundingClientRect();
            zoomAtPoint(e.clientX - r.left, e.clientY - r.top, 1.8);
            lastTap = null;
            return;
          }
          lastTap = { t: now, x: e.clientX, y: e.clientY };
        }
        hideTip(true);
      }
      closeFilters();
    });
  }

  function cancelNodePresses() {
    root.querySelectorAll(".node").forEach((g) => {
      if (g.__press) {
        clearTimeout(g.__press.timer);
        g.__press = null;
        g.__dragged = true;
      }
    });
  }

  function zoomAtPoint(px, py, factor) {
    userZoom = true;
    const wx = (px - view.x) / view.k;
    const wy = (py - view.y) / view.k;
    const k = clamp(view.k * factor, 0.05, 8);
    view.x = px - wx * k;
    view.y = py - wy * k;
    view.k = k;
    applyView();
  }

  function fit() {
    if (!root) return;
    const vw = wrap.clientWidth || 800, vh = wrap.clientHeight || 600;
    view.k = Math.max(0.05, vw / W);
    view.x = (vw - W * view.k) / 2;
    view.y = (vh - H * view.k) / 2;
    applyView();
  }

  function applyView() {
    viewport.setAttribute("transform", `translate(${view.x} ${view.y}) scale(${view.k})`);
    const inv = 1 / view.k;
    const target = isMobile() ? 26 : 32;
    root.querySelectorAll(".node-body").forEach((g) => {
      const size = Number(g.dataset.size) || 32;
      const scale = target / (size * view.k);
      g.setAttribute("transform", `scale(${scale})`);
      const label = g.querySelector(".node-label");
      if (label) label.setAttribute("font-size", (12 * size / target).toFixed(2));
    });
    root.querySelectorAll(".cost-label").forEach((t) => {
      t.setAttribute("font-size", (12 * inv).toFixed(2));
      t.style.strokeWidth = `${3 * inv}px`;
    });
    layoutLabels();
  }

  function showTip(kind, obj, event, pin = false) {
    if (draggingNode) return;
    if (pin && !isMobile()) {
      openPinnedTip(kind, obj, event);
      return;
    }
    if (!pin && event?.pointerType === "touch") return;
    if (!pin && tipPinned) return;
    if (pin) tipPinned = true;
    tipEl.classList.toggle("sheet", Boolean(pin && isMobile()));
    fillTip(tipEl, kind, obj, pin, () => hideTip(true));
    tipEl.hidden = false;
    placeTip(event);
  }

  function tipTitle(kind, obj) {
    if (kind === "node") return obj.name;
    return `${nodes.get(obj.a)?.name || obj.a} ↔ ${nodes.get(obj.b)?.name || obj.b}`;
  }

  function fillTip(target, kind, obj, pinned, onClose) {
    target.textContent = "";
    const head = el("div", "tip-head");
    head.append(el("strong", "", tipTitle(kind, obj)));
    if (pinned) {
      const x = el("button", "tip-close", "×");
      x.type = "button";
      x.addEventListener("click", onClose);
      head.append(x);
    }
    target.append(head);

    if (kind === "node") {
      if (obj.desc) target.append(el("div", "tip-desc", obj.desc));
      if (obj.status.state === "unreachable" && obj.status.error) target.append(row("Error", obj.status.error));
      if (obj.transport) target.append(row("Address", `${obj.transport.host}:${obj.transport.port} (${obj.transport.protocol})`));
      if (obj.addresses?.length) target.append(row("Addresses", obj.addresses.join(", ")));
      if (obj.tags?.length) target.append(row("Tags", obj.tags.join(", ")));
      if (obj.router_id) target.append(row("Router ID", obj.router_id));
      if (obj.sys) {
        const s = [obj.sys.model, obj.sys.version, obj.sys.uptime].filter(Boolean).join(" · ");
        if (s) target.append(row("System", s));
      }
      if (obj.ospf?.instances?.length) {
        target.append(row("Instances", obj.ospf.instances.map((i) => `${i.name} (v${i.version})`).join(", ")));
      }
      if (obj.ospf?.areas?.length) {
        target.append(row("Areas", obj.ospf.areas.map((a) => `${a.name} ${a.area_id}`).join(", ")));
      }
      if (obj.ospf?.neighbors?.length) {
        const block = el("div", "tip-block");
        block.append(el("span", "tip-label", "Neighbors"));
        const list = el("ul", "tip-list");
        const rows = obj.ospf.neighbors
          .map((nb) => {
            const peer = state.data.nodes.find((n) => n.router_id === nb.router_id);
            return { name: peer?.name || nb.router_id || nb.address, instance: nb.instance, state: nb.state };
          })
          .sort(
            (a, b) =>
              a.name.localeCompare(b.name, undefined, { sensitivity: "base" }) ||
              a.instance.localeCompare(b.instance) ||
              a.state.localeCompare(b.state),
          );
        for (const nb of rows) {
          list.append(el("li", "", `${nb.name} · ${nb.instance} · ${nb.state}`));
        }
        block.append(list);
        target.append(block);
      }
      const shared = new Map();
      for (const entry of obj.ospf?.shared_networks || []) {
        const m = entry.match(/^(\S+) \(also (.*)\)$/);
        if (m) shared.set(m[1], m[2]);
      }
      const annotate = (nets) => nets.map((net) => (shared.has(net) ? `${net} (also ${shared.get(net)})` : net));
      const addNetworks = (label, nets) => {
        if (!nets.length) return;
        const block = el("div", "tip-block tip-fold");
        const toggle = el("button", "tip-label fold-toggle", `${label} (${nets.length})`);
        toggle.type = "button";
        toggle.setAttribute("aria-expanded", "true");
        const list = el("ul", "tip-list");
        for (const net of annotate(nets)) list.append(el("li", "", net));
        toggle.addEventListener("click", () => {
          const folded = !list.hidden;
          list.hidden = folded;
          toggle.classList.toggle("closed", folded);
          toggle.setAttribute("aria-expanded", String(!folded));
        });
        block.append(toggle, list);
        target.append(block);
      };
      addNetworks("Local networks", obj.ospf?.local_networks || []);
      addNetworks("External networks", obj.ospf?.external_networks || []);
    } else if (kind === "linkgroup") {
      for (const l of obj.links) {
        target.append(row(`OSPFv${l.version}`, `${l.instance} · ${l.area} (${l.area_id})`));
        for (const d of l.directions) {
          const from = nodes.get(d.from)?.name || d.from;
          const bits = [
            `cost ${d.cost ?? "?"}`,
            d.iface,
            d.state,
            d.adjacency ? `for ${d.adjacency}` : null,
            (d.source || "").includes("lsa") ? "from LSDB" : null,
            d.paths?.length ? d.paths.join(", ") : null,
          ].filter(Boolean).join(" · ");
          target.append(row(from, bits));
        }
      }
    }
  }

  function openPinnedTip(kind, obj, event) {
    const key = kind === "node" ? `node:${obj.id}` : `link:${obj.key}`;
    const existing = pinnedTips.find((t) => t.key === key);
    if (existing) {
      existing.el.style.zIndex = ++tipZ;
      return;
    }
    const box = document.createElement("div");
    box.className = "tooltip tip-pinned";
    fillTip(box, kind, obj, true, () => removePinnedTip(box));
    document.body.append(box);
    positionPinned(box, event);
    box.style.zIndex = ++tipZ;
    box.addEventListener("pointerdown", () => {
      box.style.zIndex = ++tipZ;
    });
    makePinnedDraggable(box);
    pinnedTips.push({ key, el: box });
  }

  function positionPinned(box, event) {
    const tw = box.offsetWidth, th = box.offsetHeight;
    const x = clamp(event.clientX + 14, 8, Math.max(8, window.innerWidth - tw - 8));
    const y = clamp(event.clientY + 14, 8, Math.max(8, window.innerHeight - th - 8));
    box.style.left = `${x}px`;
    box.style.top = `${y}px`;
  }

  function makePinnedDraggable(box) {
    const handle = box.querySelector(".tip-head");
    if (!handle) return;
    handle.classList.add("drag-handle");
    handle.addEventListener("pointerdown", (e) => {
      if (e.target.closest(".tip-close")) return;
      e.preventDefault();
      const r = box.getBoundingClientRect();
      const ox = e.clientX - r.left, oy = e.clientY - r.top;
      const move = (ev) => {
        const x = clamp(ev.clientX - ox, 8, Math.max(8, window.innerWidth - r.width - 8));
        const y = clamp(ev.clientY - oy, 8, Math.max(8, window.innerHeight - r.height - 8));
        box.style.left = `${x}px`;
        box.style.top = `${y}px`;
      };
      const up = () => {
        handle.removeEventListener("pointermove", move);
        handle.removeEventListener("pointerup", up);
        handle.removeEventListener("pointercancel", up);
      };
      handle.setPointerCapture(e.pointerId);
      handle.addEventListener("pointermove", move);
      handle.addEventListener("pointerup", up, { once: true });
      handle.addEventListener("pointercancel", up, { once: true });
    });
  }

  function removePinnedTip(box) {
    const i = pinnedTips.findIndex((t) => t.el === box);
    if (i >= 0) pinnedTips.splice(i, 1);
    box.remove();
  }

  function closeAllPinned() {
    for (const t of pinnedTips) t.el.remove();
    pinnedTips = [];
  }

  function row(label, value) {
    const d = el("div", "tip-row");
    d.append(el("span", "tip-label", label));
    d.append(el("span", "tip-value", String(value)));
    return d;
  }

  function moveTip(event) {
    if (tipEl.hidden || tipPinned) return;
    placeTip(event);
  }

  function placeTip(event) {
    if (tipEl.classList.contains("sheet")) {
      tipEl.style.left = "";
      tipEl.style.top = "";
      return;
    }
    let x = event.clientX + 14, y = event.clientY + 14;
    const tw = tipEl.offsetWidth, th = tipEl.offsetHeight;
    if (x + tw > window.innerWidth - 8) x = event.clientX - tw - 14;
    if (y + th > window.innerHeight - 8) y = event.clientY - th - 14;
    tipEl.style.left = `${Math.max(8, x)}px`;
    tipEl.style.top = `${Math.max(8, y)}px`;
  }

  function hideTip(force = false) {
    if (tipPinned && !force) return;
    tipEl.hidden = true;
    tipEl.classList.remove("sheet");
    tipPinned = false;
  }

  function applyFocus() {
    const h = location.hash;
    if (!h.startsWith("#focus=")) return;
    const rest = decodeURIComponent(h.slice(7));
    let pos = null;
    if (rest.startsWith("node:")) {
      pos = nodes.get(rest.slice(5))?.position;
    } else if (rest.startsWith("link:")) {
      const [a, b] = rest.slice(5).split("|");
      const pa = nodes.get(a)?.position, pb = nodes.get(b)?.position;
      if (pa && pb) pos = [(pa[0] + pb[0]) / 2, (pa[1] + pb[1]) / 2];
    }
    if (!pos) return;
    userZoom = true;
    view.k = Math.max(1.4, view.k);
    view.x = wrap.clientWidth / 2 - (W / 2 + pos[0]) * view.k;
    view.y = wrap.clientHeight / 2 - (H / 2 + pos[1]) * view.k;
    applyView();
  }

  function showError(e) {
    const box = $("empty");
    box.hidden = false;
    box.textContent = `Failed to load data.json: ${e.message}`;
  }
})();
