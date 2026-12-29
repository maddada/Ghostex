/* A Live page draws its boxes again on every update of the page ("Send this one", each look at how the agent gets on). The caret, the selection, the undo history and an input method's open word all live in the box's own nodes, so the box someone types in has to keep them (renderBox in ../kit.rs). */
import { readFileSync } from "node:fs";
import { expect, test } from "vitest";

class Node_ {
  nodeType = 1;
  parentNode: Node_ | null = null;
  childNodes: Node_[] = [];
  attributes: Record<string, string> = {};
  classList = { add() {}, toggle() {} };
  listeners: Record<string, ((event: object) => void)[]> = {};
  innerHTML = "";
  hidden = false;
  scrollTop = 0;
  className = "";
  nodeValue = "";
  constructor(public tagName = "") {}
  get firstChild() { return this.childNodes[0] ?? null; }
  get lastChild() { return this.childNodes.at(-1) ?? null; }
  beside(step: number) { const all = this.parentNode?.childNodes ?? []; return all[all.indexOf(this) + step] ?? null; }
  get nextSibling() { return this.beside(1); }
  get previousSibling() { return this.beside(-1); }
  set textContent(value: string) { this.childNodes = []; if (value) this.append(value); }
  append(...nodes: (Node_ | string)[]) { for (const node of nodes) this.put(this.childNodes.length, node); }
  before(node: Node_ | string) { this.parentNode!.put(this.parentNode!.childNodes.indexOf(this), node); }
  after(node: Node_ | string) { this.parentNode?.put(this.parentNode.childNodes.indexOf(this) + 1, node); }
  put(at: number, node: Node_ | string) {
    const child = typeof node === "string" ? textNode(node) : node;
    child.parentNode = this;
    this.childNodes.splice(at, 0, child);
  }
  setAttribute(name: string, value: string) { this.attributes[name] = value; }
  getAttribute(name: string) { return this.attributes[name] ?? null; }
  hasAttribute(name: string) { return name in this.attributes; }
  querySelectorAll() { return this.childNodes.filter((node) => node.hasAttribute("data-ref")); }
  contains(node: Node_) { return node === this || this.childNodes.includes(node); }
  addEventListener(type: string, run: (event: object) => void) { (this.listeners[type] ??= []).push(run); }
  dispatchEvent(event: { type: string }) { for (const run of this.listeners[event.type] ?? []) run(event); return true; }
}
function textNode(value: string) { const node = new Node_(); node.nodeType = 3; node.nodeValue = value; return node; }

/* The page's own functions, as the page gets them. */
const kit = readFileSync(new URL("../kit.rs", import.meta.url), "utf8");
const script = kit.slice(kit.indexOf("var ZW="), kit.indexOf("/* The picture behind a reference"));
const document = { activeElement: null, createElement: (tag: string) => new Node_(tag.toUpperCase()) };
const el = (tag: string, cls?: string) => Object.assign(new Node_(tag.toUpperCase()), { className: cls ?? "" });
const page = new Function("document", "el", "location", "getSelection", "IMAGE_ICON", "AGENT_ICON", "REF_VISUAL",
  `${script};return{richBox:richBox,renderBox:renderBox,whenWritten:whenWritten,finishWord:finishWord};`,
)(document, el, { pathname: "/visual/x" }, () => null, "", "", {});

function box(value: string) {
  const area = Object.assign(new Node_("TEXTAREA"), { value, readOnly: false, placeholder: "", className: "gx-text" }) as Node_ & { value: string; __gxBox: Node_ };
  new Node_("DIV").append(area);
  page.richBox(area);
  return { area, ed: area.__gxBox };
}

test("an update leaves a box alone that shows its text already", () => {
  for (const value of ["one two", "a line\nand an empty one\n", "see [Image #1](/a.png) here", "[Image #1](/a.png)", ""]) {
    const { area, ed } = box(value);
    const before = [...ed.childNodes];
    page.renderBox(area);
    expect(ed.childNodes.length).toBe(before.length);
    ed.childNodes.forEach((node, i) => expect(node).toBe(before[i]));
  }
});

test("a text the page itself changed is drawn", () => {
  const { area, ed } = box("mine");
  area.value = "from another device";
  page.renderBox(area);
  expect(ed.childNodes.map((node) => node.nodeValue)).toEqual(["from another device"]);
});

test("an update does not touch a box with an input method's word open", () => {
  const { area, ed } = box("start ");
  const typed = ed.firstChild!;
  ed.dispatchEvent({ type: "compositionstart" });
  typed.nodeValue = "start にほん";
  page.renderBox(area);
  expect(ed.firstChild).toBe(typed);
  typed.nodeValue = "start 日本";
  ed.dispatchEvent({ type: "compositionend" });
  expect(ed.firstChild).toBe(typed);
  expect(area.value).toBe("start 日本");
});

test("a mention picked while a word is open shows at once, and what is typed after it stays", () => {
  const { area, ed } = box("hi ");
  ed.dispatchEvent({ type: "compositionstart" });
  ed.firstChild!.nodeValue = "hi @ab";
  page.finishWord(ed);
  expect(area.value).toBe("hi @ab");
  area.value = "hi @abby ";
  page.renderBox(area);
  expect(ed.firstChild!.nodeValue).toBe("hi @abby ");
  ed.firstChild!.nodeValue = "hi @abby and more";
  ed.dispatchEvent({ type: "compositionend" });
  expect(area.value).toBe("hi @abby and more");
});

test("the reader's own text in an open word is never taken for the page's", () => {
  const { area, ed } = box("a");
  ed.dispatchEvent({ type: "compositionstart" });
  ed.firstChild!.nodeValue = "ab";
  ed.dispatchEvent({ type: "input" });
  ed.firstChild!.nodeValue = "abc";
  ed.dispatchEvent({ type: "compositionend" });
  expect(area.value).toBe("abc");
  expect(ed.firstChild!.nodeValue).toBe("abc");
});

test("a word whose end is never told ends with the box, and what waited goes on", async () => {
  for (const end of ["blur", "locked"]) {
    const { area, ed } = box("a");
    let ran = 0;
    ed.dispatchEvent({ type: "compositionstart" });
    ed.firstChild!.nodeValue = "ab";
    page.whenWritten(area, () => ran++);
    expect(ran).toBe(0);
    if (end === "blur") ed.dispatchEvent({ type: "blur" });
    else { area.readOnly = true; page.renderBox(area); }
    await new Promise((done) => setTimeout(done, 5));
    expect(ran).toBe(1);
    expect(area.value).toBe(end === "blur" ? "ab" : "a");
    expect(ed.firstChild!.nodeValue).toBe(area.value);
  }
});
