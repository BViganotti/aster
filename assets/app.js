"use strict";

const params = new URLSearchParams(window.location.search);
const token = params.get("token") || "";
const $ = (id) => document.getElementById(id);
const editor = $("editor");
const statusEl = $("status");
const consoleEl = $("console");
const returnEl = $("return");

let lastWasm = null;
let compileSeq = 0;
let running = false;

const examples = {
  "Hello": `fn main() -> i32 {
    print(1 + 2 * 3);
    0
}
`,
  "Factorial": `fn fact(n: i32) -> i32 {
    if n <= 1 { 1 } else { n * fact(n - 1) }
}

fn main() -> i32 {
    let mut i = 0;
    while i < 6 {
        print(fact(i));
        i = i + 1;
    }
    0
}
`,
  "Structs and borrows": `struct Point { x: i32, y: i32 }

fn shift(p: &mut Point, dx: i32, dy: i32) {
    p.x = p.x + dx;
    p.y = p.y + dy;
}

fn main() -> i32 {
    let mut p = Point { x: 2, y: 3 };
    shift(&mut p, 4, 5);
    print(p.x);
    print(p.y);
    p.x + p.y
}
`,
  "Enums and matching": `enum Option<T> { Some(T), None }

fn unwrap_or(value: Option<i32>, fallback: i32) -> i32 {
    match value {
        Some(v) => v,
        None => fallback,
    }
}

fn main() -> i32 {
    let a: Option<i32> = Some(41);
    let b: Option<i32> = None;
    print(unwrap_or(a, 0) + unwrap_or(b, 1));
    0
}
`,
  "Generics and traits": `trait Describe {
    fn describe(self) -> i32;
}

impl Describe for i32 {
    fn describe(self) -> i32 { self * 2 }
}

fn identity<T>(value: T) -> T { value }

struct Box<T> { value: T }

fn main() -> i32 {
    let b = Box { value: identity(21) };
    print(b.value.describe());
    0
}
`,
  "Patterns and loops": `enum Token { Word(i32), End }

fn score(token: Token) -> i32 {
    match token {
        Word(n) => n * n,
        End => 0,
    }
}

fn main() -> i32 {
    let mut total = 0;
    let mut i = 0;
    while i < 4 {
        total = total + score(Word(i));
        i = i + 1;
    }
    print(total);
    total
}
`,
  "Strings": `fn main() -> i32 {
    print("aster");
    print("wasm + ssa");
    0
}
`,
};

function setStatus(text, kind) {
  statusEl.textContent = text;
  statusEl.className = "status " + (kind || "idle");
}

function appendOutput(text) {
  consoleEl.textContent += text;
  if (consoleEl.textContent.length > 400000) {
    consoleEl.textContent = consoleEl.textContent.slice(-300000);
  }
}

function showTab(name) {
  document.querySelectorAll(".tab").forEach((tab) => {
    tab.classList.toggle("active", tab.dataset.tab === name);
  });
  document.querySelectorAll(".tab-body").forEach((body) => {
    body.classList.toggle("active", body.id === "tab-" + name);
  });
}

document.querySelectorAll(".tab").forEach((tab) => {
  tab.addEventListener("click", () => showTab(tab.dataset.tab));
});

const exampleSelect = $("examples");
Object.keys(examples).forEach((name) => {
  const option = document.createElement("option");
  option.value = name;
  option.textContent = name;
  exampleSelect.appendChild(option);
});
exampleSelect.addEventListener("change", () => {
  editor.value = examples[exampleSelect.value] || "";
  lastWasm = null;
  consoleEl.textContent = "";
  returnEl.textContent = "";
  setStatus("loaded example", "idle");
});

editor.addEventListener("keydown", (event) => {
  if (event.key === "Tab") {
    event.preventDefault();
    const start = editor.selectionStart;
    const end = editor.selectionEnd;
    editor.value = editor.value.slice(0, start) + "    " + editor.value.slice(end);
    editor.selectionStart = editor.selectionEnd = start + 4;
  }
  if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
    event.preventDefault();
    compileAndRun();
  }
});

