import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { transform } from "sucrase";
import * as choices from "../src/approvalChoices.ts";

const source = readFileSync(new URL("../src/phone/PhoneCommandCard.tsx", import.meta.url), "utf8");
const code = transform(source.replace(/^import .*;\n/gm, "").replace("export ", ""), {
  transforms: ["typescript", "jsx"], jsxRuntime: "classic",
}).code;

// Mirror the approval card harness. The browser owns the modal and layout.
function harness(detail = "swift test", risky = false) {
  const state = [], decisions = [];
  let cursor = 0;
  const deps = {
    React: { createElement: (type, props, ...children) => ({ type, props: props ?? {}, children }) },
    Avatar: "avatar", useBackLayer() {}, useLayoutEffect() {}, useId: () => "sheet", useRef: () => ({ current: null }),
    useState(value) {
      const index = cursor++;
      if (!(index in state)) state[index] = value;
      return [state[index], next => { state[index] = next; }];
    },
    ...choices,
  };
  const Card = new Function(...Object.keys(deps), code + ";return PhoneCommandCard")(...Object.values(deps));
  const action = { kind: "command", risky, detail };
  function render(disabled = false) {
    cursor = 0;
    const tree = Card({ look: {}, action, name: "Builder", disabled, decide: answer => decisions.push(answer) });
    const nodes = [];
    function walk(node) {
      if (Array.isArray(node)) return node.forEach(walk);
      if (!node?.props) return;
      nodes.push(node);
      node.children.forEach(walk);
    }
    walk(tree);
    return nodes;
  }
  return { render, action, decisions };
}

test("phone commands preview above the actions and dismiss without deciding", () => {
  const { render, action, decisions } = harness("swift test", true);
  const initial = render();
  const preview = initial.find(n => n.type === "code");
  assert.equal(preview.children[0], action.detail);
  assert.ok(initial.indexOf(preview) < initial.findIndex(n => n.props["data-answer"]));
  assert.ok(!initial.some(n => n.type === "pre"));
  assert.deepEqual(initial.map(n => n.props["data-answer"]).filter(Boolean), ["deny", "always", "once"]);
  assert.ok(initial.some(n => n.children.includes(choices.scopeLine("Builder", action))));
  initial.find(n => n.props["aria-expanded"] === false).props.onClick();
  const open = render();
  assert.equal(open.find(n => n.type === "pre").children[0], action.detail);
  open.find(n => n.type === "dialog").props.onClose();
  const closed = render();
  assert.ok(!closed.some(n => n.type === "pre"));
  assert.equal(closed.find(n => n.type === "code").children[0], action.detail);
  assert.deepEqual(decisions, []);
});

test("persistent approval requires confirmation and respects disabled state", () => {
  const { render, decisions } = harness();
  render().find(n => n.props["data-answer"] === "always").props.onClick();
  assert.deepEqual(decisions, []);
  const confirm = disabled => render(disabled).find(n => n.children.includes("Confirm always"));
  assert.equal(confirm(true).props.disabled, true);
  confirm(false).props.onClick();
  assert.deepEqual(decisions, ["always"]);
});

test("a long non-risky command marks the cutoff and opens the exact full command", () => {
  const { render, action, decisions } = harness("cd project\n  swift build\nswift test\n" + "x".repeat(10000));
  const closed = render();
  assert.equal(closed.find(n => n.type === "code").children[0], "cd project\n  swift build\nswift test");
  assert.ok(closed.some(n => n.children.includes("… Show full command")));
  const preview = closed.find(n => n.props.className === "ph-command-preview");
  assert.equal(preview.props["aria-expanded"], false);
  preview.props.onClick();
  assert.equal(render().find(n => n.type === "pre").children[0], action.detail);
  assert.deepEqual(decisions, []);
});

test("a short non-risky command is visible in full without a cutoff hint", () => {
  const { render, action } = harness("git status --short");
  const closed = render();
  assert.equal(closed.find(n => n.type === "code").children[0], action.detail);
  assert.ok(!closed.some(n => n.children.includes("… Show full command")));
  assert.ok(!closed.some(n => n.type === "pre"));
});
