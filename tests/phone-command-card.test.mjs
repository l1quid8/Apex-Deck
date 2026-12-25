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
function harness() {
  const state = [], decisions = [];
  let cursor = 0;
  const deps = {
    React: { createElement: (type, props, ...children) => ({ type, props: props ?? {}, children }) },
    Avatar: "avatar", useLayoutEffect() {}, useId: () => "sheet", useRef: () => ({ current: null }),
    useState(value) {
      const index = cursor++;
      if (!(index in state)) state[index] = value;
      return [state[index], next => { state[index] = next; }];
    },
    ...choices,
  };
  const Card = new Function(...Object.keys(deps), code + ";return PhoneCommandCard")(...Object.values(deps));
  const action = { kind: "command", risky: true, detail: "x".repeat(10000) + "\nlast line" };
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

test("phone commands hide long details until opened and dismiss without deciding", () => {
  const { render, action, decisions } = harness();
  const initial = render();
  assert.ok(!initial.some(n => n.type === "pre"));
  assert.deepEqual(initial.map(n => n.props["data-answer"]).filter(Boolean), ["deny", "always", "once"]);
  assert.ok(initial.some(n => n.children.includes(choices.scopeLine("Builder", action))));
  initial.find(n => n.props["aria-expanded"] === false).props.onClick();
  const open = render();
  assert.equal(open.find(n => n.type === "pre").children[0], action.detail);
  open.find(n => n.type === "dialog").props.onClose();
  assert.ok(!render().some(n => n.type === "pre"));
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