function renderDiagnostics(diagnostics) {
  const root = $("diagnostics");
  root.textContent = "";
  if (!diagnostics || diagnostics.length === 0) {
    const p = document.createElement("p");
    p.className = "muted";
    p.textContent = "No diagnostics.";
    root.appendChild(p);
    return;
  }
  for (const diag of diagnostics) {
    const item = document.createElement("div");
    item.className = "diag " + (diag.severity === "warning" ? "warning" : "");
    const head = document.createElement("div");
    head.className = "diag-head";
    const stage = document.createElement("span");
    stage.className = "stage";
    stage.textContent = diag.stage + " · line " + diag.line + ":" + diag.column;
    const sev = document.createElement("span");
    sev.className = "stage";
    sev.textContent = diag.severity;
    head.appendChild(stage);
    head.appendChild(sev);
    const message = document.createElement("div");
    message.className = "message";
    message.textContent = diag.message;
    item.appendChild(head);
    item.appendChild(message);
    if (diag.rendered) {
      const pre = document.createElement("pre");
      pre.textContent = diag.rendered;
      item.appendChild(pre);
    }
    root.appendChild(item);
  }
}

function renderPasses(passes) {
  const root = $("passes");
  root.textContent = "";
  const header = document.createElement("div");
  header.className = "pass header";
  header.innerHTML = "<span>pass</span><span>blocks</span><span>insts</span><span>values</span>";
  root.appendChild(header);
  for (const pass of passes || []) {
    const row = document.createElement("div");
    row.className = "pass";
    const cells = [pass.name, pass.blocks, pass.insts, pass.values];
    for (const cell of cells) {
      const span = document.createElement("span");
      span.textContent = String(cell);
      row.appendChild(span);
    }
    root.appendChild(row);
  }
}

function wasmPreview(bytes) {
  if (!bytes) return "";
  const parts = [];
  const limit = Math.min(bytes.length, 2048);
  for (let i = 0; i < limit; i++) {
    parts.push(bytes[i].toString(16).padStart(2, "0"));
  }
  return parts.join(" ") + (bytes.length > limit ? " … (" + bytes.length + " bytes)" : "");
}

function renderReport(report) {
  renderDiagnostics(report.diagnostics || []);
  $("tokens").textContent = (report.tokens || []).join("\n");
  $("types").textContent = report.types || "";
  $("ssa").textContent = report.ir || "";
  $("optimized").textContent = report.optimized_ir || "";
  renderPasses(report.passes || []);
  lastWasm = null;
  if (report.wasm_b64) {
    const raw = atob(report.wasm_b64);
    const bytes = new Uint8Array(raw.length);
    for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
    lastWasm = bytes;
  }
  $("wasm").textContent = wasmPreview(lastWasm);
  if (!report.ok) {
    const first = (report.diagnostics || [])[0];
    setStatus(first ? first.stage + " error" : "compile failed", "error");
  } else {
    setStatus("compiled · " + (lastWasm ? lastWasm.length + " bytes wasm" : "no main"), "ok");
  }
}

async function compileSource() {
  const source = editor.value;
  const seq = ++compileSeq;
  setStatus("compiling…", "busy");
  const started = performance.now();
  const response = await fetch("/api/compile?token=" + encodeURIComponent(token) + "&optimize=1", {
    method: "POST",
    headers: { "content-type": "text/plain; charset=utf-8", "x-aster-token": token },
    body: source,
  });
  if (!response.ok) {
    throw new Error("compile request failed: HTTP " + response.status);
  }
  const report = await response.json();
  if (seq !== compileSeq) return null;
  $("timing").textContent = Math.round(performance.now() - started) + " ms";
  renderReport(report);
  return report;
}

async function runWasm(bytes) {
  let output = "";
  let instance = null;
  const limit = 400000;
  const emit = (text) => {
    output += text + "\n";
    if (output.length > limit) throw new Error("output limit exceeded");
  };
  const decoder = new TextDecoder();
  const imports = {
    env: {
      print_i32: (value) => emit(String(value | 0)),
      print_i64: (value) => emit(String(value)),
      print_f64: (value) => emit(String(value)),
      print_bool: (value) => emit(value ? "true" : "false"),
      print_str: (ptr) => {
        const memory = instance.exports.memory;
        const view = new DataView(memory.buffer);
        const len = view.getUint32(ptr, true);
        const bytes = new Uint8Array(memory.buffer, ptr + 4, len);
        emit(decoder.decode(bytes));
      },
      print_unit: () => emit("()"),
      src_len: () => new TextEncoder().encode(editor.value).length,
      src_byte: (index) => {
        const bytes = new TextEncoder().encode(editor.value);
        return index >= 0 && index < bytes.length ? bytes[index] : -1;
      },
    },
  };
  const result = await WebAssembly.instantiate(bytes, imports);
  instance = result.instance;
  if (!instance.exports.main) {
    throw new Error("the module has no exported `main` (did you define `fn main`?)");
  }
  const value = instance.exports.main();
  return { output, value };
}

