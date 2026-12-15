import React from "react";
import { Img, interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";
import { Creature, fnv } from "./creature";
import { C, MONO, SANS } from "./theme";
import icon from "../../../crates/ui/assets/icon/app.svg";

export type Unit = {
  slug: string;
  title: string;
  ctx: string;
  who: "you" | "agent" | string | null;
  done: number;
  total: number;
  age: string;
  working?: boolean;
  prs?: [string, string, "open" | "merged"][];
};

// The moment a working unit finishes and lands on you, and the moment the selection follows it.
export const FINISH = 120;
export const MOVE = 155;

const FOCUS: Unit[] = [
  {
    slug: "todo-app-attempt-47",
    title: "Todo app, attempt #47",
    ctx: "decide if done means done",
    who: "you",
    done: 8,
    total: 9,
    age: "now",
    prs: [
      ["Todo: a todo for adding todos", "acme/todo#46", "merged"],
      ["Todo: mark \u201cmark as done\u201d as done", "acme/todo#47", "open"],
    ],
  },
  {
    slug: "teach-the-ci-to-love-again",
    title: "Teach the CI to love again",
    ctx: "rerun until green",
    who: "agent",
    working: true,
    done: 5,
    total: 7,
    age: "2h",
    prs: [
      ["CI: retry the retry", "acme/ci#86", "merged"],
      ["CI: green, honestly this time", "acme/ci#88", "open"],
    ],
  },
  { slug: "rename-utils-to-utils2", title: "Rename utils.ts to utils2.ts", ctx: "argue about the name", who: "sam", done: 5, total: 6, age: "1d" },
  {
    slug: "rewrite-it-in-rust",
    title: "Rewrite it in Rust",
    ctx: "rewrite the Rust in Rust",
    who: "agent",
    working: true,
    done: 2,
    total: 8,
    age: "3h",
  },
];

const DECK: Unit[] = [
  { slug: "center-the-div", title: "Center the div", ctx: "confirm: centred on my machine", who: "you", done: 6, total: 9, age: "2d" },
  { slug: "fix-the-bug-the-fix-caused", title: "Fix the bug the fix caused", ctx: "bisect 4,096 commits", who: "agent", working: true, done: 3, total: 10, age: "3d" },
  { slug: "make-the-logo-bigger", title: "Make the logo bigger", ctx: "make it pop", who: "alex", done: 4, total: 5, age: "5d" },
  { slug: "read-the-docs", title: "Read the docs", ctx: "No open tasks", who: null, done: 10, total: 10, age: "16d" },
];

export const Board: React.FC = () => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const finished = frame >= FINISH;
  const focus = FOCUS.map((u, i) =>
    i === 1 && finished
      ? { ...u, working: false, who: "you", ctx: "review: green, honestly → ci#88", done: 6, age: "now" }
      : u,
  );
  const selected = frame >= MOVE ? 1 : 0;
  const all = [...focus, ...DECK];
  const onYou = all.filter((u) => u.who === "you").length;
  const working = all.filter((u) => u.working).length;
  const flash = interpolate(frame, [FINISH, FINISH + 6, FINISH + 40], [0, 1, 0], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  const swap = spring({ frame: frame - MOVE, fps, config: { damping: 200 } });
  const preview = focus[selected];

  return (
    <div
      style={{
        width: 1640,
        height: 900,
        background: C.scrim,
        borderRadius: 22,
        boxShadow: "0 40px 120px rgba(10,14,30,0.35), 0 0 0 1px rgba(14,18,34,0.10)",
        overflow: "hidden",
        fontFamily: SANS,
        color: C.ink,
        display: "flex",
        flexDirection: "column",
      }}
    >
      <div style={{ height: 64, display: "flex", alignItems: "center", gap: 22, padding: "0 26px", fontSize: 19 }}>
        <div style={{ display: "flex", gap: 9 }}>
          {["#FF5F57", "#FEBC2E", "#28C840"].map((c) => (
            <div key={c} style={{ width: 14, height: 14, borderRadius: 7, background: c }} />
          ))}
        </div>
        <Img src={icon} style={{ width: 34, height: 34, marginLeft: 6 }} />
        <span style={{ fontWeight: 600, color: C.secondary }}>Uplink</span>
        <span style={{ fontWeight: 700, fontSize: 22 }}>Board</span>
        <Count color={C.yourTurn} n={onYou} label="on you" bump={flash} />
        <Count color={C.working} n={working} label="working" />
        <Count color={C.owed} n={2} label="owed" />
        <div style={{ flex: 1 }} />
        {[
          ["All", 8],
          ["@you", onYou],
          ["@agent", working],
        ].map(([l, n], i) => (
          <div
            key={l}
            style={{
              padding: "6px 14px",
              borderRadius: 9,
              background: i === 0 ? "rgba(45,107,214,0.12)" : C.raised,
              border: i === 0 ? "1px solid rgba(45,107,214,0.45)" : "1px solid transparent",
              fontSize: 16,
              color: C.secondary,
            }}
          >
            {l} <span style={{ fontFamily: MONO, marginLeft: 4 }}>{n}</span>
          </div>
        ))}
      </div>
      <div style={{ flex: 1, display: "flex", padding: "0 18px 18px 0", gap: 14, minHeight: 0 }}>
        <Rail />
        <div style={{ flex: 1, display: "flex", flexDirection: "column", gap: 14 }}>
          <Lane name="Focus" color={C.working} note="4 of 5 · until Sunday" units={focus} start={8} selected={selected} flashAt={1} flash={flash} />
          <Lane name="On deck" color={C.yourTurn} units={DECK} start={28} />
        </div>
        <Preview unit={preview} swap={frame >= MOVE ? swap : 1} />
      </div>
    </div>
  );
};

const Count: React.FC<{ color: string; n: number; label: string; bump?: number }> = ({ color, n, label, bump = 0 }) => (
  <span style={{ display: "flex", alignItems: "center", gap: 8, color: C.secondary, fontSize: 18 }}>
    <span style={{ width: 10, height: 10, borderRadius: 5, background: color }} />
    <span style={{ display: "inline-block", transform: `scale(${1 + bump * 0.35})`, color: bump > 0.05 ? color : undefined, fontWeight: bump > 0.05 ? 700 : 400 }}>
      {n}
    </span>
    {label}
  </span>
);

const Rail: React.FC = () => (
  <div style={{ width: 72, display: "flex", flexDirection: "column", alignItems: "center", gap: 18, paddingTop: 8 }}>
    <div style={{ width: 44, height: 44, borderRadius: 11, background: C.working, color: "white", fontWeight: 700, fontSize: 20, display: "flex", alignItems: "center", justifyContent: "center" }}>
      A
    </div>
    {[
      "M4 13l3-8h10l3 8v6H4z M4 13h5l1 2h4l1-2h5",
      "M3 5h7a2 2 0 0 1 2 2v12a2 2 0 0 0-2-2H3z M21 5h-7a2 2 0 0 0-2 2v12a2 2 0 0 1 2-2h7z",
      "M4 6h16v14H4z M4 10h16 M8 3v5 M16 3v5",
    ].map((d, i) => (
      <div key={d} style={{ width: 44, height: 44, borderRadius: 11, background: i === 0 ? C.raised : undefined, display: "flex", alignItems: "center", justifyContent: "center" }}>
        <svg width={26} height={26} viewBox="0 0 24 24" fill="none" stroke={i === 0 ? C.working : C.secondary} strokeWidth={1.7} strokeLinejoin="round">
          <path d={d} />
        </svg>
      </div>
    ))}
  </div>
);

const Lane: React.FC<{
  name: string;
  color: string;
  note?: string;
  units: Unit[];
  start: number;
  selected?: number;
  flashAt?: number;
  flash?: number;
}> = ({ name, color, note, units, start, selected, flashAt, flash = 0 }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  return (
    <div style={{ background: C.card, borderRadius: 14, border: `1px solid ${C.border}`, padding: "14px 8px 8px" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 12, padding: "2px 18px 10px", fontSize: 20 }}>
        <span style={{ width: 11, height: 11, borderRadius: 6, background: color, boxShadow: `0 0 10px ${color}` }} />
        <span style={{ fontWeight: 650 }}>{name}</span>
        <span style={{ fontFamily: MONO, fontSize: 15, padding: "2px 9px", borderRadius: 7, background: C.raised, color: C.secondary }}>{units.length}</span>
        <div style={{ flex: 1 }} />
        {note && <span style={{ color: C.secondary, fontSize: 17 }}>{note}</span>}
      </div>
      {units.map((u, i) => {
        const p = spring({ frame: frame - start - i * 4, fps, config: { damping: 18, mass: 0.6 } });
        return (
          <div key={u.slug} style={{ opacity: p, transform: `translateY(${(1 - p) * 30}px)` }}>
            <Row unit={u} selected={selected === i} flash={flashAt === i ? flash : 0} />
          </div>
        );
      })}
    </div>
  );
};

const Row: React.FC<{ unit: Unit; selected: boolean; flash: number }> = ({ unit, selected, flash }) => {
  const person = unit.who && unit.who !== "agent" ? unit.who : null;
  const tint = unit.working ? C.working : unit.who === "you" ? C.yourTurn : unit.who === "agent" ? C.working : unit.who ? C.owed : C.tertiary;
  const stale = parseInt(unit.age) >= 15 && unit.age.endsWith("d");
  return (
    <div
      style={{
        display: "flex",
        alignItems: "center",
        gap: 16,
        padding: "13px 18px",
        borderRadius: 10,
        background: selected ? "rgba(45,107,214,0.10)" : `rgba(154,98,0,${0.14 * flash})`,
        border: `1.5px solid ${selected ? "rgba(45,107,214,0.45)" : "transparent"}`,
      }}
    >
      <div style={{ position: "relative", width: 54, height: 54 }}>
        <Creature slug={unit.slug} size={54} live={unit.working ? C.working : undefined} />
        {person && (
          <div style={{ position: "absolute", right: -6, bottom: -6, width: 24, height: 24, borderRadius: 12, background: "white", padding: 2 }}>
            <Person who={person} />
          </div>
        )}
      </div>
      <div style={{ flex: 1, minWidth: 0 }}>
        <div style={{ fontSize: 22, fontWeight: 600, whiteSpace: "nowrap" }}>{unit.title}</div>
        <div style={{ fontSize: 18, color: C.secondary, marginTop: 4, whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>
          {unit.who && unit.who !== "you" && unit.who !== "agent" ? `${unit.who}: ` : ""}
          {unit.ctx}
        </div>
      </div>
      <div style={{ display: "flex", flexDirection: "column", alignItems: "flex-end", gap: 8 }}>
        <Pips done={unit.done} total={unit.total} color={stale ? C.danger : tint} />
        <span style={{ fontFamily: MONO, fontSize: 15, color: stale ? C.danger : unit.age === "now" ? C.yourTurn : C.secondary }}>
          {unit.working ? "working" : unit.age}
        </span>
      </div>
    </div>
  );
};

const Pips: React.FC<{ done: number; total: number; color: string }> = ({ done, total, color }) => {
  const lit = Math.round((done / total) * 10);
  return (
    <div style={{ display: "flex", gap: 3 }}>
      {Array.from({ length: 10 }, (_, i) => (
        <div key={i} style={{ width: 8, height: 15, borderRadius: 2.5, background: i < lit ? color : C.pipEmpty }} />
      ))}
    </div>
  );
};

const Preview: React.FC<{ unit: Unit; swap: number }> = ({ unit, swap }) => {
  const mine = unit.who === "you";
  const [a, b] = mine ? ["#9A6200", "#7E9A22"] : ["#2D6BD6", "#6A4BD6"];
  const next = mine ? unit.ctx : "the agent is on it";
  return (
    <div style={{ width: 520, background: C.card, borderRadius: 14, border: `1px solid ${C.border}`, overflow: "hidden", opacity: 0.4 + 0.6 * swap }}>
      <div style={{ background: `linear-gradient(115deg, ${a}, ${b})`, padding: "30px 32px 28px", color: "white" }}>
        <div style={{ display: "flex", gap: 20, alignItems: "center", transform: `translateX(${(1 - swap) * 24}px)` }}>
          <Creature slug={unit.slug} size={74} live={unit.working ? "white" : undefined} />
          <div>
            <div style={{ fontSize: 17, opacity: 0.85 }}>{mine ? "Your turn" : "Agent working"}</div>
            <div style={{ fontSize: 30, fontWeight: 700, marginTop: 2 }}>{unit.title}</div>
          </div>
        </div>
        <div style={{ display: "flex", gap: 10, marginTop: 22 }}>
          {[`${unit.done} / ${unit.total} done`, mine ? "1 you" : "1 agent", `${unit.prs?.filter((p) => p[2] === "open").length ?? 0} PR open`].map((t) => (
            <span key={t} style={{ background: "rgba(255,255,255,0.18)", borderRadius: 18, padding: "6px 16px", fontSize: 17, fontWeight: 600 }}>
              {t}
            </span>
          ))}
        </div>
        <div style={{ height: 6, borderRadius: 3, background: "rgba(255,255,255,0.25)", marginTop: 20 }}>
          <div style={{ height: 6, borderRadius: 3, background: "white", width: `${(unit.done / unit.total) * 100}%` }} />
        </div>
      </div>
      <div style={{ padding: "24px 32px" }}>
        <div style={{ fontSize: 16, color: C.tertiary }}>Up next</div>
        <div style={{ display: "flex", gap: 12, alignItems: "center", marginTop: 10, fontSize: 19 }}>
          <div style={{ width: 26, height: 26 }}>{mine ? <Person who="you" /> : <Creature slug={unit.slug} size={26} />}</div>
          {next}
        </div>
        <div style={{ fontSize: 16, color: C.tertiary, marginTop: 28 }}>Pull requests</div>
        {(unit.prs ?? []).map(([title, ref, state]) => (
          <div key={ref} style={{ display: "flex", gap: 14, alignItems: "center", border: `1px solid ${C.border}`, borderRadius: 12, padding: "14px 16px", marginTop: 12 }}>
            <span style={{ width: 10, height: 10, borderRadius: 5, background: state === "open" ? C.ok : C.owed }} />
            <div>
              <div style={{ fontSize: 18 }}>{title}</div>
              <div style={{ fontFamily: MONO, fontSize: 15, color: C.working, marginTop: 3 }}>
                {ref} · {state}
              </div>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
};

export const Person: React.FC<{ who: string }> = ({ who }) => {
  const color = who === "you" ? C.yourTurn : `hsl(${250 + (fnv(who) % 60)}, 50%, 50%)`;
  return (
    <svg viewBox="0 0 100 100" width="100%" height="100%">
      <circle cx={50} cy={50} r={50} fill={color} fillOpacity={0.22} />
      <circle cx={50} cy={38} r={17} fill={color} />
      <path d="M 9 78.7 C 16 64, 32 60, 50 60 C 68 60, 84 64, 91 78.7 A 50 50 0 0 1 9 78.7 Z" fill={color} />
    </svg>
  );
};
