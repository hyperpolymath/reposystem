// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2026 Jonathan D.A. Jewell
//
// Drives the built page (gui/dist/index.html) in Chromium. The Rust side is
// played by a stand-in that records each call; its own tests are in
// gui/src/commands.rs.
//
//   gui/frontend/build.sh && cd gui/frontend/test && bun install && bun run test

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { chromium } from "playwright";

const PAGE = new URL("../../dist/index.html", import.meta.url).href;

const repo = (name) => ({
  id: `repo:gh:acme/${name}`, name, owner: "acme", forge: "gh", default_branch: "main",
  visibility: "public", tags: ["rust"], metadata: {},
});
const GRAPH = {
  repos: [repo("api"), repo("core"), repo("web")],
  edges: [{
    id: "edge:1", from: "repo:gh:acme/web", to: "repo:gh:acme/api", rel: "uses", channel: "api", label: null,
    meta: { created_by: "manual" },
  }],
  groups: [{ id: "group:team", name: "Team", description: null, members: ["repo:gh:acme/api"] }],
  aspects: [{ id: "aspect:security", name: "Security" }],
  annotations: [{
    id: "aa:1", target: "edge:1", aspect_id: "aspect:security", weight: 3, polarity: "risk",
    reason: "<b>no TLS</b>",
  }],
  slots: [{
    id: "slot:box.rt", name: "rt", category: "box", description: "Runs boxes", interface_version: "v1",
    required_capabilities: ["run", "stop"],
  }],
  providers: [{
    id: "provider:box.rt:p1", name: "p1", slot_id: "slot:box.rt", provider_type: "local", repo_id: null,
    external_uri: null, interface_version: "v1", capabilities: ["run", "stop"], priority: 5, is_fallback: true,
  }],
  bindings: [{
    id: "binding:1", consumer_id: "repo:gh:acme/web", slot_id: "slot:box.rt", provider_id: "provider:box.rt:p1",
    mode: "manual",
  }],
  plans: [{
    id: "plan:1", name: "Swap", description: null, scenario_id: "scenario:x", status: "ready",
    overall_risk: "high", operations: [{ op: "file_change" }, { op: "file_change" }],
  }],
  data_dir: "/data",
};

let browser;
let page;
let problems;

beforeAll(async () => {
  const executablePath = process.env.CHROMIUM || undefined;
  browser = await chromium.launch({ executablePath });
});
afterAll(() => browser?.close());

/** Open the page on `graph`. The bridge appears late, as Gossamer's does. */
async function open(graph = GRAPH) {
  await page.addInitScript((graph) => {
    window.calls = [];
    window.answers = {};
    window.current = graph;
    setTimeout(() => {
      window.__gossamer_invoke = async (name, args) => {
        if (name !== "get_graph") window.calls.push([name, args]);
        if (name in window.answers) return window.answers[name];
        return name.endsWith("_graph") && name !== "save_graph" ? window.current : null;
      };
    }, 50);
  }, graph);
  await page.goto(PAGE);
}

beforeEach(async () => {
  page = await browser.newPage({ viewport: { width: 1200, height: 800 } });
  problems = [];
  page.on("pageerror", (e) => problems.push(String(e)));
  page.on("console", (m) => m.type() === "error" && problems.push(m.text()));
});
afterEach(async () => {
  await page.close();
  expect(problems).toEqual([]);
});

const calls = () => page.evaluate(() => window.calls);
const tab = (name) => page.locator(".sidebar button", { hasText: name }).click();
const press = (name) => page.getByRole("button", { name, exact: true }).click();
const details = () => page.locator(".detail");
/** Wait for the text: the page renders on the next frame. */
const sees = (locator, text) => locator.filter({ hasText: text }).first().waitFor();

test("the dashboard counts everything and draws the graph", async () => {
  await open();
  await page.locator(".stat-card").first().waitFor();
  expect(await page.locator(".stat-count").allTextContents()).toEqual(["3", "1", "1", "1", "1"]);
  // 3 repos, a slot and a provider; an edge, a binding and "satisfies".
  expect(await page.locator("g.node").count()).toBe(5);
  expect(await page.locator("line.link").count()).toBe(3);
  const box = await page.locator(".graph-container").boundingBox();
  for (const circle of await page.locator("g.node circle").all()) {
    const c = await circle.boundingBox();
    expect(c.x > box.x && c.x + c.width < box.x + box.width).toBe(true);
    expect(c.y > box.y && c.y + c.height < box.y + box.height).toBe(true);
  }
});

