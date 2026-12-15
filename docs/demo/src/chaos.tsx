import React from "react";
import { AbsoluteFill, interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";
import { MONO, SANS } from "./theme";

// When the pile-up collapses into the logo.
export const COLLAPSE = 158;

type Shell = { x: number; y: number; rot: number; at: number; title: string; lines: string[]; tone?: "ask" | "fail" };

const SHELLS: Shell[] = [
  { x: 70, y: 150, rot: -3, at: 0, title: "claude · api", lines: ["✻ Refactoring the auth middleware…", "  ⎿ Read src/auth.ts (214 lines)", "", "✶ Brewing… (38s · esc to interrupt)"] },
  {
    x: 1180,
    y: 120,
    rot: 2.5,
    at: 8,
    title: "claude · web",
    tone: "ask",
    lines: ["Do you want to make this edit to Toggle.tsx?", "❯ 1. Yes", "  2. Yes, and don't ask again", "  3. No, and tell Claude what to do"],
  },
  { x: 560, y: 300, rot: -1.5, at: 16, title: "claude · ci", tone: "fail", lines: ["✗ 3 tests failed", "  ⎿ checkout.spec.ts:88 timeout", "", "> █"] },
  { x: 160, y: 520, rot: 2, at: 26, title: "claude · infra", tone: "ask", lines: ["Bash(terraform plan)", "  ⎿ Plan: 14 to add, 2 to destroy", "", "Run terraform apply? (y/n)"] },
  { x: 1060, y: 470, rot: -2.5, at: 34, title: "claude · todo", lines: ["⏺ The offline sync is done.", "  Want me to open a PR?", "", "> █"] },
  { x: 640, y: 640, rot: 3, at: 44, title: "claude · search", lines: ["⏺ Update(planner.rs)", "  ⎿ +42 −17", "", "✢ Thinking… (2m 11s)"] },
  { x: 30, y: 760, rot: -2, at: 54, title: "claude · docs", lines: ["✻ Reading 48 files…", "", "", ""] },
  { x: 1300, y: 760, rot: 1.5, at: 64, title: "vim · exit-vim", tone: "fail", lines: [":q", ":wq", ":q!", "E37: No write since last change"] },
];

type Toast = { at: number; app: "Slack" | "GitHub"; title: string; body: string };

const TOASTS: Toast[] = [
  { at: 40, app: "Slack", title: "#eng · alex", body: "quick ask, is prod slow for you?" },
  { at: 58, app: "GitHub", title: "Review requested", body: "acme/web#88 · Dark mode toggle" },
  { at: 72, app: "Slack", title: "sam", body: "did you see my PR?" },
  { at: 86, app: "GitHub", title: "CI failed", body: "acme/api · main · 3 checks" },
  { at: 98, app: "Slack", title: "#incidents", body: "@here checkout is down" },
  { at: 110, app: "GitHub", title: "sam commented", body: "acme/ci#86 · “nit: rename this”" },
  { at: 122, app: "Slack", title: "alex", body: "??" },
];

const LINES: [number, React.ReactNode][] = [
  [0, "Eight Claude Code shells."],
  [52, "Three PRs to review."],
  [88, "Slack won't stop."],
  [118, <>Which one is <span style={{ color: "#F5B53D" }}>waiting on you?</span></>],
];

export const Chaos: React.FC = () => {
  const f = useCurrentFrame();
  const { fps } = useVideoConfig();
  const suck = spring({ frame: f - COLLAPSE, fps, config: { damping: 200 }, durationInFrames: 14 });
  const flash = interpolate(f, [COLLAPSE + 8, COLLAPSE + 14, COLLAPSE + 22], [0, 1, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  const stress = interpolate(f, [0, 140], [0, 1], { extrapolateRight: "clamp" });
  const shake = (seed: number) => Math.sin(f * 1.7 + seed) * 6 * stress;
  const line = [...LINES].reverse().find(([at]) => f >= at)!;
  const collapse = (x: number, y: number) =>
    `translate(${(960 - x) * suck}px, ${(540 - y) * suck}px) scale(${1 - 0.95 * suck})`;

  return (
    <AbsoluteFill style={{ background: "radial-gradient(1400px 800px at 50% 50%, #1B1F33 0%, #0A0C16 75%)", overflow: "hidden", fontFamily: SANS }}>
      {SHELLS.map((s, i) => {
        const p = spring({ frame: f - s.at, fps, config: { damping: 12, mass: 0.6 } });
        return (
          <div
            key={s.title}
            style={{
              position: "absolute",
              left: s.x,
              top: s.y,
              opacity: p * (1 - suck),
              transform: `${collapse(s.x + 300, s.y + 110)} translate(${shake(i)}px, ${shake(i + 3)}px) rotate(${s.rot}deg) scale(${0.7 + 0.3 * p})`,
            }}
          >
            <ShellWindow shell={s} />
          </div>
        );
      })}
      <div style={{ position: "absolute", right: 40, top: 40, width: 470, display: "flex", flexDirection: "column", gap: 14, transform: collapse(1650, 300), opacity: 1 - suck }}>
        {[...TOASTS]
          .filter((t) => f >= t.at)
          .reverse()
          .slice(0, 5)
          .map((t) => (
            <ToastCard key={t.at} toast={t} />
          ))}
      </div>
      <div style={{ position: "absolute", left: 0, right: 0, top: 46, display: "flex", justifyContent: "center", opacity: 1 - suck }}>
        <div key={line[0]} style={{ background: "rgba(10,12,22,0.82)", padding: "14px 34px", borderRadius: 20, color: "white", fontSize: 64, fontWeight: 800, letterSpacing: -1.8, boxShadow: "0 20px 60px rgba(0,0,0,0.5)" }}>
          {line[1]}
        </div>
      </div>
      <div
        style={{
          position: "absolute",
          left: 960 - 150,
          bottom: -30,
          transform: `${collapse(960, 900)} translate(${shake(9) * 1.4}px, 0)`,
          opacity: 1 - suck,
        }}
      >
        <Dev mood="panic" size={300} stress={stress} spin={f >= 118} />
      </div>
      <AbsoluteFill style={{ background: "white", opacity: flash * 0.9 }} />
    </AbsoluteFill>
  );
};

/** The person at the desk: `panic` sweats and stares at everything, `calm` smiles with its eyes shut. */
export const Dev: React.FC<{ mood: "panic" | "calm"; size: number; stress?: number; spin?: boolean }> = ({ mood, size, stress = 0, spin }) => {
  const f = useCurrentFrame();
  const panic = mood === "panic";
  const look = spin ? (f / 10) % 1 : Math.floor(f / 7) * 0.37;
  const drop = (offset: number) => ((f + offset) % 30) / 30;
  return (
    <svg width={size} height={size * 1.1} viewBox="0 0 200 220" style={{ overflow: "visible" }}>
      <path d="M 28 220 C 28 160, 60 142, 100 142 C 140 142, 172 160, 172 220 Z" fill="#4B5BD6" />
      <path d="M 78 142 Q 100 170 122 142" fill="none" stroke="#3A47B0" strokeWidth={5} />
      <circle cx={100} cy={86} r={56} fill="#EDBF95" />
      <path
        d={panic ? "M 44 84 L 40 40 L 62 54 L 70 22 L 90 46 L 104 16 L 116 44 L 136 20 L 140 52 L 162 42 L 156 84 C 140 58, 60 58, 44 84 Z" : "M 44 84 C 34 0, 166 0, 156 84 C 150 62, 128 50, 100 52 C 72 50, 50 62, 44 84 Z"}
        fill="#2B2118"
      />
      {panic ? (
        <>
          <path d="M 64 66 L 92 58" stroke="#2B2118" strokeWidth={5} strokeLinecap="round" />
          <path d="M 108 58 L 136 66" stroke="#2B2118" strokeWidth={5} strokeLinecap="round" />
          {[78, 122].map((cx, i) => {
            const turn = look + i * 0.5 * (spin ? 1 : 0.2);
            const r = 15 + stress * 3;
            return (
              <g key={cx}>
                <circle cx={cx} cy={90} r={r} fill="white" stroke="#2B2118" strokeWidth={1.5} />
                <circle cx={cx + Math.cos(turn * Math.PI * 2) * r * 0.45} cy={90 + Math.sin(turn * Math.PI * 2) * r * 0.45} r={6.5} fill="#1B1D24" />
              </g>
            );
          })}
          <path d="M 80 122 Q 86 116 92 122 Q 98 128 104 122 Q 110 116 116 122 Q 120 126 122 123" fill="none" stroke="#7A3B2A" strokeWidth={4} strokeLinecap="round" />
          {stress > 0.3 &&
            [0, 14].map((o, i) => (
              <path
                key={o}
                d="M 0 0 C 6 10, 8 14, 0 18 C -8 14, -6 10, 0 0 Z"
                fill="#8FD3FF"
                opacity={1 - drop(o)}
                transform={`translate(${i ? 52 : 150} ${54 + drop(o) * 50})`}
              />
            ))}
        </>
      ) : (
        <>
          <path d="M 66 68 L 90 66" stroke="#2B2118" strokeWidth={5} strokeLinecap="round" />
          <path d="M 110 66 L 134 68" stroke="#2B2118" strokeWidth={5} strokeLinecap="round" />
          <path d="M 66 92 Q 78 80 90 92" fill="none" stroke="#2B2118" strokeWidth={5} strokeLinecap="round" />
          <path d="M 110 92 Q 122 80 134 92" fill="none" stroke="#2B2118" strokeWidth={5} strokeLinecap="round" />
          <circle cx={62} cy={108} r={9} fill="#F28B9B" opacity={0.6} />
          <circle cx={138} cy={108} r={9} fill="#F28B9B" opacity={0.6} />
          <path d="M 80 116 Q 100 136 120 116" fill="none" stroke="#7A3B2A" strokeWidth={5} strokeLinecap="round" />
        </>
      )}
    </svg>
  );
};

const ShellWindow: React.FC<{ shell: Shell }> = ({ shell }) => {
  const f = useCurrentFrame();
  const edge = shell.tone === "ask" ? "#F5B53D" : shell.tone === "fail" ? "#FF6B6B" : "rgba(255,255,255,0.12)";
  const pulse = shell.tone ? 0.5 + 0.5 * Math.sin(f / 4) : 0;
  return (
    <div
      style={{
        width: 600,
        background: "#14161F",
        borderRadius: 12,
        border: `1.5px solid ${edge}`,
        boxShadow: `0 24px 60px rgba(0,0,0,0.55), 0 0 ${30 * pulse}px ${shell.tone ? edge : "transparent"}`,
        fontFamily: MONO,
        fontSize: 19,
        color: "#D8DAE3",
        overflow: "hidden",
      }}
    >
      <div style={{ display: "flex", alignItems: "center", gap: 8, padding: "10px 14px", background: "#1D2030", fontSize: 15, color: "rgba(255,255,255,0.55)" }}>
        {["#FF5F57", "#FEBC2E", "#28C840"].map((c) => (
          <span key={c} style={{ width: 11, height: 11, borderRadius: 6, background: c }} />
        ))}
        <span style={{ marginLeft: 10 }}>{shell.title}</span>
      </div>
      <div style={{ padding: "14px 18px", lineHeight: 1.55, whiteSpace: "pre" }}>
        {shell.lines.map((l, i) => (
          <div key={i} style={{ color: l.startsWith("✻") || l.startsWith("✶") || l.startsWith("✢") ? "#D97757" : l.startsWith("✗") || l.startsWith("E37") ? "#FF6B6B" : l.startsWith("❯") ? "#F5B53D" : undefined }}>
            {l || " "}
          </div>
        ))}
      </div>
    </div>
  );
};

const ToastCard: React.FC<{ toast: Toast }> = ({ toast }) => {
  const f = useCurrentFrame();
  const { fps } = useVideoConfig();
  const p = spring({ frame: f - toast.at, fps, config: { damping: 14 } });
  const slack = toast.app === "Slack";
  return (
    <div
      style={{
        background: "rgba(245,246,250,0.97)",
        borderRadius: 16,
        padding: "14px 18px",
        display: "flex",
        gap: 14,
        alignItems: "center",
        boxShadow: "0 16px 40px rgba(0,0,0,0.45)",
        transform: `translateX(${(1 - p) * 520}px)`,
        color: "#1B1D24",
      }}
    >
      <div style={{ width: 44, height: 44, borderRadius: 11, background: slack ? "#4A154B" : "#1B1F24", color: "white", fontWeight: 800, fontSize: 22, display: "flex", alignItems: "center", justifyContent: "center" }}>
        {slack ? "#" : "⌥"}
      </div>
      <div style={{ flex: 1, minWidth: 0 }}>
        <div style={{ fontSize: 15, color: "rgba(27,29,36,0.55)", display: "flex", justifyContent: "space-between" }}>
          <span>{toast.app}</span>
          <span>now</span>
        </div>
        <div style={{ fontSize: 19, fontWeight: 700 }}>{toast.title}</div>
        <div style={{ fontSize: 18, color: "rgba(27,29,36,0.75)", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>{toast.body}</div>
      </div>
    </div>
  );
};
