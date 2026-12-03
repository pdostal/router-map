(() => {
  const { fetchJson, fmtTime, el } = window.RM;
  const $ = (id) => document.getElementById(id);
  let history = null;

  init();

  async function init() {
    try {
      history = await fetchJson("changes.json");
    } catch (e) {
      showError(e);
      return;
    }
    if (history.map_url) {
      const link = $("map-link");
      link.href = history.map_url;
      link.hidden = false;
    }
    document.title = "Router changes";
    $("meta").textContent = `${history.runs.length} runs · ${fmtTime(history.generated_at)}`;
    buildTypes();
    $("search").addEventListener("input", render);
    $("type-filter").addEventListener("change", render);
    render();
  }

  function buildTypes() {
    const types = new Set();
    for (const run of history.runs) for (const c of run.changes) types.add(c.type);
    const sel = $("type-filter");
    for (const t of [...types].sort()) {
      const o = document.createElement("option");
      o.value = t;
      o.textContent = t;
      sel.append(o);
    }
  }

  function render() {
    const q = $("search").value.trim().toLowerCase();
    const type = $("type-filter").value;
    const body = $("changes-table").querySelector("tbody");
    body.textContent = "";
    let rows = 0;
    for (const run of [...history.runs].reverse()) {
      const changes = run.changes.filter((c) => {
        if (type && c.type !== type) return false;
        if (!q) return true;
        return JSON.stringify(c).toLowerCase().includes(q);
      });
      if (!changes.length) {
        if (run.baseline && !type && !q) {
          body.append(separator(run, 0));
          rows++;
        }
        continue;
      }
      body.append(separator(run, changes.length));
      for (const c of changes) {
        body.append(rowFor(c, run));
        rows++;
      }
    }
    $("empty").hidden = rows > 0;
  }

  function separator(run, count) {
    const sep = document.createElement("tr");
    sep.className = "run-sep";
    const td = document.createElement("td");
    td.colSpan = 5;
    td.append(el("strong", "", fmtTime(run.at)));
    td.append(document.createTextNode(` · ${count} changes`));
    if (run.baseline) td.append(el("span", "pill", "baseline"));
    if (run.partial) td.append(el("span", "pill warn", "partial"));
    sep.append(td);
    return sep;
  }

  function rowFor(c, run) {
    const tr = document.createElement("tr");
    tr.append(cell(fmtTime(run.at), "", "Time"));
    tr.append(cell(c.type, `type type-${c.type}`, "Type"));
    const obj = document.createElement("td");
    obj.dataset.label = "Object";
    const label = objectLabel(c);
    if (history.focus_map && (c.node || (c.a && c.b))) {
      const a = el("a", "", label);
      a.href = focusUrl(c);
      obj.append(a);
    } else {
      obj.textContent = label;
    }
    tr.append(obj);
    tr.append(cell(changeText(c), "", "Change"));
    tr.append(cell([c.area, c.instance && `OSPFv${c.version ?? "?"} ${c.instance}`].filter(Boolean).join(" · "), "", "Area / instance"));
    return tr;
  }

  function cell(text, cls, label) {
    const td = document.createElement("td");
    if (cls) td.className = cls;
    if (label) td.dataset.label = label;
    td.textContent = text ?? "";
    return td;
  }

  function objectLabel(c) {
    if (c.node) return c.name || c.node;
    if (c.a && c.b) {
      return `${c.context?.a_name || c.a} ↔ ${c.context?.b_name || c.b}`;
    }
    return c.name || "—";
  }

  function changeText(c) {
    if (c.field) return `${c.field}: ${fmt(c.old)} → ${fmt(c.new)}`;
    if (c.value !== undefined) return `${fmt(c.value)}`;
    if (c.old !== undefined || c.new !== undefined) return `${fmt(c.old)} → ${fmt(c.new)}`;
    return "—";
  }

  function fmt(v) {
    if (v === undefined || v === null) return "—";
    if (typeof v === "object") return JSON.stringify(v);
    return String(v);
  }

  function focusUrl(c) {
    if (c.node) return `index.html#focus=node:${encodeURIComponent(c.node)}`;
    return `index.html#focus=link:${encodeURIComponent(`${c.a}|${c.b}|${c.area || ""}|${c.version ?? ""}`)}`;
  }

  function showError(e) {
    const box = $("empty");
    box.hidden = false;
    box.textContent = `Failed to load changes.json: ${e.message}`;
  }
})();