async function compileAndRun() {
  if (running) return;
  running = true;
  $("compile").disabled = true;
  $("run").disabled = true;
  consoleEl.textContent = "";
  returnEl.textContent = "";
  try {
    const report = await compileSource();
    if (!report || !report.ok || !lastWasm) {
      document.body.dataset.testStatus = "compile-error";
      document.body.dataset.testDiagnostics = (report && report.diagnostics || [])
        .map((diag) => diag.message)
        .join(" | ");
      showTab("diagnostics");
      return;
    }
    setStatus("running wasm…", "busy");
    const { output, value } = await runWasm(lastWasm);
    consoleEl.textContent = output;
    if (value !== undefined) {
      returnEl.textContent = "main returned " + String(value);
    }
    setStatus("ran wasm", "ok");
    document.body.dataset.testStatus = "ran";
    document.body.dataset.testOutput = output;
    document.body.dataset.testReturn = value === undefined ? "" : String(value);
    showTab("output");
  } catch (error) {
    appendOutput("runtime error: " + error.message);
    setStatus("runtime error", "error");
    document.body.dataset.testStatus = "runtime-error";
    document.body.dataset.testError = error.message;
    showTab("output");
  } finally {
    running = false;
    $("compile").disabled = false;
    $("run").disabled = false;
  }
}

$("compile").addEventListener("click", async () => {
  try {
    await compileSource();
  } catch (error) {
    setStatus("compile failed", "error");
    appendOutput(String(error));
  }
});

$("run").addEventListener("click", compileAndRun);

$("format").addEventListener("click", async () => {
  try {
    setStatus("formatting…", "busy");
    const response = await fetch("/api/format?token=" + encodeURIComponent(token), {
      method: "POST",
      headers: { "content-type": "text/plain; charset=utf-8", "x-aster-token": token },
      body: editor.value,
    });
    const text = await response.text();
    if (!response.ok) {
      setStatus("format error", "error");
      appendOutput(text);
      return;
    }
    editor.value = text;
    setStatus("formatted", "ok");
  } catch (error) {
    setStatus("format failed", "error");
  }
});

function startSse() {
  if (!token) {
    $("sse").textContent = "sse: no token";
    $("sse").className = "sse warn";
    return;
  }
  try {
    const source = new EventSource("/events?token=" + encodeURIComponent(token));
    source.addEventListener("ready", () => {
      $("sse").textContent = "sse: connected";
      $("sse").className = "sse ok";
    });
    source.addEventListener("compile", (event) => {
      try {
        const data = JSON.parse(event.data);
        $("sse").textContent = "sse: " + data.status;
      } catch (_) {
        $("sse").textContent = "sse: event";
      }
    });
    source.onerror = () => {
      $("sse").textContent = "sse: reconnecting";
      $("sse").className = "sse warn";
    };
  } catch (_) {
    $("sse").textContent = "sse: unavailable";
    $("sse").className = "sse warn";
  }
}

if (!token) {
  setStatus("missing token", "error");
  appendOutput("The Playground URL must include a token. Restart the launcher to get a fresh URL.");
} else {
  editor.value = examples["Hello"];
  if (params.get("run") === "1") {
    $("sse").textContent = "sse: paused for smoke test";
  } else {
    startSse();
  }
  if (params.get("run") === "1") {
    compileAndRun().catch((error) => {
      document.body.dataset.testStatus = "runtime-error";
      document.body.dataset.testError = String(error);
    });
  } else {
    compileSource()
      .then((report) => {
        if (report && report.ok) {
          document.body.dataset.testStatus = "compiled";
          showTab("output");
        }
      })
      .catch(() => setStatus("ready", "idle"));
  }
}