test("an empty graph says what to do", async () => {
  await open({ ...GRAPH, repos: [], edges: [], slots: [], providers: [], bindings: [] });
  await sees(page.locator(".empty"), "reposystem scan");
});

test("each kind of item shows its details, and text stays text", async () => {
  await open();
  for (const [where, item, facts] of [
    ["Repos", "api", ["repo:gh:acme/api", "main", "rust"]],
    ["Edges", "web → api", ["uses", "manual"]],
    ["Groups", "Team", ["group:team", "api"]],
    ["Aspects", "Security on web → api", ["3/3", "risk", "<b>no TLS</b>"]],
    ["Slots", "rt", ["Runs boxes", "run, stop"]],
    ["Slots", "p1", ["5", "yes"]],
    ["Slots", "web → p1", ["binding:1", "manual"]],
    ["Plans", "Swap", ["scenario:x", "high", "2"]],
  ]) {
    await tab(where);
    await page.locator(".item-name").getByText(item, { exact: true }).click();
    for (const fact of facts) await sees(page.locator(".detail-panel"), fact);
  }
});

test("a form calls its command with typed arguments, then shows unsaved changes", async () => {
  await open();
  await tab("Slots");
  await press("Create provider");
  await page.locator("#field-name").fill("p2");
  await page.locator("#field-slot_id").selectOption("slot:box.rt");
  await page.locator("#field-capabilities").fill("run, stop");
  await page.locator("#field-priority").fill("7");
  await page.locator("#field-is_fallback").check();
  await press("Create");
  await sees(page.locator(".unsaved"), "Unsaved changes");
  expect(await calls()).toEqual([["create_provider", {
    name: "p2", slot_id: "slot:box.rt", provider_type: "local", repo_id: "", external_uri: "",
    interface_version: "", capabilities: ["run", " stop"], priority: 7, is_fallback: true,
  }]]);
  expect(await page.locator(".form").count()).toBe(0);

  await press("Save");
  await page.waitForFunction(() => document.querySelector(".unsaved").textContent === "");
  expect((await calls()).at(-1)).toEqual(["save_graph", {}]);
});

test("a number that is not one is refused before anything is called", async () => {
  await open();
  await tab("Aspects");
  await press("Tag aspect");
  await page.locator("#field-weight").fill("lots");
  await press("Create");
  await sees(page.locator(".error-toast"), "must be a whole number");
  expect(await calls()).toEqual([]);
});

test("a command's error is shown, and the form stays filled in", async () => {
  await open();
  await tab("Groups");
  await press("Create group");
  await page.locator("#field-name").fill("Team");
  // How Gossamer delivers an error: as an ordinary answer.
  await page.evaluate(() => (window.answers.create_group = { error: "Group already exists: Team" }));
  await press("Create");
  await sees(page.locator(".error-toast"), "Group already exists: Team");
  expect(await page.locator("#field-name").inputValue()).toBe("Team");
  expect(await page.locator(".unsaved").textContent()).toBe("");
  await press("Dismiss");
  await page.locator(".error-toast").waitFor({ state: "detached" });
});

test("a form opened from an item starts with that item", async () => {
  await open();
  await tab("Repos");
  await page.locator(".item", { hasText: "core" }).click();
  await press("Add edge");
  await page.locator("#field-to").selectOption("repo:gh:acme/api");
  await press("Create");
  await sees(page.locator(".unsaved"), "Unsaved");
  expect(await calls()).toEqual([["add_edge", {
    from: "repo:gh:acme/core", to: "repo:gh:acme/api", rel: "uses", channel: "unknown", label: "",
  }]]);
});

test("the buttons beside items remove the right thing", async () => {
  await open();
  for (const [where, item, button, call] of [
    ["Edges", "web → api", "Remove", ["remove_edge", { edge_id: "edge:1" }]],
    ["Groups", "Team", "Remove api", ["remove_from_group", { group_id: "group:team", repo_id: "repo:gh:acme/api" }]],
    ["Aspects", "Security", "Remove", ["remove_aspect", { annotation_id: "aa:1" }]],
    ["Slots", "web → p1", "Unbind", ["unbind_slot", { binding_id: "binding:1" }]],
  ]) {
    await tab(where);
    await page.locator(".item", { hasText: item }).click();
    await press(button);
    await page.waitForFunction((name) => window.calls.at(-1)?.[0] === name, call[0]);
    expect((await calls()).at(-1)).toEqual(call);
  }
});

