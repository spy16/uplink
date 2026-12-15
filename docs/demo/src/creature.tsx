import React from "react";
import { useCurrentFrame, useVideoConfig } from "remotion";

// A port of crates/ui/src/units/avatar.rs: same seed, same shape, same face.

const MORPH_MS = 1800;
const TAU = Math.PI * 2;

type Mouth = "smile" | "oh" | "flat" | "wavy" | "grin";

export type Shape = {
  hue: number;
  from: [number, number][];
  to: [number, number][];
  eyeY: number;
  eyeDx: number;
  eyeR: number;
  looks: [number, number];
  mouth: Mouth;
  mouthY: number;
  mouthW: number;
};

export const shape = (key: string): Shape => {
  const next = mulberry(fnv(key));
  const hue = next();
  const n = 5 + Math.floor(next() * 3);
  const ring = () =>
    Array.from({ length: n }, (_, i) => {
      const angle = (i / n) * TAU;
      const radius = 32 + 14 * next();
      return [50 + radius * Math.cos(angle), 50 + radius * Math.sin(angle)] as [number, number];
    });
  const from = ring();
  const to = ring();
  return {
    hue,
    from,
    to,
    eyeY: 38 + 6 * next(),
    eyeDx: 12 + 5 * next(),
    eyeR: 8 + 4 * next(),
    looks: [next(), next()],
    mouth: (["smile", "oh", "flat", "wavy", "grin"] as Mouth[])[Math.floor(next() * 5) % 5],
    mouthY: 64 + 5 * next(),
    mouthW: 12 + 10 * next(),
  };
};

export const hsl = (h: number, s: number, l: number, a = 1) =>
  `hsla(${(((h % 1) + 1) % 1) * 360}, ${s * 100}%, ${l * 100}%, ${a})`;

/**
 * `live` is the outline colour while the agent works. `look` (in turns) points
 * both pupils one way; `blinkAt` closes the eyes around those frames.
 */
export const Creature: React.FC<{
  slug: string;
  size: number;
  live?: string;
  look?: number;
  blinkAt?: number[];
  style?: React.CSSProperties;
}> = ({ slug, size, live, look, blinkAt = [], style }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const s = shape(slug);
  const offset = (fnv(slug) % 1000) / 1000;
  const delta = live ? ((frame * 1000) / fps / MORPH_MS + offset) % 1 : 0;
  const hop = live ? -6 * Math.abs(Math.sin(delta * TAU * 2)) : 0;
  const t = (1 - Math.cos(delta * TAU)) / 2;
  const pts = s.from.map(([ax, ay], i) => {
    const [bx, by] = s.to[i];
    return [ax + (bx - ax) * t, ay + (by - ay) * t + hop] as [number, number];
  });
  const body = outline(pts);
  const id = `g-${slug.replace(/[^a-z0-9]/gi, "")}`;
  const ink = hsl(s.hue, 0.5, 0.14);
  const blink = blinkAt.reduce((acc, at) => {
    const d = Math.abs(frame - at);
    return d < 4 ? Math.min(acc, d / 4) : acc;
  }, 1);
  const unit = size / 100;
  const y = s.mouthY + hop;
  const half = s.mouthW / 2;
  const strokeW = Math.max(4, 1 / unit);

  return (
    <svg width={size} height={size} viewBox="0 0 100 100" style={{ overflow: "visible", ...style }}>
      <defs>
        <linearGradient id={id} x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stopColor={hsl(s.hue, 0.8, 0.64)} />
          <stop offset="1" stopColor={hsl(s.hue + 55 / 360, 0.7, 0.46)} />
        </linearGradient>
      </defs>
      <path d={body} fill={`url(#${id})`} />
      {live && (
        <>
          <path d={body} fill="none" stroke={live} strokeOpacity={0.3 * t} strokeWidth={Math.max(18, 2 / unit)} />
          <path d={body} fill="none" stroke={live} strokeOpacity={0.5 + 0.5 * t} strokeWidth={Math.max(7, 2 / unit)} />
        </>
      )}
      {([-1, 1] as const).map((side, i) => {
        const cx = 50 + side * s.eyeDx;
        const cy = s.eyeY + hop;
        const spin = live ? delta * side : 0;
        const turn = (look ?? s.looks[i]) + spin;
        const reach = s.eyeR * 0.45;
        return (
          <g key={side} transform={`translate(${cx} ${cy}) scale(1 ${blink}) translate(${-cx} ${-cy})`}>
            <circle cx={cx} cy={cy} r={s.eyeR} fill="white" />
            <circle
              cx={cx + reach * Math.cos(turn * TAU)}
              cy={cy + reach * Math.sin(turn * TAU)}
              r={s.eyeR * 0.5}
              fill={ink}
            />
          </g>
        );
      })}
      {mouth(s, y, half, ink, strokeW)}
    </svg>
  );
};

const mouth = (s: Shape, y: number, half: number, ink: string, w: number) => {
  const line = { fill: "none", stroke: ink, strokeWidth: w, strokeLinecap: "round" as const };
  switch (s.mouth) {
    case "oh":
      return <circle cx={50} cy={y + 2} r={4 + half / 4} fill={ink} />;
    case "smile":
      return <path d={`M ${50 - half} ${y} Q 50 ${y + 10} ${50 + half} ${y}`} {...line} />;
    case "flat":
      return <path d={`M ${50 - half} ${y + 2} L ${50 + half} ${y + 2}`} {...line} />;
    case "wavy": {
      const step = s.mouthW / 4;
      let d = `M ${50 - half} ${y + 2}`;
      for (let i = 1; i <= 4; i++) {
        const x = 50 - half + step * i;
        const dip = i % 2 === 0 ? -4 : 4;
        d += ` Q ${x - step / 2} ${y + 2 + dip} ${x} ${y + 2}`;
      }
      return <path d={d} {...line} />;
    }
    case "grin":
      return <path d={`M ${50 - half} ${y} Q 50 ${y + 18} ${50 + half} ${y} Z`} fill={ink} />;
  }
};

const outline = (pts: [number, number][]) => {
  const n = pts.length;
  let d = `M ${pts[0][0]} ${pts[0][1]}`;
  for (let i = 0; i < n; i++) {
    const p0 = pts[(i + n - 1) % n];
    const p1 = pts[i];
    const p2 = pts[(i + 1) % n];
    const p3 = pts[(i + 2) % n];
    d += ` C ${p1[0] + (p2[0] - p0[0]) / 6} ${p1[1] + (p2[1] - p0[1]) / 6}, ${p2[0] - (p3[0] - p1[0]) / 6} ${
      p2[1] - (p3[1] - p1[1]) / 6
    }, ${p2[0]} ${p2[1]}`;
  }
  return d + " Z";
};

export const fnv = (s: string) => {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 16777619) >>> 0;
  return h;
};

const mulberry = (seed: number) => {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    const a = state;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
};
