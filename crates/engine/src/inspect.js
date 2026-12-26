// Pick mode's probe: the element at (__X__, __Y__), in CSS pixels from the
// viewport's top left. Its box and label for the hover highlight; with
// __PICK__, all that varco_api::Element has. Returns JSON,
// or null when there is nothing there.
(() => {
  const X = __X__, Y = __Y__, PICK = __PICK__;
  const HTML_MAX = 6000, TEXT_MAX = 300;
  try {
    let el = document.elementFromPoint(X, Y);
    // Into open shadow roots (web components).
    while (el && el.shadowRoot && el.shadowRoot.elementFromPoint) {
      const inner = el.shadowRoot.elementFromPoint(X, Y);
      if (!inner || inner === el) break;
      el = inner;
    }
    if (!el) return null;

    const classesOf = (e) => (e.getAttribute("class") || "").split(/\s+/).filter(Boolean);
    const tag = el.tagName.toLowerCase();
    const id = el.id || "";
    const classes = classesOf(el);
    const label = tag + (id ? "#" + id : "") + classes.slice(0, 2).map((c) => "." + c).join("");
    const r = el.getBoundingClientRect();
    const out = { label, x: r.left, y: r.top, width: r.width, height: r.height };
    if (!PICK) return JSON.stringify(out);

    const esc = (s) =>
      window.CSS && CSS.escape ? CSS.escape(s) : s.replace(/([^\w-])/g, "\\$1");
    // Up to six steps, stopping at an id.
    const selector = (e) => {
      const steps = [];
      for (let n = e; n && n.nodeType === 1 && steps.length < 6; n = n.parentElement) {
        const t = n.tagName.toLowerCase();
        if (n.id) {
          steps.unshift(t + "#" + esc(n.id));
          break;
        }
        if (t === "html" || t === "body") {
          if (!steps.length) steps.unshift(t);
          break;
        }
        let step = t + classesOf(n).slice(0, 2).map((c) => "." + esc(c)).join("");
        const parent = n.parentElement;
        if (parent) {
          const same = Array.from(parent.children).filter((s) => s.tagName === n.tagName);
          if (same.length > 1) step += ":nth-of-type(" + (same.indexOf(n) + 1) + ")";
        }
        steps.unshift(step);
      }
      return steps.join(" > ");
    };

    // The computed styles a change usually touches, defaults left out.
    const cs = getComputedStyle(el);
    const get = (p) => cs.getPropertyValue(p).trim();
    // Four sides as CSS writes them: `8px`, `8px 16px`, or all four.
    const shorthand = ([t, r, b, l]) =>
      t === r && r === b && b === l ? t : t === b && r === l ? t + " " + r : [t, r, b, l].join(" ");
    const sides = (f) => shorthand(["top", "right", "bottom", "left"].map((s) => get(f(s))));
    const css = [];
    const add = (name, value) => {
      const skip = ["", "none", "normal", "auto", "0px", "rgba(0, 0, 0, 0)", "static", "visible"];
      if (!skip.includes(value)) css.push(name + ": " + value + ";");
    };
    add("display", get("display"));
    add("position", get("position"));
    add("width", Math.round(r.width) + "px");
    add("height", Math.round(r.height) + "px");
    add("margin", sides((s) => "margin-" + s));
    add("padding", sides((s) => "padding-" + s));
    if (get("display").includes("flex")) {
      add("flex-direction", get("flex-direction") === "row" ? "" : get("flex-direction"));
      add("justify-content", get("justify-content"));
      add("align-items", get("align-items"));
    }
    if (get("display").includes("grid")) add("grid-template-columns", get("grid-template-columns"));
    add("gap", get("row-gap") === get("column-gap") ? get("row-gap") : get("row-gap") + " " + get("column-gap"));
    add("font-family", get("font-family"));
    add("font-size", get("font-size"));
    add("font-weight", get("font-weight") === "400" ? "" : get("font-weight"));
    add("line-height", get("line-height"));
    add("color", get("color"));
    add("background-color", get("background-color"));
    add("background-image", get("background-image"));
    if (get("border-top-style") !== "none" || get("border-bottom-style") !== "none") {
      add("border-width", sides((s) => "border-" + s + "-width"));
      add("border-style", get("border-top-style"));
      add("border-color", get("border-top-color"));
    }
    add("border-radius", shorthand(["top-left", "top-right", "bottom-right", "bottom-left"]
      .map((c) => get("border-" + c + "-radius"))));
    add("box-shadow", get("box-shadow"));
    add("opacity", get("opacity") === "1" ? "" : get("opacity"));

    // What a framework's dev build knows: the component, and where it is.
    const source = (() => {
      try {
        const key = Object.keys(el).find(
          (k) => k.startsWith("__reactFiber$") || k.startsWith("__reactInternalInstance$"));
        if (key) {
          const names = [];
          let file = "";
          for (let f = el[key]; f && names.length < 3; f = f.return) {
            if (!file && f._debugSource && f._debugSource.fileName) {
              file = f._debugSource.fileName + ":" + f._debugSource.lineNumber;
            }
            const t = f.type;
            if (t && typeof t !== "string") {
              const n = t.displayName || t.name || (t.render && (t.render.displayName || t.render.name));
              // Components are capitalized; minified names and internals aren't.
              if (n && /^[A-Z][\w$]+/.test(n) && !names.includes(n)) names.push(n);
            }
          }
          if (names.length || file) {
            return "React " + names.join(" < ") + (file ? " (" + file + ")" : "");
          }
        }
        for (let n = el; n; n = n.parentElement) {
          const c = n.__vueParentComponent;
          if (c && c.type) {
            const name = c.type.name || c.type.__name || "";
            return ("Vue " + name + (c.type.__file ? " (" + c.type.__file + ")" : "")).trim();
          }
        }
        const meta = el.__svelte_meta;
        if (meta && meta.loc) return "Svelte (" + meta.loc.file + ":" + meta.loc.line + ")";
      } catch (_) {}
      return "";
    })();

    let html = el.outerHTML || "";
    if (html.length > HTML_MAX) html = html.slice(0, HTML_MAX) + "\n…";
    const text = (el.innerText || el.textContent || "").replace(/\s+/g, " ").trim();

    Object.assign(out, {
      selector: selector(el),
      tag,
      elementId: id,
      className: classes.join(" "),
      html,
      css: css.join("\n"),
      text: text.length > TEXT_MAX ? text.slice(0, TEXT_MAX) + "…" : text,
      source,
    });
    return JSON.stringify(out);
  } catch (_) {
    return null;
  }
})()
