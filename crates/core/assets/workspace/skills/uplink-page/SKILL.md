---
name: uplink-page
description: Write an HTML page for the person to view in uplink's side pane — a dashboard, a chart, a checklist they can tick — that reads and acts on your unit through `window.uplink`. Use when something is better seen or clicked than read as text.
---

# A page in the pane

Any `.html` file in your unit's folder (two levels down at most) is a page. The person opens it from ⌘K: `@`, then the page's file name. The pane reloads it each time you write the file, so rewrite it as things change.

The page is one self-contained file. Scripts and styles may come from a CDN; links to the web open in the person's browser, not in the pane. Follow `prefers-color-scheme`: the app has light and dark themes.

## The bridge

Every page has `window.uplink`, bound to the unit whose folder holds the page:

```js
const unit = await uplink.unit();
// { slug, title, live, next, tasks: [{ index, who, what, done }], prs: [{ label, url, title, state }] }

await uplink.tick(index);         // tick the task; tick(index, false) unticks it
await uplink.send("build the chart for May too");   // typed at your prompt
```

Each call returns a promise and throws on a failure. Read `uplink.unit()` again after a tick, and every few seconds when the page shows tasks, so it stays current.

`send` reaches you as if the person typed it. Use it for buttons that ask you for work. Say on the button what it sends.