test("reloading asks first when there are unsaved changes", async () => {
  await open();
  await press("Reload");
  await page.waitForFunction(() => window.calls.length === 1);

  await tab("Edges");
  await page.locator(".item").click();
  await press("Remove");
  await sees(page.locator(".unsaved"), "Unsaved changes");
  await press("Reload");
  await sees(page.locator(".unsaved"), "drops the unsaved changes");
  await press("Keep editing");
  await sees(page.locator(".unsaved"), "Unsaved changes");
  expect((await calls()).map(([name]) => name)).toEqual(["reload_graph", "remove_edge"]);

  await press("Reload");
  await press("Reload anyway");
  await page.waitForFunction(() => document.querySelector(".unsaved").textContent === "");
  expect((await calls()).at(-1)[0]).toBe("reload_graph");
});

test("a reload that fails leaves the changes marked unsaved", async () => {
  await open();
  await tab("Edges");
  await page.locator(".item").click();
  await press("Remove");
  await sees(page.locator(".unsaved"), "Unsaved changes");
  await page.evaluate(() => (window.answers.reload_graph = { error: "Failed to load graph" }));
  await press("Reload");
  await press("Reload anyway");
  await sees(page.locator(".error-toast"), "Failed to load graph");
  expect(await page.locator(".unsaved").textContent()).toBe("Unsaved changes");
});

test("the page runs no script but its own", async () => {
  await open();
  await page.locator(".stat-card").first().waitFor();
  await page.evaluate(() => {
    const script = document.createElement("script");
    script.textContent = "window.ran = true";
    document.body.append(script);
  });
  expect(await page.evaluate(() => window.ran)).toBeUndefined();
  expect(problems.splice(0).join()).toContain("Content Security Policy");
});

test("searching narrows lists and dims the picture, whatever the case", async () => {
  await open();
  await page.locator("g.node").first().waitFor();
  await page.locator("#search").fill("COR");
  await page.waitForFunction(() => document.querySelectorAll("g.node.dim").length === 4);
  await tab("Repos");
  await page.locator("#search").fill("COR");
  await page.waitForFunction(() => document.querySelectorAll(".item").length === 1);
  await page.locator("#search").fill("zzz");
  await sees(page.locator(".empty"), "Nothing matches");
});

test("dragging moves a node or the picture, and the wheel zooms", async () => {
  await open();
  const core = page.locator("g.node", { hasText: "core" }).locator("circle");
  const web = page.locator("g.node", { hasText: "web" }).locator("circle");
  await core.waitFor();
  const middle = async (l) => {
    const b = await l.boundingBox();
    return [b.x + b.width / 2, b.y + b.height / 2];
  };
  const near = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]) < 2;
  const drag = async ([x, y], dx, dy) => {
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + dx / 2, y + dy / 2);
    await page.mouse.move(x + dx, y + dy);
    await page.mouse.up();
    await page.waitForTimeout(50);
  };

  const [core0, web0] = [await middle(core), await middle(web)];
  await drag(core0, 40, 30);
  expect(near(await middle(core), [core0[0] + 40, core0[1] + 30])).toBe(true);
  expect(near(await middle(web), web0)).toBe(true);
  await sees(details(), "repo:gh:acme/core");

  const box = await page.locator(".graph-container").boundingBox();
  await drag([box.x + 5, box.y + 5], 25, 10);
  expect(near(await middle(web), [web0[0] + 25, web0[1] + 10])).toBe(true);
  // Nothing follows the pointer once the button is up.
  await page.mouse.move(box.x + 300, box.y + 300);
  await page.waitForTimeout(50);
  expect(near(await middle(web), [web0[0] + 25, web0[1] + 10])).toBe(true);

  const wide = (await core.boundingBox()).width;
  await page.mouse.wheel(0, -100);
  await page.waitForTimeout(50);
  expect((await core.boundingBox()).width).toBeGreaterThan(wide);
  await press("Fit");
  await page.waitForTimeout(50);
  expect((await core.boundingBox()).width).toBeCloseTo(wide, 1);
});

test("an answer that is not a graph is reported", async () => {
  await open();
  await page.locator(".stat-card").first().waitFor();
  await page.evaluate(() => (window.answers.reload_graph = { repos: [{ id: "repo:x", name: "\ud800" }] }));
  await press("Reload");
  await sees(page.locator(".error-toast"), "cannot be read");
});
