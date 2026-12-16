// Simple stroke icons drawn for Paranoia (24x24 grid).
const P: Record<string, string> = {
  play: "M8 5.5v13l11-6.5z",
  pause: "M8 5h3v14H8zM13 5h3v14h-3z",
  next: "M6 6l9 6-9 6zM17 6h2v12h-2z",
  prev: "M18 6l-9 6 9 6zM5 6h2v12H5z",
  home: "M3.5 10.5L12 3l8.5 7.5M5.5 9v11h13V9M9.5 20v-6h5v6",
  today: "M6 4v3.5M18 4v3.5M5.5 6h13A1.5 1.5 0 0 1 20 7.5v11a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 18.5v-11A1.5 1.5 0 0 1 5.5 6zM4 10.5h16M7.5 14h.01M12 14h.01M16.5 14h.01M7.5 17.5h.01M12 17.5h.01",
  check: "M5 12.5l4.5 4.5L19 7.5",
  tasks: "M3.5 6.5l2 2L9 5M3.5 12.5l2 2L9 11M3.5 18.5l2 2L9 17M12.5 6.5h8M12.5 12.5h8M12.5 18.5h8",
  shelf: "M4.5 4.5h15A1 1 0 0 1 20.5 5.5v2a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1v-2a1 1 0 0 1 1-1zM5.5 8.5v10A1.5 1.5 0 0 0 7 20h10a1.5 1.5 0 0 0 1.5-1.5v-10M10 13.5h4",
  clip: "M9.5 3.5h5A1.5 1.5 0 0 1 16 5v1.5H8V5a1.5 1.5 0 0 1 1.5-1.5zM8 5H6.5A1.5 1.5 0 0 0 5 6.5v13A1.5 1.5 0 0 0 6.5 21h11a1.5 1.5 0 0 0 1.5-1.5v-13A1.5 1.5 0 0 0 17.5 5H16M8.5 12h7M8.5 16h7",
  tools: "M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.8-3.8a6 6 0 0 1-8 8l-6.9 6.9a2.1 2.1 0 0 1-3-3l6.9-6.9a6 6 0 0 1 8-8l-3.8 3.8z",
  gear: "M3.5 7h7.5M16 7h4.5M13.5 4.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM3.5 12h2.5M11 12h9.5M8.5 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM3.5 17h10.5M19 17h1.5M16.5 14.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z",
  minus: "M5 12h14",
  expand: "M9 4H4v5M15 4h5v5M9 20H4v-5M15 20h5v-5",
  spark: "M11 3l1.7 5.3L18 10l-5.3 1.7L11 17l-1.7-5.3L4 10l5.3-1.7zM18.5 15.5l.9 2.6 2.6.9-2.6.9-.9 2.6-.9-2.6-2.6-.9 2.6-.9z",
  translate: "M4 5.5h8M8 3.5v2c0 3.5-2 6.8-4.5 8.5M5.5 8.5c1 2.8 3.2 5.2 6 6.5M12.5 20.5l4-9.5 4 9.5M14.2 16.8h4.6",
  copy: "M8 8h11v12H8zM5 16V4h11",
  plus: "M12 5v14M5 12h14",
  x: "M6 6l12 12M18 6L6 18",
  trash: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13",
  pin: "M9 3h6l-1 6 4 3v2H6v-2l4-3zM12 14v7",
  folder: "M3 6h6l2 2h10v11H3z",
  open: "M14 4h6v6M20 4l-9 9M18 14v6H4V6h6",
  bell: "M6 8.5a6 6 0 0 1 12 0c0 7 3 8 3 8H3s3-1 3-8M10.3 20.5a1.8 1.8 0 0 0 3.4 0",
  scan: "M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16M4 12h16",
  drop: "M12 3c3.5 4.5 6 7.7 6 11a6 6 0 0 1-12 0c0-3.3 2.5-6.5 6-11z",
  timer: "M12 8v5l3 2M9 2h6M12 21a8 8 0 1 0 0-16 8 8 0 0 0 0 16z",
  volume: "M4 9h4l5-4v14l-5-4H4zM16 9a4 4 0 0 1 0 6M18.5 6.5a7.5 7.5 0 0 1 0 11",
  mute: "M4 9h4l5-4v14l-5-4H4zM16 9l5 6M21 9l-5 6",
  mic: "M12 3a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3zM5.5 11a6.5 6.5 0 0 0 13 0M12 17.5V21M8.5 21h7",
  bluetooth: "M7 8l10 8-5 4V4l5 4L7 16",
  headset: "M4 14v-1a8 8 0 0 1 16 0v1M4 14a2 2 0 0 1 2-2h1v7H6a2 2 0 0 1-2-2zM20 14a2 2 0 0 0-2-2h-1v7h1a2 2 0 0 0 2-2zM17 19v.5a2.5 2.5 0 0 1-2.5 2.5H12",
  sun: "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2v2M12 20v2M2 12h2M20 12h2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4",
  caps: "M12 4l7 8h-4v5H9v-5H5zM8 20h8",
  globe: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c2.5 2.5 3.8 5.5 3.8 9s-1.3 6.5-3.8 9c-2.5-2.5-3.8-5.5-3.8-9S9.5 5.5 12 3z",
  music: "M9 18.5V6l11-2.2v12.2M6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM17 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6z",
  lyrics: "M4 6h11M4 10.5h8M4 15h11M4 19.5h7M19.5 13.5v5M16.5 20.5a2 2 0 1 0 0-4 2 2 0 0 0 0 4z",
  send: "M4 12l16-8-6 16-3-6.5z",
  pencil: "M4 20h4L19.5 8.5a2.1 2.1 0 0 0-3-3L5 17zM13.5 6.5l3 3",
  undo: "M9 7L4 12l5 5M4 12h11a5 5 0 0 1 0 10h-2",
  swap: "M7 4L3 8l4 4M3 8h14M17 12l4 4-4 4M21 16H7",
  cloud: "M7 18h10a4 4 0 0 0 .5-8A6 6 0 0 0 6 9.5 4.3 4.3 0 0 0 7 18z",
  rain: "M7 15h10a4 4 0 0 0 .5-8A6 6 0 0 0 6 6.5 4.3 4.3 0 0 0 7 15zM8 18l-1 3M12 18l-1 3M16 18l-1 3",
  snow: "M7 15h10a4 4 0 0 0 .5-8A6 6 0 0 0 6 6.5 4.3 4.3 0 0 0 7 15zM8 19h.01M12 20h.01M16 19h.01",
  storm: "M7 15h10a4 4 0 0 0 .5-8A6 6 0 0 0 6 6.5 4.3 4.3 0 0 0 7 15zM12 15l-2 4h4l-2 4",
  fog: "M4 9h16M6 13h14M4 17h12",
  partly: "M8 4.5V3M3.5 8H2M4.8 4.8l-1-1M11.2 4.8l1-1M5.5 10.5A3.5 3.5 0 1 1 11 6.4M9 19h9a3.5 3.5 0 0 0 .4-7A5 5 0 0 0 8.5 12 3.6 3.6 0 0 0 9 19z",
  moon: "M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z",
  battery: "M3 8h15v8H3zM20 10.5v3M5 10h6v4H5z",
  bolt: "M13 2L5 13h6l-1 9 8-11h-6z",
  flag: "M5 21V4M5 4h11l-2 4 2 4H5",
  week: "M4 5h16v15H4zM4 9h16M8 13h.01M12 13h.01M16 13h.01M8 16.5h.01M12 16.5h.01",
  chevL: "M15 5l-7 7 7 7",
  chevR: "M9 5l7 7-7 7",
  key: "M15 3a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM10.5 13.5L3 21M6 18l2 2M15 7.5h.01",
  location: "M12 21s-7-6.2-7-11a7 7 0 0 1 14 0c0 4.8-7 11-7 11zM12 7.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z",
  refresh: "M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7",
  mosque: "M12 2.8v2.2M12 5c2.4 1.7 4 3.4 4 6H8c0-2.6 1.6-4.3 4-6zM5 21v-10h14v10M9.5 21v-3.5a2.5 2.5 0 0 1 5 0V21M3 21h18M5 11V6.5M19 11V6.5M3.8 6.5h2.4M17.8 6.5h2.4",
  clock: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3.5 2",
  info: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v5M12 7.5h.01",
  search: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM16.2 16.2L21 21",
  coffee: "M5 10h11v5a5 5 0 0 1-5 5h-1a5 5 0 0 1-5-5zM16 11h1.5a2.5 2.5 0 0 1 0 5H16M8.5 3.5c0 1-1 1.2-1 2.2M12 3.5c0 1-1 1.2-1 2.2",
};

const FILLED = new Set(["play", "pause", "next", "prev"]);

export function Icon({ name, size = 16, className, title }: { name: string; size?: number; className?: string; title?: string }) {
  const d = P[name] ?? P.info;
  const filled = FILLED.has(name);
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      className={className}
      fill={filled ? "currentColor" : "none"}
      stroke={filled ? "none" : "currentColor"}
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden={title ? undefined : true}
    >
      {title && <title>{title}</title>}
      <path d={d} />
    </svg>
  );
}
