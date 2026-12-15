import React from "react";
import { AbsoluteFill, Img, Sequence, interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";
import { Board } from "./board";
import { Creature } from "./creature";
import { C, MONO, SANS } from "./theme";
import icon from "../../../crates/ui/assets/icon/app.svg";

const CREW = ["teach-the-ci-to-love-again", "rename-utils-to-utils2", "todo-app-attempt-47", "rewrite-it-in-rust", "center-the-div"];
const WAITING = 2;

export const SCENES = { crew: 120, logo: 75, board: 300, terminal: 165, features: 120, outro: 120 };
export const LENGTH = Object.values(SCENES).reduce((a, b) => a + b, 0);

export const Ad: React.FC = () => {
  let at = 0;
  const scene = (len: number, node: React.ReactNode) => {
    const from = at;
    at += len;
    return (
      <Sequence from={from} durationInFrames={len}>
        <Fade len={len}>{node}</Fade>
      </Sequence>
    );
  };
  return (
    <AbsoluteFill style={{ background: C.night, fontFamily: SANS }}>
      {scene(SCENES.crew, <Crew />)}
      {scene(SCENES.logo, <Logo />)}
      {scene(SCENES.board, <BoardScene />)}
      {scene(SCENES.terminal, <Terminal />)}
      {scene(SCENES.features, <Features />)}
      {scene(SCENES.outro, <Outro />)}
    </AbsoluteFill>
  );
};

// ===

const Fade: React.FC<{ len: number; children: React.ReactNode }> = ({ len, children }) => {
  const f = useCurrentFrame();
  const o = interpolate(f, [0, 8, len - 8, len], [0, 1, 1, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  return <AbsoluteFill style={{ opacity: o }}>{children}</AbsoluteFill>;
};

const Night: React.FC<{ children: React.ReactNode }> = ({ children }) => (
  <AbsoluteFill
    style={{
      background: `radial-gradient(1200px 700px at 50% 40%, #1A2140 0%, ${C.night} 70%)`,
      color: "white",
      alignItems: "center",
      justifyContent: "center",
    }}
  >
    {children}
  </AbsoluteFill>
);

const Headline: React.FC<{ children: React.ReactNode; at: number; size?: number; color?: string }> = ({ children, at, size = 76, color }) => {
  const f = useCurrentFrame();
  const { fps } = useVideoConfig();
  const p = spring({ frame: f - at, fps, config: { damping: 16 } });
  return (
    <div style={{ fontSize: size, fontWeight: 800, letterSpacing: -size * 0.028, opacity: p, transform: `translateY(${(1 - p) * 40}px)`, color, textAlign: "center" }}>
      {children}
    </div>
  );
};

const Crew: React.FC = () => {
  const f = useCurrentFrame();
  const { fps } = useVideoConfig();
  const ask = 58;
  const asking = f >= ask;
  const gap = 260;
  return (
    <Night>
      <div style={{ position: "absolute", top: 230, height: 120, display: "flex", alignItems: "center" }}>
        {asking ? (
          <Headline at={ask}>
            Which one is <span style={{ color: "#F5B53D" }}>waiting on you?</span>
          </Headline>
        ) : (
          <Headline at={4}>You run five agents at once.</Headline>
        )}
      </div>
      <div style={{ display: "flex", gap: gap - 190, marginTop: 220 }}>
        {CREW.map((slug, i) => {
          const pop = spring({ frame: f - 10 - i * 5, fps, config: { damping: 9, mass: 0.7 } });
          const me = i === WAITING;
          const bounce = me && asking ? -Math.abs(Math.sin(((f - ask) / fps) * Math.PI * 3)) * 26 * Math.max(0, 1 - (f - ask) / 50) : 0;
          const lookAt = Math.atan2(0, (WAITING - i) * gap) / (Math.PI * 2);
          return (
            <div key={slug} style={{ transform: `translateY(${bounce}px) scale(${pop * (me && asking ? 1.12 : 1)})` }}>
              <Creature
                slug={slug}
                size={190}
                live={asking ? (me ? "#F5B53D" : undefined) : C.glow}
                look={asking && !me ? lookAt : undefined}
                blinkAt={asking ? [ask + 30 + i * 3] : []}
                style={me && asking ? { filter: "drop-shadow(0 0 40px rgba(245,181,61,0.55))" } : undefined}
              />
            </div>
          );
        })}
      </div>
    </Night>
  );
};

const Logo: React.FC = () => {
  const f = useCurrentFrame();
  const { fps } = useVideoConfig();
  const p = spring({ frame: f, fps, config: { damping: 12 } });
  return (
    <Night>
      <div style={{ display: "flex", alignItems: "center", gap: 36, transform: `scale(${0.8 + 0.2 * p})`, opacity: p }}>
        <Img src={icon} style={{ width: 190, height: 190 }} />
        <div style={{ fontSize: 150, fontWeight: 800, letterSpacing: -5 }}>Uplink</div>
      </div>
      <div style={{ marginTop: 26 }}>
        <Headline at={14} size={46} color="rgba(255,255,255,0.75)">
          Mission control for a crew of coding agents.
        </Headline>
      </div>
    </Night>
  );
};

const CAPTIONS: [number, React.ReactNode][] = [
  [0, "Every piece of work is a unit."],
  [100, <>The board knows <b style={{ color: C.yourTurn }}>whose turn</b> it is.</>],
  [195, "Agents work. You step in when it's yours."],
];

const BoardScene: React.FC = () => {
  const f = useCurrentFrame();
  const { fps } = useVideoConfig();
  const rise = spring({ frame: f, fps, config: { damping: 20, mass: 1.2 } });
  const zoom = interpolate(f, [0, 300], [0.86, 0.9]);
  const caption = [...CAPTIONS].reverse().find(([at]) => f >= at)!;
  return (
    <AbsoluteFill style={{ background: "linear-gradient(180deg, #E9ECF5 0%, #F7F8FB 100%)", alignItems: "center" }}>
      <div
        style={{
          marginTop: 10,
          transform: `perspective(2400px) rotateX(${(1 - rise) * 18}deg) translateY(${(1 - rise) * 160}px) scale(${zoom})`,
          transformOrigin: "50% 0%",
        }}
      >
        <Board />
      </div>
      <div style={{ position: "absolute", bottom: 46, color: C.ink }} key={caption[0]}>
        <Headline at={caption[0]} size={54}>
          {caption[1]}
        </Headline>
      </div>
      <Key at={150} label="j" x={330} y={395} />
    </AbsoluteFill>
  );
};

const Key: React.FC<{ at: number; label: string; x: number; y: number }> = ({ at, label, x, y }) => {
  const f = useCurrentFrame();
  const o = interpolate(f, [at, at + 4, at + 26, at + 34], [0, 1, 1, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  const press = interpolate(f, [at + 3, at + 6, at + 10], [0, 4, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  return (
    <div
      style={{
        position: "absolute",
        left: x,
        top: y,
        opacity: o,
        fontFamily: MONO,
        fontSize: 34,
        fontWeight: 600,
        width: 64,
        height: 64,
        borderRadius: 14,
        background: "white",
        border: "1.5px solid rgba(14,18,34,0.2)",
        boxShadow: `0 ${6 - press}px 0 rgba(14,18,34,0.18), 0 10px 30px rgba(14,18,34,0.15)`,
        transform: `translateY(${press}px)`,
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        color: C.ink,
      }}
    >
      {label}
    </div>
  );
};

const SLUG = "exit-vim";
const LINES: { at: number; text: string; out?: boolean }[] = [
  { at: 12, text: 'uplink new "Exit vim"' },
  { at: 40, text: SLUG, out: true },
  { at: 56, text: `uplink send ${SLUG} "you have one job. no :q! cheating"` },
];

const Terminal: React.FC = () => {
  const f = useCurrentFrame();
  const { fps } = useVideoConfig();
  const born = spring({ frame: f - 40, fps, config: { damping: 8, mass: 0.8 } });
  const sent = 100;
  return (
    <Night>
      <div style={{ position: "absolute", top: 120 }}>
        <Headline at={4} size={68}>
          One command. <span style={{ color: "#8FB0FF" }}>An agent on it.</span>
        </Headline>
      </div>
      <div style={{ display: "flex", alignItems: "center", gap: 90, marginTop: 120 }}>
        <div
          style={{
            width: 1080,
            height: 380,
            borderRadius: 18,
            background: "#11152A",
            border: "1px solid rgba(255,255,255,0.10)",
            boxShadow: "0 40px 100px rgba(0,0,0,0.5)",
            padding: "22px 30px",
            fontFamily: MONO,
            fontSize: 25,
            lineHeight: 1.7,
          }}
        >
          <div style={{ display: "flex", gap: 9, marginBottom: 22 }}>
            {["#FF5F57", "#FEBC2E", "#28C840"].map((c) => (
              <div key={c} style={{ width: 13, height: 13, borderRadius: 7, background: c }} />
            ))}
          </div>
          {LINES.map(({ at, text, out }) => {
            if (f < at) return null;
            const shown = out ? text : text.slice(0, Math.floor((f - at) * 1.6));
            return (
              <div key={at} style={{ color: out ? "#8FB0FF" : "white", whiteSpace: "pre-wrap" }}>
                {!out && <span style={{ color: "#5BD49A" }}>$ </span>}
                {shown}
              </div>
            );
          })}
          {f >= sent && (
            <div style={{ color: "rgba(255,255,255,0.55)" }}>
              <span style={{ color: "#5BD49A" }}>$ </span>
              <span style={{ opacity: Math.floor(f / 15) % 2 ? 1 : 0 }}>▋</span>
            </div>
          )}
        </div>
        <div style={{ display: "flex", flexDirection: "column", alignItems: "center", gap: 26, width: 300 }}>
          <div style={{ transform: `scale(${born})` }}>
            <Creature slug={SLUG} size={230} live={f >= sent ? C.glow : undefined} blinkAt={[80]} />
          </div>
          <div style={{ fontSize: 26, fontWeight: 600, opacity: born, color: f >= sent ? "#8FB0FF" : "rgba(255,255,255,0.7)" }}>
            {f >= sent ? "working…" : "new unit"}
          </div>
        </div>
      </div>
    </Night>
  );
};

const FEATURES: [string, string, string][] = [
  ["stream-view", "Stream view", "A Claude session you can actually read. ⌘T when you miss the terminal."],
  ["prs-and-reviews", "PRs and reviews", "A reviewer agent drafts the comments. You take the credit."],
  ["control-desk", "Control", "A front desk for the 2am idea that has no home yet."],
  ["slack-bridge", "Slack", "The \u201cquick ask\u201d in a thread becomes a unit, not your evening."],
  ["schedules-and-notes", "Schedules and notes", "Timed commands. Notes the agents keep, so you don't have to."],
  ["tmux-forever", "Sessions survive", "Each agent lives in tmux. Quit the app; they don't even notice."],
];

const Features: React.FC = () => {
  const f = useCurrentFrame();
  const { fps } = useVideoConfig();
  return (
    <AbsoluteFill style={{ background: "linear-gradient(180deg, #E9ECF5 0%, #F7F8FB 100%)", alignItems: "center", justifyContent: "center", color: C.ink }}>
      <Headline at={0} size={60}>
        Everything around the agents.
      </Headline>
      <div style={{ display: "grid", gridTemplateColumns: "repeat(3, 500px)", gap: 28, marginTop: 56 }}>
        {FEATURES.map(([slug, title, line], i) => {
          const p = spring({ frame: f - 10 - i * 6, fps, config: { damping: 14 } });
          return (
            <div
              key={slug}
              style={{
                background: "white",
                borderRadius: 18,
                border: `1px solid ${C.border}`,
                boxShadow: "0 18px 40px rgba(14,18,34,0.08)",
                padding: "26px 28px",
                display: "flex",
                gap: 22,
                alignItems: "center",
                opacity: p,
                transform: `translateY(${(1 - p) * 50}px)`,
              }}
            >
              <Creature slug={slug} size={74} live={i % 2 === 0 ? C.working : undefined} blinkAt={[60 + i * 7]} />
              <div>
                <div style={{ fontSize: 27, fontWeight: 700 }}>{title}</div>
                <div style={{ fontSize: 19, color: C.secondary, marginTop: 6, lineHeight: 1.35 }}>{line}</div>
              </div>
            </div>
          );
        })}
      </div>
    </AbsoluteFill>
  );
};

const PARADE = ["todo-app-attempt-47", "stream-view", "fix-the-bug-the-fix-caused", SLUG, "rename-utils-to-utils2", "control-desk", "teach-the-ci-to-love-again"];

const Outro: React.FC = () => {
  const f = useCurrentFrame();
  const { fps } = useVideoConfig();
  return (
    <Night>
      <div style={{ display: "flex", gap: 30, marginBottom: 60 }}>
        {PARADE.map((slug, i) => {
          const p = spring({ frame: f - i * 4, fps, config: { damping: 9 } });
          return (
            <div key={slug} style={{ transform: `scale(${p})` }}>
              <Creature slug={slug} size={120} live={C.glow} />
            </div>
          );
        })}
      </div>
      <div style={{ display: "flex", alignItems: "center", gap: 28 }}>
        <Img src={icon} style={{ width: 120, height: 120 }} />
        <Headline at={16} size={110}>
          Uplink
        </Headline>
      </div>
      <div style={{ marginTop: 18 }}>
        <Headline at={26} size={36} color="rgba(255,255,255,0.7)">
          Open source · native macOS · Claude Code and Codex
        </Headline>
      </div>
      <div style={{ marginTop: 34 }}>
        <Headline at={36} size={40} color="#8FB0FF">
          <span style={{ fontFamily: MONO, fontWeight: 600, letterSpacing: 0 }}>github.com/spy16/uplink</span>
        </Headline>
      </div>
      <div style={{ position: "absolute", bottom: 44 }}>
        <Headline at={60} size={22} color="rgba(255,255,255,0.4)">
          <span style={{ fontWeight: 500, letterSpacing: 0 }}>No agents were harmed. One is still trying to exit vim.</span>
        </Headline>
      </div>
    </Night>
  );
};
