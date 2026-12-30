import { invoke } from "@tauri-apps/api/core";
import { emit } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { disable as autoOff, enable as autoOn, isEnabled as autoIs } from "@tauri-apps/plugin-autostart";
import { Children, cloneElement, isValidElement, useEffect, useRef, useState } from "react";
import { Icon } from "../ui/Icon";
import { DropSelect } from "../ui/DropSelect";
import { LANGUAGES, KeySetup } from "../ask/Ask";
import { testKey } from "../lib/gemini";
import { loadCalendars } from "../lib/ical";
import { fmtTime, useEvent, useHotkeys } from "../lib/hooks";
import { FONTS, THEME_PRESETS, customFontFamily, kvSet, registerCustomFont, settingsListOp, uid, useKv, useSettings, type IdleItemId, type IdleTransition, type Place, type Settings as S, type WidgetId } from "../lib/store";
import { METHODS, methodFor, myLocation, prayerToday, searchPlaces, type PrayerDay } from "../lib/world";
import { DOCK_CATS, DOCK_DEFAULT_PINS } from "../lib/store";
import { WIDGETS } from "../widgets/Widgets";
import { GLASS_DEFAULT, GLASS_PRESETS, glassSendDue, sameGlass, type GlassLook } from "../lib/glass";
import { checkForUpdate, CURRENT_VERSION, installAnyUpdate, isNewer, isPortableBuild, type UpdateResult } from "../lib/update";
import iconUrl from "../../assets/icon.svg";
import { About } from "../about/About";
import { usePresence } from "../lib/motion";

// Each section gets a neutral rounded-square sidebar glyph; only the
// selected icon takes the accent colour.
const SECTIONS = [
  { id: "welcome", name: "Welcome", icon: "spark", kw: "setup gemini key city calendar start" },
  { id: "general", name: "General", icon: "gear", kw: "start with windows autostart hide full screen fullscreen peek minimize gpu notifications 24-hour clock updates developer mode overlay volume brightness caps lock num lock scroll lock keyboard language bluetooth screenshot download file card" },
  { id: "widgets", name: "Notch & widgets", icon: "home", kw: "style classic floating glass hyperglass frosted notch size scale monitor idle rotation widgets weather units world clock countdown focus water alarm fullscreen synced lyrics" },
  { id: "media", name: "Media Player", icon: "music", kw: "cover style title effect artist album source app pill time glow follow playing synced lyrics keep lyrics in the pill" },
  { id: "appearance", name: "Appearance", icon: "sliders", kw: "theme preset solid gradient accent colour color surprise widget gradients spotlight border glow hover font custom font glass frost tint opacity blur screenshot recording capture share export png" },
  { id: "sections", name: "Sections", icon: "tasks", kw: "show hide visible hidden reorder order move tabs panel home calendar to-do tools shelf clipboard sections" },
  { id: "ask", name: "Ask & Translate", icon: "translate", kw: "gemini api key model translate language math currency" },
  { id: "calendar", name: "Calendar", icon: "today", kw: "google ical icloud iphone calendar link connect" },
  { id: "prayer", name: "Location & prayer", icon: "location", kw: "location city my location calculation method asr prayer times" },
  { id: "tools", name: "Clipboard & OCR", icon: "clip", kw: "clipboard history keep clear ocr language smart ocr snippets quick paste token" },
  { id: "shortcuts", name: "Shortcuts", icon: "key", kw: "hotkeys keys rebind ask command bar ocr clipboard panel hide mic mute shelf calendar to-do" },
  { id: "dock", name: "Dock", icon: "home", kw: "dock taskbar hyperglass pinned recent media tray trash edit layout guard" },
  { id: "about", name: "About", icon: "info", kw: "version coffee exit quit" },
];

function Toggle({ on, onChange, disabled, label }: { on: boolean; onChange: (v: boolean) => void; disabled?: boolean; label?: string }) {
  return (
    <button
      className={`switch ${on ? "on" : ""}`}
      onClick={() => onChange(!on)}
      role="switch"
      aria-checked={on}
      aria-label={label}
      disabled={disabled}
      style={disabled ? { opacity: 0.45, cursor: "not-allowed" } : undefined}
    />
  );
}

// Accordion glide for dependent options: the group grows/shrinks via
// grid-rows 0fr<->1fr so everything below slides instead of jumping.
// Children stay mounted (closing needs content); inert keeps hidden
// controls out of tab order and clicks.
function Reveal({ open, children }: { open: boolean; children: React.ReactNode }) {
  return (
    <div className="acc" data-open={open} inert={!open} aria-hidden={!open}>
      <div className="acc-inner">{children}</div>
    </div>
  );
}

function Opt({ title, desc, children }: { title: string; desc?: React.ReactNode; children?: React.ReactNode }) {
  // Name the control after its row title so switches/selects/inputs are
  // never anonymous to assistive tech (existing labels win).
  const named = Children.map(children, (c) => {
    if (!isValidElement(c)) return c;
    const props = c.props as Record<string, unknown>;
    if ((c.type === Toggle || c.type === NumInput) && !props.label) return cloneElement(c, { label: title } as Partial<typeof props>);
    if ((c.type === "select" || c.type === DropSelect || c.type === "input") && !props["aria-label"])
      return cloneElement(c, { "aria-label": title } as Partial<typeof props>);
    return c;
  });
  return (
    <div className="set">
      <div className="grow">
        <div>{title}</div>
        {desc && <div>{desc}</div>}
      </div>
      {named}
    </div>
  );
}

function Slider({
  title,
  desc,
  value,
  min,
  max,
  step = 1,
  format,
  onChange,
  onRelease,
}: {
  title: string;
  desc?: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  format: (v: number) => string;
  onChange: (v: number) => void;
  /** Commit point for drags: pointer up/cancel, key up, blur. */
  onRelease?: (v: number) => void;
}) {
  return (
    <Opt title={title} desc={desc}>
      <input
        type="range"
        min={min}
        max={max}
        step={step}
        value={value}
        onChange={(e) => onChange(+e.target.value)}
        onPointerUp={(e) => onRelease?.(+e.currentTarget.value)}
        onPointerCancel={(e) => onRelease?.(+e.currentTarget.value)}
        onKeyUp={(e) => onRelease?.(+e.currentTarget.value)}
        onBlur={(e) => onRelease?.(+e.currentTarget.value)}
        style={{
          width: 160,
          background: `linear-gradient(90deg, var(--accent) ${((value - min) / (max - min)) * 100}%, rgba(255,255,255,0.16) ${((value - min) / (max - min)) * 100}%)`,
        }}
        aria-label={title}
      />
      <span className="faint tnum" style={{ minWidth: 72, textAlign: "right" }}>
        {format(value)}
      </span>
    </Opt>
  );
}

/** Number field that lets you type: local draft while editing, clamped
 *  commit on blur/Enter. Clamping on every keystroke made clearing the
 *  field snap back to the fallback, so values could not be retyped. */
function NumInput({ value, min, max, step, width, label, onCommit }: {
  value: number; min: number; max: number; step?: number; width: number; label?: string;
  onCommit: (v: number) => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    if (draft === null) return;
    const n = Number(draft);
    setDraft(null);
    if (draft.trim() !== "" && Number.isFinite(n)) onCommit(Math.min(max, Math.max(min, n)));
  };
  return (
    <input
      className="field"
      type="number"
      min={min}
      max={max}
      step={step}
      style={{ width }}
      aria-label={label}
      value={draft ?? value}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => { if (e.key === "Enter") (e.target as HTMLInputElement).blur(); if (e.key === "Escape") setDraft(null); }}
    />
  );
}

function Welcome({ go }: { go: (s: string) => void }) {
  const [s] = useSettings();
  const [, setOnboarded] = useKv<boolean>("onboarded", false);
  const { keys } = useHotkeys();
  const steps = [
    { done: !!s.geminiKey, label: "Add a free Gemini key for Ask and Translate", to: "ask" },
    { done: !!s.place || s.useMyLocation, label: "Set your city for weather and prayer times", to: "prayer" },
    { done: s.icalUrls.length > 0, label: "Connect Google Calendar (optional, read-only)", to: "calendar" },
  ];
  return (
    <>
      <div className="hero">
        <img src={iconUrl} alt="" />
        <div>
          <h1>Welcome to Paranoia</h1>
          <p className="lead" style={{ margin: 0 }}>
            Move your pointer to the top center of the screen. The pill opens with your music, lyrics, widgets, to-dos and tools.
          </p>
        </div>
      </div>
      <h2>Quick setup</h2>
      <div className="list">
        {steps.map((st) => (
          <button key={st.to} className="item" onClick={() => go(st.to)} style={{ textAlign: "left" }}>
            <span className={`check ${st.done ? "on" : ""}`}>{st.done && <Icon name="check" size={12} />}</span>
            <span className="grow">{st.label}</span>
            <Icon name="chevR" size={14} />
          </button>
        ))}
      </div>
      <h2>Try it</h2>
      <div className="welcome-tips">
        <div><kbd>{keys.ask || "Tray > Ask Paranoia"}</kbd> opens Ask. Press <kbd>Ctrl+Tab</kbd> there and it translates instead.</div>
        <div>End a sum with <b>=</b> in Ask, like <b>240*1.11=</b> or <b>100usd to idr =</b>. No key needed for those.</div>
        <div><kbd>{keys.ocr || "Tray > Smart OCR"}</kbd> copies text from anything on screen. It reads offline.</div>
        <div><kbd>{keys.clipboard || "Tray > Clipboard"}</kbd> is your clipboard history. Drag files onto the notch to keep them on the Shelf.</div>
        {s.peekKey !== "off" && <div>Hold <kbd>{s.peekKey === "ctrl" ? "Ctrl" : s.peekKey === "alt" ? "Alt" : "Shift"}</kbd> with the pointer on the pill to peek and click behind it.</div>}
        <div>Turn lyrics on and the closed pill keeps showing the current line.</div>
        <div>Double-click a day in Calendar to add a to-do with a time and reminder.</div>
        <div>The pill hides over full-screen games and videos. Right-click the tray icon for the rest.</div>
      </div>
      <h2>Worth turning on</h2>
      <div className="welcome-tips">
        <div>Turn on <b>Synced lyrics</b> and <b>Keep lyrics in the pill</b> in Media Player to get the current line without opening anything.</div>
        <div>Turn on <b>Dynamic background</b> in Appearance and the open panel takes its colours from the cover art.</div>
        <div>Turn on the <b>Bluetooth devices</b> overlay in General and buds or a controller flash in the pill with their battery.</div>
        <div>Turn on <b>Windows notifications in the notch</b> and new notifications show in the pill, then wait in Calendar.</div>
        <div>Pick a city in Location &amp; prayer to get weather, prayer times and a heads-up before each prayer.</div>
        <div>Turn on <b>Hide in full screen</b> so games and videos get the whole screen. It comes back on its own.</div>
        <div>Reorder or hide pages in Sections. Put the page you open most first and the wheel lands there sooner.</div>
        <div>On a weaker GPU, turn on <b>Reduce GPU usage</b>. The loops stop and the pill still does everything.</div>
      </div>
      <div className="row" style={{ marginTop: 16 }}>
        <button className="btn primary" onClick={() => { setOnboarded(true); go("general"); }}>Got it</button>
        <span className="faint">Paranoia keeps running in the tray. Everything stays on this PC.</span>
      </div>
    </>
  );
}

function General() {
  const [s, patch] = useSettings();
  const [portable, setPortable] = useState(false);
  const [portableWritable, setPortableWritable] = useState(true);
  useEffect(() => {
    void isPortableBuild().then(setPortable);
    void invoke<boolean>("portable_writable").then(setPortableWritable).catch(() => {});
  }, []);
  const [auto, setAuto] = useState<boolean | null>(null);
  const [autoErr, setAutoErr] = useState("");
  useEffect(() => {
    autoIs().then(setAuto).catch(() => setAutoErr("Could not read the Windows startup setting."));
  }, []);
  useEvent<boolean>("autostart-changed", setAuto);
  const { keys } = useHotkeys();
  const ov = (k: keyof S["overlays"], v: boolean) => patch({ overlays: { ...s.overlays, [k]: v } });
  const [upd, setUpd] = useState<UpdateResult | "checking" | null>(null);
  const [updPct, setUpdPct] = useState<number | null | "installing" | "failed">(null);
  const installUpd = async () => {
    setUpdPct("installing");
    try { await installAnyUpdate((p) => setUpdPct(p ?? "installing")); }
    catch { setUpdPct("failed"); }
  };
  const [winNoteDenied, setWinNoteDenied] = useState(false);
  const checkUpd = async () => { setUpdPct(null); setUpd("checking"); setUpd(await checkForUpdate()); };
  return (
    <>
      <h1>General</h1>
      <p className="lead">Paranoia runs in the tray. Right-click the tray icon for Exit.</p>
      {portable && !portableWritable && (
        <p className="hint" role="alert" style={{ color: "var(--bad)" }}>This portable folder is read-only, so settings and clipboard history cannot be saved. Move Paranoia to a writable folder and restart it.</p>
      )}
      {/* Portable mode never writes the Windows Run registry, so the
          startup toggle is not offered there. */}
      {!portable && (<>
      <Opt title="Start with Windows" desc="Open Paranoia quietly when you sign in. On by default from the first install; turn it off here or in the tray and it stays off.">
        <Toggle
          on={auto ?? false}
          disabled={auto === null}
          onChange={async (v) => {
            setAutoErr("");
            try {
              if (v) await autoOn();
              else await autoOff();
              const now = await autoIs();
              setAuto(now);
              if (now !== v) setAutoErr("Windows did not apply that. Try again.");
              // Keep the tray check mark in step.
              void emit("autostart-changed", now);
            } catch {
              // Re-read the real state; never leave the switch lying.
              setAutoErr("Could not change the Windows startup setting.");
              autoIs().then(setAuto).catch(() => setAuto(null));
            }
          }}
        />
      </Opt>
      {autoErr && <p className="hint" role="alert" style={{ color: "var(--bad)" }}>{autoErr}</p>}
      </>)}
      <Opt title="Hide in full screen" desc="Hide the notch while a game, video or slideshow fills the screen.">
        <Toggle on={s.hideFullscreen} onChange={(v) => patch({ hideFullscreen: v })} />
      </Opt>
      <Opt title="See behind the notch" desc={<>Hold this key with the pointer on the notch and it fades away, so you can see and click what is under it. It comes back when the pointer moves away. <kbd>{keys.hide || "Tray > Hide notch"}</kbd> hides or shows the notch completely.</>}>
        <DropSelect style={{ width: 160 }} value={s.peekKey} onChange={(v) => patch({ peekKey: v as S["peekKey"] })}>
          <option value="ctrl">Hold Ctrl</option>
          <option value="alt">Hold Alt</option>
          <option value="shift">Hold Shift</option>
          <option value="off">Off</option>
        </DropSelect>
      </Opt>
      <Opt
        title="Minimize the notch"
        desc={`Shrinks the pill to a tiny square (classic style) or a floating circle (floating / Glass). Hover it to open the panel. The tray icon or ${keys.hide || "the hide shortcut"} still hides the notch completely.`}
      >
        <Toggle on={s.minimized} onChange={(v) => patch({ minimized: v })} />
      </Opt>
      <Opt title="Reduce GPU usage" desc="Stops the looping animations (beatwaves, spinning cover, title effects) and turns Glass back into a plain frosted wash. Turn this on if Task Manager shows the WebView2 GPU process eating CPU.">
        <Toggle on={s.motion === "battery"} onChange={(v) => patch({ motion: v ? "battery" : "fluid", reduceGpu: v })} />
      </Opt>
      <Opt title="Windows notifications in the notch" desc="New Windows notifications flash in the pill and land in the Calendar list. Windows may ask for access the first time; titles never leave your PC.">
        <Toggle on={s.winNotifications} onChange={(v) => { patch({ winNotifications: v }); setWinNoteDenied(false); if (v) void invoke<string>("win_notifications_status", { request: true }).then((st) => setWinNoteDenied(st === "denied")).catch(() => setWinNoteDenied(true)); }} />
      </Opt>
      {s.winNotifications && winNoteDenied && (
        <p className="hint">Windows said no. Allow it in Windows Settings &gt; Privacy &amp; security &gt; Notifications, then toggle this off and on.</p>
      )}
      <Opt title="24-hour clock">        <Toggle on={s.use24h} onChange={(v) => patch({ use24h: v })} />
      </Opt>
      <h2>Updates</h2>
      <Opt title="Check for updates automatically" desc={`Paranoia ${CURRENT_VERSION}. Checks GitHub once a day and notifies you in the notch and Windows when a newer release is out. Nothing installs by itself; Update now installs it and restarts Paranoia.`}>
        <Toggle on={s.autoUpdateCheck} onChange={(v) => patch({ autoUpdateCheck: v })} />
      </Opt>
      <Opt
        title="Check now"
        desc={
          upd === "checking" ? "Checking…" :
          updPct === "installing" ? "Downloading update…" :
          typeof updPct === "number" ? `Downloading update… ${updPct}%` :
          updPct === "failed" ? "In-app update failed. Retry, or download it manually." :
          upd?.state === "update" ? portable ? `Version ${upd.version} is available. Portable update swaps Paranoia.exe in this folder; your data stays.` : `Version ${upd.version} is available.` :
          upd?.state === "current" ? "You are on the latest version." :
          upd?.state === "none" ? "No release published yet." :
          upd?.state === "error" ? "Could not check (offline?)." : "Manual check against GitHub Releases."
        }
      >
        {upd && upd !== "checking" && upd.state === "update" && updPct === "failed" && (
          <button className="btn" onClick={() => void invoke("open_url", { url: upd.url })}>Download</button>
        )}
        {upd && upd !== "checking" && upd.state === "update" && (
          <button className="btn" onClick={() => void installUpd()} disabled={updPct === "installing" || typeof updPct === "number"}>{updPct === "failed" ? "Retry" : "Update now"}</button>
        )}
        <button className="btn" onClick={() => void checkUpd()} disabled={upd === "checking" || updPct === "installing" || typeof updPct === "number"}>Check for updates</button>
      </Opt>
      <Opt title="Developer mode" desc="Shows screenshot tools for Glass: Show in screenshots and Export screenshot PNG, including its hotkey and tray entry. Off, those stay hidden and disabled.">
        <Toggle on={s.developerMode} onChange={(v) => {
          patch(v ? { developerMode: true } : { developerMode: false, glassScreenshot: false });
          // Register/unregister the export hotkey live; the explicit
          // flag covers the kv write not having landed yet.
          void invoke("set_shortcuts", { shortcuts: { ...SHORTCUT_DEFAULTS, ...s.shortcuts }, developerMode: v }).catch(() => {});
        }} />
      </Opt>
      <h2>Overlays in the notch</h2>
      <Opt title="Volume"><Toggle on={s.overlays.volume} onChange={(v) => ov("volume", v)} /></Opt>
      <Opt title="Brightness" desc="Laptops and tablets with a built-in screen."><Toggle on={s.overlays.brightness} onChange={(v) => ov("brightness", v)} /></Opt>
      <Opt title="Lock keys"><Toggle on={s.overlays.caps} onChange={(v) => ov("caps", v)} /></Opt>
      <Opt title="Keyboard language"><Toggle on={s.overlays.lang} onChange={(v) => ov("lang", v)} /></Opt>
      <Opt title="Bluetooth devices" desc="Controllers, mice, keyboards, headphones and other Bluetooth devices flash in the pill when they connect, with battery when Windows reports it."><Toggle on={s.overlays.bluetooth} onChange={(v) => ov("bluetooth", v)} /></Opt>
      <Opt title="Screenshot and download cards" desc="Show a card in the pill when a screenshot or download finishes, with Open, Copy and Reveal. Off by default; nothing is watched while it is off. Programs, scripts and shortcuts never open from the card, and no card shows while the PC is locked, the display is off, or a game or video is full screen.">
        <Toggle on={s.fileCards} onChange={(v) => patch({ fileCards: v })} />
      </Opt>
    </>
  );
}

function DockSection() {
  const [s, patch] = useSettings();
  return (
    <>
      <h1>Dock</h1>
      <p className="hint">One floating glass bar at the bottom, RustyFiles-style: AI status, recent windows (max 3), pinned apps with Start, media, tray, time and Trash. Hover the pinned apps for the magnification wave; the bar smart-hides over maximized windows and comes back at the bottom edge. Turning it on hides the Windows taskbar; ShellGuard restores it if Paranoia is killed or crashes. Ctrl+Alt+Shift+T always brings the taskbar back.</p>
      <Opt title="Dock" desc="Off by default. On hides the Windows taskbar and shows the floating Dock. Off restores the taskbar.">
        <Toggle on={s.dockEnabled} onChange={(v) => { patch({ dockEnabled: v, dockEdit: v ? s.dockEdit : false }); void invoke("dock_apply", { enabled: v }).catch(() => {}); }} />
      </Opt>
      <Opt title="Edit layout" desc="Drag handles appear on the Dock. Drag a whole category to move it; neighbours shift. Pinned apps reorder inside their category. Esc or Done exits.">
        <Toggle on={s.dockEdit} onChange={(v) => patch({ dockEdit: v })} />
      </Opt>
      <Opt title="Reset layout" desc="Category order and pinned apps back to the default.">
        <button className="btn" onClick={() => patch({ dockOrder: [...DOCK_CATS], dockPins: DOCK_DEFAULT_PINS, dockPinsImported: false })}>Reset</button>
      </Opt>
      <p className="hint">Dock look and mechanisms adapted from rustyfiles (MIT) with Dark's categories; see THIRD-PARTY-NOTICES. AI status shows unknown until a source is configured. Tray ^ shows the real Windows taskbar and tray; toggle Dock off and on to hide it again.</p>
    </>
  );
}

type MonitorInfo = { id: string; width: number; height: number; primary: boolean };

function Widgets() {
  const [s, patch] = useSettings();
  const [pending, setPending] = useState<WidgetId[]>([]);
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);
  const [monErr, setMonErr] = useState(false);
  const loadMonitors = () =>
    void invoke<MonitorInfo[]>("notch_list_monitors")
      .then((m) => { setMonitors(m); setMonErr(false); })
      .catch(() => setMonErr(true));
  useEffect(loadMonitors, []);
  const zones = (Intl as unknown as { supportedValuesOf?: (k: string) => string[] }).supportedValuesOf?.("timeZone") ?? [];
  const [tz, setTz] = useState("");
  const pick = (id: WidgetId) => {
    const p = pending.includes(id) ? pending.filter((x) => x !== id) : [...pending, id];
    if (p.length === 2) {
      patch({ widgets: [p[0], p[1]] });
      setPending([]);
    } else setPending(p);
  };
  const shown = pending.length ? pending : s.widgets;
  return (
    <>
      <h1>Notch & widgets</h1>
      <Opt
        title="Monitor"
        desc={
          monErr
            ? "Could not list monitors. The notch stays where it is; reopen Settings to try again."
            : monitors.length > 1
              ? "Which screen the notch lives on. If that monitor is unplugged, the notch falls back to the primary screen and returns when you plug it back in."
              : "Only one monitor detected. Plug in another screen and it will show up here."
        }
      >
        <DropSelect
          style={{ width: 240 }}
          value={s.monitor}
          onFocus={loadMonitors}
          onChange={(v) => patch({ monitor: v })}
        >
          <option value="">Primary monitor (automatic)</option>
          {monitors.map((m, i) => (
            <option key={m.id} value={m.id}>
              {`Display ${i + 1} · ${m.width} x ${m.height}${m.primary ? " · Primary" : ""}`}
            </option>
          ))}
          {s.monitor && !monitors.some((m) => m.id === s.monitor) && (
            <option value={s.monitor}>Saved monitor (not connected)</option>
          )}
        </DropSelect>
      </Opt>
      <h2>Idle rotation</h2>
      <Opt
        title="Rotate the collapsed pill"
        desc="When nothing is playing, the pill cycles through the items below. Music, overlays and a running focus session still take over. At least one item stays on."
      >
        <Toggle on={s.idleRotation.enabled} onChange={(v) => patch({ idleRotation: { ...s.idleRotation, enabled: v } })} />
      </Opt>
      <Reveal open={s.idleRotation.enabled}>
        <>
          {(
            [
              ["time", "Time", "Your clock"],
              ["prayer", "Next prayer", "Time left, needs a city in Location & prayer"],
              ["weather", "Weather", "Needs a city in Location & prayer"],
              ["moon", "Moon", "Phase and how lit it is"],
              ["world", "World clock", "One of your world clock cities"],
              ["logo", "Logo animation", "The purple and gold eyes look left and right"],
            ] as [IdleItemId, string, string][]
          ).map(([id, name, desc]) => {
            const on = s.idleRotation.items.includes(id);
            const last = on && s.idleRotation.items.length === 1;
            return (
              <Opt key={id} title={name} desc={desc}>
                {on && (
                  <>
                    <NumInput
                      min={2}
                      max={30}
                      width={64}
                      value={s.idleRotation.durations[id]}
                      label={`${name} seconds`}
                      onCommit={(v) =>
                        patch({
                          idleRotation: {
                            ...s.idleRotation,
                            durations: { ...s.idleRotation.durations, [id]: v },
                          },
                        })
                      }
                    />
                    <span className="faint">sec</span>
                  </>
                )}
                <Toggle
                  on={on}
                  disabled={last}
                  onChange={(v) =>
                    patch({
                      idleRotation: {
                        ...s.idleRotation,
                        items: v ? [...s.idleRotation.items, id] : s.idleRotation.items.filter((x) => x !== id),
                      },
                    })
                  }
                />
              </Opt>
            );
          })}
          {s.idleRotation.items.includes("world") && (
            <Opt title="World clock city">
              <DropSelect
                style={{ width: 200 }}
                value={s.clocks.includes(s.idleRotation.worldTz) ? s.idleRotation.worldTz : (s.clocks[0] ?? "")}
                onChange={(v) => patch({ idleRotation: { ...s.idleRotation, worldTz: v } })}
              >
                {s.clocks.map((c) => (
                  <option key={c} value={c}>{c.replace(/_/g, " ")}</option>
                ))}
              </DropSelect>
            </Opt>
          )}
          <Opt title="Transition">
            <DropSelect
              style={{ width: 200 }}
              value={s.idleRotation.transition}
              onChange={(v) => patch({ idleRotation: { ...s.idleRotation, transition: v as IdleTransition } })}
            >
              <option value="fade">Fade in / out</option>
              <option value="slide-lr">Left to right</option>
              <option value="slide-rl">Right to left</option>
              <option value="slide-du">Down to up</option>
              <option value="slide-ud">Up to down</option>
              <option value="zoom">Zoom in / out</option>
            </DropSelect>
          </Opt>
        </>
      </Reveal>

      <h2>Home widgets · choose 2 of 9</h2>
      <p className="lead" style={{ marginTop: -4 }}>{pending.length === 1 ? "Now pick the second one." : "Click two widgets in the order you want them."}</p>
      <div className="wgrid">
        {WIDGETS.map((w) => {
          const i = shown.indexOf(w.id);
          return (
            <button key={w.id} className={`wopt ${i >= 0 ? "on" : ""}`} aria-pressed={i >= 0} onClick={() => pick(w.id)}>
              <Icon name={w.icon} size={16} />
              <span>{w.name}</span>
              {i >= 0 && <span className="num">{i + 1}</span>}
            </button>
          );
        })}
      </div>
      <h2>Weather</h2>
      <Opt title="Units">
        <DropSelect style={{ width: 160 }} value={s.tempUnit} onChange={(v) => patch({ tempUnit: v as S["tempUnit"] })}>
          <option value="celsius">Celsius</option>
          <option value="fahrenheit">Fahrenheit</option>
        </DropSelect>
      </Opt>

      <h2>World clock</h2>
      <div className="list">
        {s.clocks.map((c) => (
          <div key={c} className="item">
            <span className="grow">{c.replace(/_/g, " ")}</span>
            <button className="icon-btn" aria-label={`Remove ${c.replace(/_/g, " ")}`} title="Remove" onClick={() => patch({ clocks: s.clocks.filter((x) => x !== c) })}><Icon name="x" size={13} /></button>
          </div>
        ))}
      </div>
      <div className="row" style={{ marginTop: 8 }}>
        <input className="field grow" list="tzs" aria-label="Add a time zone" placeholder="Add a time zone, e.g. Asia/Jakarta" value={tz} onChange={(e) => setTz(e.target.value)} />
        <datalist id="tzs">{zones.map((z) => <option key={z} value={z} />)}</datalist>
        <button className="btn" disabled={!zones.includes(tz) || s.clocks.includes(tz)} onClick={() => (patch({ clocks: [...s.clocks, tz] }), setTz(""))}>Add</button>
      </div>

      <h2>Countdown</h2>
      <div className="row">
        <input className="field grow" aria-label="Countdown label" value={s.countdown.label} onChange={(e) => patch({ countdown: { ...s.countdown, label: e.target.value } })} placeholder="Label" />
        <input className="field" type="date" aria-label="Countdown date" style={{ width: 170 }} value={s.countdown.date} onChange={(e) => patch({ countdown: { ...s.countdown, date: e.target.value } })} />
      </div>

      <h2>Focus & water</h2>
      <Opt title="Focus length (minutes)">
        <NumInput min={1} max={180} width={90} value={s.focusMinutes} onCommit={(v) => patch({ focusMinutes: v })} />
      </Opt>
      <Opt title="Break length (minutes)">
        <NumInput min={1} max={60} width={90} value={s.breakMinutes} onCommit={(v) => patch({ breakMinutes: v })} />
      </Opt>
      <Opt title="Alarm when focus ends" desc="An alarm with a chime, like a phone alarm. Stop starts your break, +5 min keeps you focused a little longer.">
        <Toggle on={s.focusAlarm} onChange={(v) => patch({ focusAlarm: v })} />
      </Opt>
      <Reveal open={s.focusAlarm}>
        <>
          <Opt title="Fullscreen alarm" desc="On: the alarm fills the screen. Off: a small window at the top of the screen that still rings until you press Stop or +5 min.">
            <Toggle on={s.alarmFullscreen} onChange={(v) => patch({ alarmFullscreen: v })} />
          </Opt>
          <Opt title="Pause music during the alarm" desc="The music starts again when you press Stop or +5 min.">
            <Toggle on={s.alarmPauseMusic} onChange={(v) => patch({ alarmPauseMusic: v })} />
          </Opt>
        </>
      </Reveal>
      <Opt title="Daily water goal (glasses)">
        <NumInput min={1} max={30} width={90} value={s.waterGoal} onCommit={(v) => patch({ waterGoal: v })} />
      </Opt>
      <Opt title="Glass size (ml)">
        <NumInput min={50} max={1000} step={50} width={90} value={s.waterGlassMl} onCommit={(v) => patch({ waterGlassMl: v })} />
      </Opt>
    </>
  );
}

function MediaPlayer() {
  const [s, patch] = useSettings();
  const covers = [
    ["default", "Default"],
    ["rounded", "Rounded"],
    ["spin", "Rounded, rotating"],
    ["bouncy", "Bouncy"],
    ["off", "Off"],
  ] as const;
  const titles = [
    ["default", "Default"],
    ["glow", "Glow"],
    ["flicker", "Flicker"],
    ["neon", "Neon"],
    ["glitch", "Glitch"],
    ["gradient", "Gradient"],
    ["off", "Off"],
  ] as const;
  return (
    <>
      <h1>Media Player</h1>
      <p className="lead">How the song on Home looks. Changes apply live, play something and hover the notch to preview.</p>
      <h2>Album cover</h2>
      <div className="segmented">
        {covers.map(([id, name]) => (
          <button key={id} className={`wopt ${s.coverStyle === id ? "on" : ""}`} aria-pressed={s.coverStyle === id} onClick={() => patch({ coverStyle: id })}>
            <Icon name="music" size={16} />
            <span>{name}</span>
          </button>
        ))}
      </div>
      <Reveal open={s.coverStyle === "spin"}>
        <Slider
          title="Rotation speed"
          desc="Seconds for one full turn. Lower is faster."
          value={s.coverSpinSeconds}
          min={4}
          max={30}
          format={(v) => `${v}s / turn`}
          onChange={(v) => patch({ coverSpinSeconds: v })}
        />
      </Reveal>
      <Reveal open={s.coverStyle === "bouncy"}>
        <Slider
          title="Bouncy intensity"
          desc="How hard the cover bounces with the music."
          value={s.bouncyIntensity}
          min={0}
          max={100}
          format={(v) => `${v}%`}
          onChange={(v) => patch({ bouncyIntensity: v })}
        />
      </Reveal>
      <h2>Song title effect</h2>
      <div className="segmented">
        {titles.map(([id, name]) => (
          <button key={id} className={`wopt ${s.titleEffect === id ? "on" : ""}`} aria-pressed={s.titleEffect === id} onClick={() => patch({ titleEffect: id })}>
            <span className={`title-${id}`}>{name}</span>
          </button>
        ))}
      </div>
      <Reveal open={s.titleEffect === "glitch"}>
        <Slider
          title="Glitch intensity"
          desc="How strong and frequent the glitch slices are."
          value={s.glitchIntensity}
          min={0}
          max={100}
          format={(v) => `${v}%`}
          onChange={(v) => patch({ glitchIntensity: v })}
        />
      </Reveal>
      <Reveal open={s.titleEffect === "gradient"}>
        <Slider
          title="Gradient speed"
          desc="Seconds for one full sweep of the gradient across the title. Lower is faster."
          value={s.gradientSeconds}
          min={1}
          max={10}
          format={(v) => `${v}s`}
          onChange={(v) => patch({ gradientSeconds: v })}
        />
      </Reveal>
      <h2>Show / hide</h2>
      <Opt title="Artist name">
        <Toggle on={s.showArtist} onChange={(v) => patch({ showArtist: v })} />
      </Opt>
      <Opt title="Album name">
        <Toggle on={s.showAlbum} onChange={(v) => patch({ showAlbum: v })} />
      </Opt>
      <Opt title="Source app" desc="The Spotify / browser chip next to the album name.">
        <Toggle on={s.showSourceApp} onChange={(v) => patch({ showSourceApp: v })} />
      </Opt>
      <h2>Collapsed pill</h2>
      <Opt
        title="Pill time glow"
        desc="In the collapsed pill, the clock time next to the cover is bold with a soft glow and shadow so it stands out at a glance. The song title itself shows on hover, and in the pill when lyrics are on."
      >
        <Toggle on={s.pillTitleGlow} onChange={(v) => patch({ pillTitleGlow: v })} />
      </Opt>
      <Reveal open={s.pillTitleGlow}>
        <Slider
          title="Glow intensity"
          value={s.pillTitleGlowIntensity}
          min={0}
          max={100}
          format={(v) => `${v}%`}
          onChange={(v) => patch({ pillTitleGlowIntensity: v })}
        />
      </Reveal>
      <h2>Music apps</h2>
      <Opt title="Follow playing app automatically" desc="When Spotify and a browser both have music, Paranoia shows and controls the one that is actually playing. Turn off to stick to the app you pick in the Home session chips.">
        <Toggle on={s.followPlayingApp} onChange={(v) => patch({ followPlayingApp: v })} />
      </Opt>
      <h2>Lyrics</h2>
      <Opt title="Synced lyrics" desc="Off by default. Toggle it any time with the lyrics button next to the play controls.">
        <Toggle on={s.lyrics} onChange={(v) => patch({ lyrics: v, lyricsInPill: v })} />
      </Opt>
      <Opt title="Keep lyrics in the pill" desc="When lyrics are on and you move the pointer away, the collapsed pill keeps showing the current line, like a karaoke bar.">
        <Toggle on={s.lyricsInPill} onChange={(v) => patch({ lyricsInPill: v })} />
      </Opt>
    </>
  );
}

function hslToHex(h: number, s: number, l: number): string {
  const sn = s / 100;
  const ln = l / 100;
  const k = (n: number) => (n + h / 30) % 12;
  const a = sn * Math.min(ln, 1 - ln);
  const f = (n: number) => ln - a * Math.max(-1, Math.min(k(n) - 3, Math.min(9 - k(n), 1)));
  const to = (x: number) => Math.round(255 * x).toString(16).padStart(2, "0");
  return `#${to(f(0))}${to(f(8))}${to(f(4))}`;
}

/** Glass look controls, shown only for the Glass shape. Dragging sends a
 *  throttled live preview to Rust (trailing, unchanged values skipped) and
 *  persists only on release, so a drag never writes settings per tick.
 *  Presets/Reset are clicks: preview + persist at once, no-op if equal. */
function GlassControls({ s, patch }: { s: S; patch: (p: Partial<S>) => void }) {
  const stored: GlassLook = { frost: s.glassFrost, tint: s.glassTint, opacity: s.glassOpacity };
  const [draft, setDraft] = useState<GlassLook>(stored);
  const draftRef = useRef(draft);
  const dirty = useRef(false); // mid-drag: stored sync must not fight the cursor
  const lastSent = useRef<GlassLook | null>(stored);
  const lastAt = useRef(0);
  const timer = useRef(0);
  const persisted = useRef<GlassLook>(stored);

  useEffect(() => {
    if (!dirty.current) {
      draftRef.current = stored;
      setDraft(stored);
      lastSent.current = stored;
      persisted.current = stored;
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [s.glassFrost, s.glassTint, s.glassOpacity]);
  useEffect(() => () => window.clearTimeout(timer.current), []);

  const send = (look: GlassLook, force = false) => {
    if (lastSent.current && sameGlass(lastSent.current, look)) return;
    const now = Date.now();
    if (!force && !glassSendDue(lastSent.current, look, lastAt.current, now)) {
      // Trailing send: the last drag value always lands, at most ~15/s.
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => send(draftRef.current, true), 64 - (now - lastAt.current));
      return;
    }
    window.clearTimeout(timer.current);
    lastSent.current = look;
    lastAt.current = now;
    void invoke("notch_set_glass_look", { ...look }).catch(() => {});
  };
  const commit = (look: GlassLook) => {
    send(look, true);
    if (sameGlass(persisted.current, look)) return;
    persisted.current = look;
    patch({ glassFrost: look.frost, glassTint: look.tint, glassOpacity: look.opacity });
  };
  const change = (key: keyof GlassLook, v: number) => {
    dirty.current = true;
    const next = { ...draftRef.current, [key]: v };
    draftRef.current = next;
    setDraft(next);
    send(next);
  };
  const release = () => {
    dirty.current = false;
    commit(draftRef.current);
  };
  const apply = (look: GlassLook) => {
    if (sameGlass(draftRef.current, look) && sameGlass(persisted.current, look)) return;
    dirty.current = false;
    draftRef.current = look;
    setDraft(look);
    commit(look);
  };
  const slider = (title: string, desc: string, key: keyof GlassLook, format: (v: number) => string) => (
    <Slider title={title} desc={desc} value={draft[key]} min={0} max={100} step={1} format={format}
      onChange={(v) => change(key, v)} onRelease={release} />
  );
  return (
    <>
      <Opt title="Glass look" desc="Pick a starting point, then fine-tune below. Changes preview on the pill as you drag.">
        <div className="segmented" style={{ width: 230 }}>
          {GLASS_PRESETS.map((preset) => (
            <button key={preset.id} className={`wopt ${sameGlass(draft, preset.look) ? "on" : ""}`}
              aria-pressed={sameGlass(draft, preset.look)} onClick={() => apply(preset.look)}><span>{preset.name}</span></button>
          ))}
        </div>
      </Opt>
      {slider("Frost", "Blur behind the pill. Higher hides more of what is behind it.", "frost", (v) => `${v}`)}
      {slider("Tint", "Dark tone laid over the glass.", "tint", (v) => `${v}`)}
      {slider("Opacity", "How solid the glass itself is. Peek still fades it all the way out.", "opacity", (v) => `${v}%`)}
      <Opt title="Reset glass" desc="Back to frost 10, tint 50, opacity 100%.">
        <button className="btn sm" disabled={sameGlass(draft, GLASS_DEFAULT) && sameGlass(persisted.current, GLASS_DEFAULT)}
          onClick={() => apply(GLASS_DEFAULT)}>Reset</button>
      </Opt>
      {s.motion === "battery" && (
        <p className="faint" style={{ fontSize: 12, lineHeight: 1.5, margin: "8px 2px" }}>
          Battery saver keeps the plain frosted wash, so there is no live preview right now. Your values are saved and apply when Motion is Fluid or Balanced again.
        </p>
      )}
    </>
  );
}

function Appearance() {
  const [s, patch] = useSettings();
  const [fontErr, setFontErr] = useState("");
  // On some PCs HyperGlass can only keep itself out of its capture by
  // hiding Paranoia from every screenshot, recording and screen share.
  // Say so where the style is picked, not after a stream misses the notch.
  const [glassAffinity, setGlassAffinity] = useState(false);
  const [shotState, setShotState] = useState("");
  useEffect(() => {
    if (s.notchStyle !== "glass") { setGlassAffinity(false); return; }
    let alive = true;
    const ask = () => invoke<string>("notch_glass_capture_mode")
      .then((m) => { if (alive) setGlassAffinity(m === "affinity"); })
      .catch(() => {});
    ask();
    // The engine picks its mode as it starts; ask again once it has.
    const t = setTimeout(ask, 1500);
    return () => { alive = false; clearTimeout(t); };
  }, [s.notchStyle]);
  const [removedFont, setRemovedFont] = useState<{ id: string; name: string; dataUrl: string; wasActive: boolean } | null>(null);
  const fontFile = useRef<HTMLInputElement>(null);
  const fontBusy = useRef(false);
  const addFont = async (file: File | undefined) => {
    setFontErr("");
    if (!file || fontBusy.current) return;
    fontBusy.current = true;
    try {
      await addFontInner(file);
    } finally {
      fontBusy.current = false;
    }
  };
  const addFontInner = async (file: File) => {
    if (!/\.(ttf|otf|woff2?)$/i.test(file.name)) return setFontErr("Pick a .ttf, .otf, .woff or .woff2 font file.");
    if (file.size > 3 * 1024 * 1024) return setFontErr("That font is over 3 MB. Pick a smaller file so settings stay light.");
    if (s.customFonts.length >= 6) return setFontErr("You already have 6 custom fonts. Remove one first.");
    const dataUrl = await new Promise<string>((resolve, reject) => {
      const r = new FileReader();
      r.onload = () => resolve(String(r.result));
      r.onerror = () => reject(r.error);
      r.readAsDataURL(file);
    }).catch(() => "");
    const ext = file.name.split(".").pop()!.toLowerCase();
    const mime = ext === "woff2" ? "font/woff2" : ext === "woff" ? "font/woff" : ext === "otf" ? "font/otf" : "font/ttf";
    const entry = {
      id: uid(),
      name: file.name.replace(/\.[^.]+$/, "").replace(/[-_]+/g, " ").trim() || "Custom font",
      // FileReader gives octet-stream for fonts; normalise to the real
      // type so the store guard accepts it and loaders get the right MIME.
      dataUrl: dataUrl.replace(/^data:[^;]*/, `data:${mime}`),
    };
    if (!entry.dataUrl.startsWith("data:font/") || !(await registerCustomFont(entry))) {
      return setFontErr("That file could not be loaded as a font. Try another one.");
    }
    void settingsListOp("customFonts", "add", entry, { select: true }).catch(() => setFontErr("That font could not be saved."));
  };
  const theme = (p: Partial<S["theme"]>) => patch({ theme: { ...s.theme, ...p } });
  const modes = [
    ["preset", "Preset"],
    ["solid", "Solid"],
    ["gradient", "Gradient"],
  ] as const;
  const surprise = () => {
    if (Math.random() < 0.5) {
      const preset = THEME_PRESETS[Math.floor(Math.random() * THEME_PRESETS.length)];
      theme({ mode: "preset", preset: preset.id });
    } else {
      const h = Math.floor(Math.random() * 360);
      const h2 = (h + 60 + Math.floor(Math.random() * 180)) % 360;
      theme({ mode: "gradient", gradA: hslToHex(h, 85, 65), gradB: hslToHex(h2, 85, 60) });
    }
  };
  const colorStyle: React.CSSProperties = { width: 52, height: 34, padding: 2, borderRadius: 8, cursor: "pointer" };
  return (
    <>
      <h1>Appearance</h1>
      <p className="lead">Shape, size and motion first. Colours and font below. Changes apply live.</p>
      <Opt title="Shape" desc="Notch hangs from the top edge. Island floats below it. Glass floats and bends and frosts the live screen behind it (GPU).">
        <div className="segmented" style={{ width: 230 }}>
          {([["classic", "Notch"], ["floating", "Island"], ["glass", "Glass"]] as const).map(([id, name]) => (
            <button key={id} className={`wopt ${s.notchStyle === id ? "on" : ""}`} aria-pressed={s.notchStyle === id} onClick={() => patch({ notchStyle: id })}><span>{name}</span></button>
          ))}
        </div>
      </Opt>
      {glassAffinity && s.developerMode && (
        <p className="faint" style={{ fontSize: 12, lineHeight: 1.5, margin: "8px 2px" }}>
          On this PC, Glass hides Paranoia from screenshots, recordings and screen sharing. Turn on Show in screenshots below when you need it visible there.
        </p>
      )}
      <Reveal open={s.notchStyle === "glass"}>
        <GlassControls s={s} patch={patch} />
        {s.developerMode && <>
        <Opt title="Show in screenshots" desc="Pauses the live glass backdrop and uses the frosted look, so Paranoia appears in screenshots, recordings and screen sharing. Turn it off to bring live glass back.">
          <Toggle on={s.glassScreenshot} onChange={(v) => patch({ glassScreenshot: v })} />
        </Opt>
        <Opt title="Export screenshot PNG" desc="Saves the current pill or panel, live Glass look included, as a PNG in Pictures / Screenshots. Default hotkey Ctrl+Alt+P, rebind it in Shortcuts. Paranoia composes the image itself, so capture hiding does not apply. Open the panel first to export it open.">
          <button className="btn" onClick={() => { setShotState("Saving..."); void invoke<string>("notch_export_png").then((p) => setShotState(`Saved: ${p}`)).catch(() => setShotState("Export failed. Try again with the pill visible.")); }}>Export PNG</button>
        </Opt>
        {shotState && <p className="faint" style={{ fontSize: 12, lineHeight: 1.5, margin: "8px 2px" }}>{shotState}</p>}
        </>}
      </Reveal>
      <Slider title="Size" desc="The pill, its card and text scale together." value={s.notchScale} min={80} max={150} step={5} format={(v) => `${v}%`} onChange={(v) => patch({ notchScale: v })} />
      <Slider title="Open size" desc="How big Paranoia grows when it opens. The resting pill stays the size above." value={s.openScale} min={70} max={130} step={5} format={(v) => `${v}%`} onChange={(v) => patch({ openScale: v })} />
      <Opt title="Motion" desc="Fluid keeps every loop. Balanced slows the loops and drops the cursor spotlight. Battery saver stops loops, like Reduce GPU.">
        <div className="segmented" style={{ width: 260 }}>
          {([["fluid", "Fluid"], ["balanced", "Balanced"], ["battery", "Battery saver"]] as const).map(([id, name]) => (
            <button key={id} className={`wopt ${s.motion === id ? "on" : ""}`} aria-pressed={s.motion === id} onClick={() => patch({ motion: id, reduceGpu: id === "battery" })}><span>{name}</span></button>
          ))}
        </div>
      </Opt>
      <Opt title="Minimalist" desc="Home drops the two widgets. With lyrics on, media and controls sit left, lyrics right, split by a line. Other pages lose decoration only.">
        <Toggle on={s.minimal} onChange={(v) => patch({ minimal: v })} />
      </Opt>
      <Opt title="Dynamic background" desc="While media plays, the panel background uses its cover art. Off, or Reduce GPU, removes it completely.">
        <Toggle on={s.dynamicBg} onChange={(v) => patch({ dynamicBg: v })} />
      </Opt>
      <Opt title="Album palette" desc="The pill glow, bars and progress take a colour from the current track cover. Changes crossfade per track.">
        <Toggle on={s.albumPalette} onChange={(v) => patch({ albumPalette: v })} />
      </Opt>
      <h2>Theme</h2>
      <div className="segmented">
        {modes.map(([id, name]) => (
          <button key={id} className={`wopt ${s.theme.mode === id ? "on" : ""}`} aria-pressed={s.theme.mode === id} onClick={() => theme({ mode: id })}>
            <span>{name}</span>
          </button>
        ))}
      </div>
      <Reveal open={s.theme.mode === "preset"}>
        <div className="wgrid" style={{ marginTop: 8 }}>
          {THEME_PRESETS.map((preset) => (
            <button
              key={preset.id}
              className={`wopt ${s.theme.preset === preset.id ? "on" : ""}`} aria-pressed={s.theme.preset === preset.id}
              onClick={() => theme({ mode: "preset", preset: preset.id })}
              style={{ flexDirection: "column", alignItems: "stretch", textAlign: "left" }}
            >
              <span
                style={{
                  height: 28,
                  borderRadius: 8,
                  background: `linear-gradient(120deg, ${preset.a}, ${preset.b}${preset.c ? `, ${preset.c}` : ""})`,
                }}
              />
              <span>{preset.name}</span>
            </button>
          ))}
        </div>
      </Reveal>
      <Reveal open={s.theme.mode === "solid"}>
        <Opt title="Accent colour" desc="One colour used for accents and highlights.">
          <input type="color" value={s.theme.solid} onChange={(e) => theme({ solid: e.target.value })} style={colorStyle} aria-label="Accent colour" />
          <span className="faint tnum">{s.theme.solid}</span>
        </Opt>
      </Reveal>
      <Reveal open={s.theme.mode === "gradient"}>
        <>
          <Opt title="Gradient start">
            <input type="color" value={s.theme.gradA} onChange={(e) => theme({ gradA: e.target.value })} style={colorStyle} aria-label="Gradient start colour" />
            <span className="faint tnum">{s.theme.gradA}</span>
          </Opt>
          <Opt title="Gradient end">
            <input type="color" value={s.theme.gradB} onChange={(e) => theme({ gradB: e.target.value })} style={colorStyle} aria-label="Gradient end colour" />
            <span className="faint tnum">{s.theme.gradB}</span>
          </Opt>
          <div
            style={{
              height: 28,
              borderRadius: 8,
              marginTop: 8,
              background: `linear-gradient(120deg, ${s.theme.gradA}, ${s.theme.gradB})`,
            }}
          />
        </>
      </Reveal>
      <div className="row" style={{ marginTop: 14 }}>
        <button className="btn" onClick={surprise}>
          <Icon name="spark" size={13} /> Surprise me
        </button>
        <span className="faint">A random preset, or a random two-colour gradient.</span>
      </div>
      <Opt title="Spotlight border" desc="A theme-coloured light follows your cursor along the notch and card borders. Off removes it completely.">
        <Toggle on={s.spotlight} onChange={(v) => patch({ spotlight: v })} />
      </Opt>
      <h2>Widgets</h2>
      <Opt title="Widget gradients" desc="Warm-to-cool gradient on the Home widget squares. Off returns the flat look.">
        <Toggle on={s.widgetGradients} onChange={(v) => patch({ widgetGradients: v })} />
      </Opt>
      <h2>Font</h2>
      <div className="wgrid">
        {FONTS.map((f) => (
          <button key={f.id} className={`wopt ${s.font === f.id ? "on" : ""}`} aria-pressed={s.font === f.id} onClick={() => patch({ font: f.id })} style={{ fontFamily: f.stack }}>
            <span>{f.name}</span>
          </button>
        ))}
        {s.customFonts.map((f) => (
          <div key={f.id} className={`wopt ${s.font === `custom:${f.id}` ? "on" : ""}`} style={{ fontFamily: `"${customFontFamily(f.id)}", "Segoe UI", sans-serif` }}>
            <button
              className="wopt-main"
              aria-pressed={s.font === `custom:${f.id}`}
              onClick={() => patch({ font: `custom:${f.id}` })}
              title={f.name}
            >
              <span className="ellipsis">{f.name}</span>
            </button>
            <button
              className="icon-btn"
              aria-label={`Remove ${f.name}`}
              title="Remove font"
              style={{ marginLeft: "auto", opacity: 0.7 }}
              onClick={() => {
                setRemovedFont({ ...f, wasActive: s.font === `custom:${f.id}` });
                void settingsListOp("customFonts", "remove", f.id).catch(() => setFontErr("That font could not be removed."));
              }}
            >
              <Icon name="x" size={12} />
            </button>
          </div>
        ))}
        <button className="wopt" title="Add a .ttf, .otf, .woff or .woff2 font (max 3 MB)" onClick={() => fontFile.current?.click()}>
          <span>+ Add font</span>
        </button>
        <input
          ref={fontFile}
          type="file"
          accept=".ttf,.otf,.woff,.woff2,font/ttf,font/otf,font/woff,font/woff2"
          style={{ display: "none" }}
          aria-hidden="true"
          tabIndex={-1}
          onChange={(e) => { void addFont(e.target.files?.[0]); e.target.value = ""; }}
        />
      </div>
      {fontErr && <div className="error" style={{ marginTop: 8 }}>{fontErr}</div>}
      {removedFont && !s.customFonts.some((x) => x.id === removedFont.id) && (
        <div className="row" style={{ marginTop: 8 }}>
          <span className="faint">Font "{removedFont.name}" removed.</span>
          <button className="btn sm" disabled={s.customFonts.length >= 6} title={s.customFonts.length >= 6 ? "Remove a font first (6 max)" : undefined} onClick={async () => {
            if (s.customFonts.length >= 6) { setFontErr("You already have 6 custom fonts. Remove one first."); return; }
            const { wasActive, ...font } = removedFont;
            if (!(await registerCustomFont(font))) { setFontErr("That font could not be loaded again."); return; }
            void settingsListOp("customFonts", "add", font, { select: wasActive }).catch(() => setFontErr("That font could not be saved."));
            setRemovedFont(null);
          }}>Undo</button>
        </div>
      )}
      <p className="faint" style={{ fontSize: 12, margin: "8px 0 0" }}>
        Custom fonts are stored in Paranoia's settings on this PC only (max 3 MB each, 6 total) and apply in the notch, Ask and Settings.
      </p>
    </>
  );
}

function Sections() {
  const [s, patch] = useSettings();
  const names: Record<keyof S["sections"], string> = {
    home: "Home", calendar: "Calendar", tasks: "To-do",
    tools: "Tools", shelf: "Shelf",
  };
  const rows = s.sectionOrder;
  const visible = rows.filter((id) => s.sections[id]).length;
  const move = (i: number, dir: -1 | 1) => {
    const j = i + dir;
    if (j < 0 || j >= rows.length) return;
    const next = [...rows];
    [next[i], next[j]] = [next[j], next[i]];
    patch({ sectionOrder: next });
  };
  return (
    <>
      <h1>Sections</h1>
      <p className="lead">Choose the order sections show in the notch panel, and which ones show. At least one section stays visible.</p>
      {rows.map((id, i) => {
        const name = names[id];
        const on = s.sections[id];
        const last = on && visible <= 1;
        return (
          <Opt key={id} title={name} desc={last ? "At least one section stays visible" : undefined}>
            <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
              <button className="icon-btn" aria-label={`Move ${name} up`} title="Move up" disabled={i === 0} onClick={() => move(i, -1)}>
                <span style={{ display: "inline-flex", transform: "rotate(-90deg)" }}><Icon name="chevR" size={14} /></span>
              </button>
              <button className="icon-btn" aria-label={`Move ${name} down`} title="Move down" disabled={i === rows.length - 1} onClick={() => move(i, 1)}>
                <span style={{ display: "inline-flex", transform: "rotate(90deg)" }}><Icon name="chevR" size={14} /></span>
              </button>
              <Toggle
                on={on}
                label={`Show ${name}`}
                disabled={last}
                onChange={(v) => {
                  if (!v && visible <= 1) return;
                  const next = { ...s.sections };
                  next[id] = v;
                  patch({ sections: next });
                }}
              />
            </div>
          </Opt>
        );
      })}
    </>
  );
}

const MODELS = ["gemini-flash-latest", "gemini-flash-lite-latest", "gemini-pro-latest", "gemini-2.5-flash", "gemini-2.5-flash-lite"];

function AskSection() {
  const [s, patch] = useSettings();
  const [test, setTest] = useState<{ busy: boolean; msg: string; ok?: boolean }>({ busy: false, msg: "" });
  const [removedKey, setRemovedKey] = useState("");
  return (
    <>
      <h1>Ask & Translate</h1>
      <p className="lead">Ask Paranoia and Translate use Google Gemini with your own free key. The key is saved only on this PC and sent only to Google.</p>
      {s.geminiKey ? (
        <Opt title="Gemini API key" desc={`Saved: ${s.geminiKey.slice(0, 6)}…${s.geminiKey.slice(-4)}`}>
          <button
            className="btn"
            disabled={test.busy}
            onClick={async () => {
              setTest({ busy: true, msg: "Testing…" });
              try {
                await testKey(s.geminiKey, s.geminiModel);
                setTest({ busy: false, msg: "Key works.", ok: true });
              } catch (e) {
                setTest({ busy: false, msg: (e as Error).message, ok: false });
              }
            }}
          >
            Test
          </button>
          <button className="btn ghost" onClick={() => { setRemovedKey(s.geminiKey); patch({ geminiKey: "" }); }}>Remove</button>
        </Opt>
      ) : (
        <div className="card" style={{ marginBottom: 8 }}>
          <KeySetup />
          {removedKey && (
            <div className="row" style={{ marginTop: 8 }}>
              <span className="faint">Key removed.</span>
              <button className="btn sm" onClick={() => { patch({ geminiKey: removedKey }); setRemovedKey(""); }}>Undo</button>
            </div>
          )}
        </div>
      )}
      {test.msg && <div style={{ color: test.ok ? "var(--ok)" : test.ok === false ? "var(--bad)" : "var(--dim)", fontSize: 12 }}>{test.msg}</div>}
      <Opt title="Model" desc="gemini-flash-latest always points to Google's current fast model on the free tier.">
        <input className="field" list="models" aria-label="Model" style={{ width: 220 }} value={s.geminiModel} onChange={(e) => patch({ geminiModel: e.target.value.trim() })} />
        <datalist id="models">{MODELS.map((m) => <option key={m} value={m} />)}</datalist>
      </Opt>
      <Opt title="Translate into" desc="Default target language. Change it any time in the Translate bar.">
        <DropSelect style={{ width: 220 }} value={s.translateTarget} onChange={(v) => patch({ translateTarget: v })}>
          {LANGUAGES.map((l) => <option key={l}>{l}</option>)}
        </DropSelect>
      </Opt>
      <h2>Quick math & currency</h2>
      <p className="lead">
        In Ask, end a sum with <b>=</b> to see the answer as you type (<b>1250*12/7=</b>). For money, type <b>100usd to idr =</b>. Rates come from open.er-api.com (free) and refresh every 6 hours. No key needed.
      </p>
    </>
  );
}

// Google secret iCal links and iPhone (iCloud) public calendar links.
const GOOGLE_ICAL = /^(https|webcal):\/\/calendar\.google\.com\/calendar\/ical\//i;
const ICLOUD_ICAL = /^(https|webcal):\/\/p\d+-(caldav|calendars)\.icloud\.com\//i;
const calKind = (u: string) => (ICLOUD_ICAL.test(u) ? "iPhone (iCloud)" : GOOGLE_ICAL.test(u) ? "Google" : "Calendar");
// Never show the account id or the secret part of a calendar link.
const maskCal = (u: string) => u
  .replace(/[?#].*$/, "")
  .replace(/(\/ical\/)[^/]+(\/private-)[^/]+/i, "$1•••$2•••")
  .replace(/(\/published\/)[^/]+\/.+$/i, "$1•••")
  .replace(/private-[^/]+/gi, "private-•••");

function Calendar() {
  const [s] = useSettings();
  const [url, setUrl] = useState("");
  const [msg, setMsg] = useState<{ text: string; ok: boolean } | null>(null);
  const [removed, setRemoved] = useState<{ url: string; index: number }[]>([]);
  const [busy, setBusy] = useState(false);
  const [touched, setTouched] = useState(false);
  const urlsRef = useRef(s.icalUrls);
  urlsRef.current = s.icalUrls;
  const valid = GOOGLE_ICAL.test(url.trim()) || ICLOUD_ICAL.test(url.trim());
  const clearCache = () => { try { localStorage.removeItem("c:cal"); } catch { /* ignore */ } };
  const add = async () => {
    if (busy || !valid) return;
    const u = url.trim().replace(/^webcal:\/\//i, "https://");
    if (urlsRef.current.includes(u)) {
      setMsg({ text: "That calendar is already connected.", ok: false });
      return;
    }
    setBusy(true);
    setMsg({ text: "Checking…", ok: true });
    try {
      const from = new Date();
      const to = new Date();
      to.setDate(to.getDate() + 30);
      const r = await loadCalendars([u], from, to);
      if (r.errors.length) setMsg({ text: r.errors[0], ok: false });
      else {
        await settingsListOp("icalUrls", "add", u);
        clearCache();
        setUrl("");
        setTouched(false);
        setMsg({ text: `Connected. ${r.events.length} event${r.events.length === 1 ? "" : "s"} in the next 30 days.`, ok: true });
      }
    } catch {
      setMsg({ text: "That calendar could not be saved. Try again.", ok: false });
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      <h1>Calendar</h1>
      <p className="lead">Show your Google or iPhone calendar in Calendar, To-do and the This Week widget. Read-only: Paranoia never changes your calendar and needs no sign-in.</p>
      <h2>iPhone calendar (iCloud)</h2>
      <ol className="steps">
        <li>On your iPhone, open the <b>Calendar</b> app and tap <b>Calendars</b> at the bottom.</li>
        <li>Tap the <b>(i)</b> next to the calendar you want.</li>
        <li>Turn on <b>Public Calendar</b>, tap <b>Share Link…</b> and copy it (it starts with <b>webcal://p…icloud.com</b>).</li>
        <li>Send it to this PC (for example in a note or a message to yourself) and paste it below. Anyone with the link can read that calendar, so keep it private. Repeat for each calendar.</li>
      </ol>
      <p className="faint" style={{ fontSize: 12, margin: "6px 0 0" }}>
        If your iPhone calendar is really a Google account (Settings &gt; Calendar &gt; Accounts shows Gmail), use the Google link instead.
      </p>
      <h2>Google Calendar</h2>
      <ol className="steps">
        <li>Open <b>calendar.google.com</b> on a computer.</li>
        <li>Next to your calendar on the left, click <b>⋮ &gt; Settings and sharing</b>.</li>
        <li>Scroll to <b>Integrate calendar</b> and copy <b>Secret address in iCal format</b>.</li>
        <li>Paste it below. Keep it private: anyone with the link can read the calendar.</li>
      </ol>
      <div className="row" style={{ marginTop: 12 }}>
        <input className="field grow" aria-label="Calendar link" aria-invalid={touched && !!url && !valid} aria-describedby="cal-link-msg" disabled={busy} placeholder="webcal://p…-caldav.icloud.com/published/2/…  or  https://calendar.google.com/calendar/ical/…" value={url} onChange={(e) => setUrl(e.target.value)} onBlur={() => setTouched(true)} onKeyDown={(e) => { if (e.key === "Enter") { setTouched(true); void add(); } }} />
        <button className="btn primary" disabled={!valid || busy} onClick={add}>{busy ? "Checking…" : "Connect"}</button>
      </div>
      <div id="cal-link-msg">
        {touched && url && !valid && <div className="error" role="alert" style={{ marginTop: 6 }}>That doesn't look like an iCloud calendar link or a Google Calendar iCal address.</div>}
        {msg && <div className={msg.ok ? undefined : "error"} role={msg.ok ? "status" : "alert"} style={{ marginTop: 6, fontSize: 12, color: msg.ok ? "var(--ok)" : "var(--bad)" }}>{msg.text}</div>}
      </div>
      <h2>Connected calendars</h2>
      <div className="list">
        {s.icalUrls.length === 0 && <div className="empty">None yet.</div>}
        {removed.length > 0 && (
          <div className="item">
            <span className="grow faint">Calendar removed.</span>
            <button className="btn sm" onClick={() => {
              const last = removed[removed.length - 1];
              setRemoved(removed.slice(0, -1));
              if (!urlsRef.current.includes(last.url))
                void settingsListOp("icalUrls", "add", last.url, { index: last.index }).catch(() => {});
              clearCache();
            }}>Undo</button>
          </div>
        )}
        {s.icalUrls.map((u, i) => (
          <div key={u} className="item">
            <Icon name="today" size={15} />
            <span className="grow ellipsis faint">{calKind(u)} {i + 1} · {maskCal(u)}</span>
            <button className="btn sm ghost" aria-label={`Remove ${calKind(u)} calendar ${i + 1}`} onClick={() => { setRemoved((l) => [...l, { url: u, index: i }]); void settingsListOp("icalUrls", "remove", u).catch(() => {}); clearCache(); }}>Remove</button>
          </div>
        ))}
      </div>
    </>
  );
}
function Prayer() {
  const [s, patch] = useSettings();
  const [q, setQ] = useState("");
  const [res, setRes] = useState<Place[]>([]);
  const [err, setErr] = useState("");
  const [day, setDay] = useState<PrayerDay | null>(null);
  const [locBusy, setLocBusy] = useState(false);

  const searchSeq = useRef(0);
  useEffect(() => {
    const my = ++searchSeq.current;
    if (q.trim().length < 2) { setRes([]); return; }
    const t = setTimeout(() => {
      searchPlaces(q)
        .then((r) => { if (searchSeq.current === my) { setRes(r); setErr(""); } })
        .catch(() => { if (searchSeq.current === my) { setRes([]); setErr("City search failed. Check your connection and try again."); } });
    }, 300);
    return () => clearTimeout(t);
  }, [q]);

  // Primitive deps only: sanitizeSettings returns a fresh place object every
  // render, so [s.place] re-ran this effect -> setDay -> render -> loop,
  // freezing the section. Same pattern as Services/Widgets.
  const placeKey = s.place ? `${s.place.lat},${s.place.lon},${s.place.country},${s.place.tz ?? ""}` : "";
  useEffect(() => {
    let p = s.place;
    if (s.useMyLocation) {
      try { p = JSON.parse(localStorage.getItem("c:myloc") ?? "null")?.v ?? null; } catch { p = null; }
    }
    if (!p || typeof p.lat !== "number" || typeof p.lon !== "number") { setDay(null); return; }
    let live = true;
    setErr("");
    prayerToday(p, s.prayerMethod, s.prayerSchool)
      .then((d) => { if (live) { setDay(d); setErr(""); } })
      .catch((e) => { if (live) { setDay(null); setErr(String(e.message ?? e)); } });
    return () => { live = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [placeKey, s.useMyLocation, s.prayerMethod, s.prayerSchool]);

  const useMine = async (on: boolean) => {
    if (!on) return patch({ useMyLocation: false });
    setLocBusy(true);
    setErr("");
    try {
      const p = await myLocation();
      localStorage.setItem("c:myloc", JSON.stringify({ t: Date.now(), v: p }));
      patch({ useMyLocation: true });
    } catch (e) {
      setErr(String(e));
    } finally {
      setLocBusy(false);
    }
  };
  const auto = s.place && !s.useMyLocation ? methodFor(s.place.country) : null;
  const autoName = auto !== null ? METHODS.find((m) => m[0] === auto)?.[1] : "nearest authority (chosen by Aladhan)";

  return (
    <>
      <h1>Location & prayer</h1>
      <p className="lead">Used by Weather and Next Prayer. Times come from the free Aladhan API; weather from Open-Meteo.</p>
      <Opt title="Use my location" desc="Uses Windows Location services. Your coordinates (rounded to about 1 km) go to Open-Meteo and Aladhan for weather and prayer times.">
        {locBusy && <span className="faint">Locating…</span>}
        <Toggle on={s.useMyLocation} onChange={useMine} />
      </Opt>
      <Reveal open={!s.useMyLocation}>
        <div style={{ padding: "12px 0" }}>
          <div style={{ marginBottom: 6 }}>City {s.place && <span className="faint">· {s.place.name}</span>}</div>
          <input className="field" aria-label="Search a city" placeholder="Search a city…" value={q} onChange={(e) => setQ(e.target.value)} />
          {res.length > 0 && (
            <div className="results">
              {res.map((p) => (
                <button key={`${p.lat},${p.lon}`} onClick={() => (patch({ place: p }), setQ(""), setRes([]))}>
                  {p.name} <span className="faint">{p.lat.toFixed(2)}, {p.lon.toFixed(2)}</span>
                </button>
              ))}
            </div>
          )}
        </div>
      </Reveal>
      {err && <div className="error">{err}</div>}
      <Opt title="Calculation method" desc={`Automatic picks the official method for the country: ${autoName}.`}>
        <DropSelect
          style={{ width: 280 }}
          value={String(s.prayerMethod)}
          onChange={(v) => patch({ prayerMethod: v === "auto" ? "auto" : +v })}
        >
          <option value="auto">Automatic (by country)</option>
          {METHODS.map(([id, name]) => <option key={id} value={id}>{name}</option>)}
        </DropSelect>
      </Opt>
      <Opt title="Asr" desc="Standard (Shafi'i, Maliki, Hanbali) or Hanafi.">
        <DropSelect style={{ width: 160 }} value={s.prayerSchool} onChange={(v) => patch({ prayerSchool: +v as 0 | 1 })}>
          <option value={0}>Standard</option>
          <option value={1}>Hanafi</option>
        </DropSelect>
      </Opt>
      {day && (
        <>
          <h2>Today {day.method && <span className="faint">· {day.method}</span>}</h2>
          <div className="wgrid" style={{ gridTemplateColumns: "repeat(6, 1fr)" }}>
            {day.times.map((t) => (
              <div key={t.name} className="card" style={{ padding: 10, textAlign: "center" }}>
                <div className="faint" style={{ fontSize: 11 }}>{t.name}</div>
                <div className="tnum" style={{ fontWeight: 600 }}>{fmtTime(t.at, s.use24h, day.tz, day.off)}</div>
              </div>
            ))}
          </div>
        </>
      )}
    </>
  );
}

function Tools() {
  const [s, patch] = useSettings();
  const { keys } = useHotkeys();
  const [langs, setLangs] = useState<[string, string][]>([]);
  const [cleared, setCleared] = useState(false);
  const [clearErr, setClearErr] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);
  useEffect(() => {
    invoke<[string, string][]>("ocr_languages").then(setLangs).catch(() => setLangs([]));
  }, []);
  return (
    <>
      <h1>Clipboard & OCR</h1>
      <h2>Clipboard history</h2>
      <p className="lead">Text and images you copy are kept on this PC only, up to the newest 500 unpinned (kept 30 days) and 500 pinned items. Pinned items survive Clear. Open it with <kbd>{keys.clipboard || "Tray > Clipboard"}</kbd>. Copies marked private by password managers are never recorded. OCR text is never recorded here either; the last OCR result stays in Tools until you Clear it.</p>
      <Opt title="Keep clipboard history" desc="Off stops recording new copies. What is already saved stays until you clear it.">
        <Toggle on={s.clipboardHistory} onChange={(v) => patch({ clipboardHistory: v })} />
      </Opt>
      <Opt title="Clear clipboard history after PC restart" desc="On by default. After Windows restarts, unpinned copies are cleared. Pinned items stay.">
        <Toggle on={s.clipboardClearOnRestart} onChange={(v) => patch({ clipboardClearOnRestart: v })} />
      </Opt>
      <div className="row">
        <button
          className="btn"
          onClick={() => {
            if (!confirmClear) { setConfirmClear(true); setCleared(false); return; }
            setConfirmClear(false);
            void invoke("clip_clear").then(() => { setCleared(true); setClearErr(false); }).catch(() => setClearErr(true));
          }}
        >
          <Icon name="trash" size={13} /> {cleared ? "Cleared" : clearErr ? "Clear failed, try again" : confirmClear ? "Click again to clear (pinned stay)" : "Clear history (keep pinned)"}
        </button>
        {confirmClear && <button className="btn ghost" onClick={() => setConfirmClear(false)}>Cancel</button>}
      </div>
      <h2>Quick Snippets</h2>
      <p className="lead">Saved text you paste from the Clipboard tab in one click, into the app you were using. Tokens: <kbd>{"{date}"}</kbd> <kbd>{"{time}"}</kbd> <kbd>{"{datetime}"}</kbd> <kbd>{"{clipboard}"}</kbd>. Up to 20, kept on this PC only.</p>
      {s.snippets.map((sn) => (
        <div key={sn.id} className="row" style={{ alignItems: "flex-start", gap: 8 }}>
          <input className="field" style={{ width: 140 }} aria-label="Snippet name" placeholder="Name" maxLength={40} value={sn.label}
            onChange={(e) => patch({ snippets: s.snippets.map((x) => x.id === sn.id ? { ...x, label: e.target.value } : x) })} />
          <textarea className="field grow" aria-label="Snippet text" placeholder="Text to paste, tokens welcome" rows={2} maxLength={2000} value={sn.text}
            onChange={(e) => patch({ snippets: s.snippets.map((x) => x.id === sn.id ? { ...x, text: e.target.value } : x) })} />
          <button className="icon-btn" aria-label={`Delete snippet ${sn.label}`} title="Delete snippet"
            onClick={() => patch({ snippets: s.snippets.filter((x) => x.id !== sn.id) })}>
            <Icon name="trash" size={13} />
          </button>
        </div>
      ))}
      {s.snippets.length < 20 && (
        <div className="row">
          <button className="btn" onClick={() => patch({ snippets: [...s.snippets, { id: uid(), label: "", text: "" }] })}>
            Add snippet
          </button>
        </div>
      )}
      <h2>Smart OCR</h2>
      <p className="lead">Offline text recognition by Windows. Press <kbd>{keys.ocr || "Tray > Smart OCR"}</kbd>, drag a box, and the text is copied.</p>
      <Opt title="OCR language" desc="Add more in Windows Settings > Time & language > Language (install the language pack with OCR).">
        <DropSelect style={{ width: 240 }} value={s.ocrLang} onChange={(v) => patch({ ocrLang: v })}>
          <option value="auto">Automatic (my Windows languages)</option>
          {langs.map(([tag, name]) => <option key={tag} value={tag}>{name}</option>)}
        </DropSelect>
      </Opt>
    </>
  );
}

const SHORTCUT_DEFAULTS: Record<string, string> = {
  ask: "Ctrl+Alt+Space",
  ocr: "Ctrl+Alt+O",
  clipboard: "Ctrl+Alt+V",
  panel: "Ctrl+Alt+D",
  hide: "Ctrl+Alt+H",
  mic: "Ctrl+Alt+M",
  mute: "Ctrl+Alt+Shift+M",
  shelf: "Ctrl+Alt+S",
  calendar: "Ctrl+Alt+C",
  tasks: "Ctrl+Alt+T",
  export: "Ctrl+Alt+P",
  command: "Ctrl+Alt+K",
  snip: "Ctrl+Alt+Shift+S",
  guard: "Ctrl+Alt+Shift+G",
};

const SHORTCUT_GROUPS: [string, [string, string][]][] = [
  ["General", [
    ["ask", "Ask Paranoia (open / close)"],
    ["command", "Command Bar"],
    ["ocr", "Smart OCR"],
    ["snip", "Snip & Redact"],
    ["panel", "Open the notch panel"],
    ["hide", "Hide or show the notch"],
    ["export", "Export screenshot PNG"],
    ["guard", "ShellGuard test: hide / restore taskbar"],
  ]],
  ["Sections", [
    ["clipboard", "Clipboard history"],
    ["shelf", "Open the Shelf"],
    ["calendar", "Open Calendar"],
    ["tasks", "Open To-do"],
  ]],
  ["Media", [
    ["mic", "Mute or unmute the microphone"],
    ["mute", "Mute or unmute the output"],
  ]],
];
const SHORTCUT_ACTIONS: [string, string][] = SHORTCUT_GROUPS.flatMap(([, rows]) => rows);

function Shortcuts() {
  const [s, patch] = useSettings();
  const { keys, defaults, refresh } = useHotkeys();
  const [capturing, setCapturing] = useState<string | null>(null);
  const [dupMsg, setDupMsg] = useState("");
  const [applying, setApplying] = useState(false);
  const applyingRef = useRef(false);
  const setBusy = (v: boolean) => { applyingRef.current = v; setApplying(v); };

  useEffect(() => {
    if (!capturing) return;
    const action = capturing;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setCapturing(null);
        return;
      }
      if (e.key === "Control" || e.key === "Alt" || e.key === "Shift" || e.key === "Meta") return;
      // Physical key (e.code), not e.key: Shift+1 reports "!" and AZERTY
      // layouts report different letters, neither of which the Rust parser
      // could register. e.code names match the parser exactly.
      const code = e.code;
      const isFKey = /^F([1-9]|1[0-2])$/.test(code);
      const supported =
        isFKey ||
        /^(Key[A-Z]|Digit[0-9]|Space|Enter|Tab|Backspace|Delete|Insert|Home|End|PageUp|PageDown|ArrowUp|ArrowDown|ArrowLeft|ArrowRight|Minus|Equal|Comma|Period|Slash|Backslash|Semicolon|Quote|BracketLeft|BracketRight|Backquote)$/.test(code);
      if (!supported) return;
      // Shift alone is just typing a capital; require Ctrl, Alt or Win.
      if (!e.ctrlKey && !e.altKey && !e.metaKey && !isFKey) return;
      const key = code.replace(/^Key/, "").replace(/^Digit/, "");
      const parts: string[] = [];
      if (e.ctrlKey) parts.push("Ctrl");
      if (e.altKey) parts.push("Alt");
      if (e.shiftKey) parts.push("Shift");
      if (e.metaKey) parts.push("Win");
      parts.push(key);
      const combo = parts.join("+");
      const norm = (v: string) => v.replace(/Super/i, "Win").toLowerCase();
      if (["Ctrl+N", "Ctrl+Z", "Ctrl+Y", "Ctrl+Shift+Z", "Ctrl+Shift+Y", "Ctrl+Tab", "Ctrl+R", "F5"].includes(combo)) {
        setDupMsg(`${combo} is used inside Paranoia. Pick a different combination.`);
        setCapturing(null);
        return;
      }
      const clash = SHORTCUT_ACTIONS.find(
        // Developer-only actions are not registered while Developer
        // mode is off, so they cannot clash.
        ([a]) => a !== action && (s.developerMode || (a !== "guard" && a !== "export"))
          && norm(s.shortcuts[a] ?? SHORTCUT_DEFAULTS[a]) === norm(combo),
      );
      if (clash) {
        setDupMsg(`${combo} is already used for "${clash[1]}". Pick a different combination.`);
        setCapturing(null);
        return;
      }
      if (applyingRef.current) return;
      setDupMsg("");
      const prev = { ...SHORTCUT_DEFAULTS, ...s.shortcuts };
      const shortcuts = { ...prev, [action]: combo };
      setCapturing(null);
      setBusy(true);
      // Register first, save only what Windows actually accepted: saving
      // first left a combo in settings that another app owns, so every
      // restart silently fell back to a different key.
      void invoke<[string, string][]>("set_shortcuts", { shortcuts, developerMode: s.developerMode })
        .then((active) => {
          const got = active.find(([a]) => a === action)?.[1] ?? "";
          if (norm(got) === norm(combo)) {
            patch({ shortcuts });
            refresh(active);
          } else {
            setDupMsg(`${combo} could not be registered (another app probably owns it), so nothing was saved. Pick a different combination.`);
            void invoke<[string, string][]>("set_shortcuts", { shortcuts: prev, developerMode: s.developerMode }).then(refresh).catch(() => {});
          }
        })
        .catch(() => setDupMsg("Could not register that shortcut. Nothing was saved. Try a different combination."))
        .finally(() => setBusy(false));
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
    // s.shortcuts is read as it was when capture started; patch/refresh are stable enough.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [capturing, patch]);

  const [prevShortcuts, setPrevShortcuts] = useState<Record<string, string> | null>(null);
  const applyShortcuts = (shortcuts: Record<string, string>, undo: Record<string, string> | null) => {
    if (applyingRef.current) return;
    setBusy(true);
    const prev = { ...SHORTCUT_DEFAULTS, ...s.shortcuts };
    const norm = (v: string) => v.replace(/Super/i, "Win").toLowerCase();
    void invoke<[string, string][]>("set_shortcuts", { shortcuts, developerMode: s.developerMode })
      .then((active) => {
        // Verify every combo actually registered (reset included): a
        // fallback means another app owns one, so save nothing and roll back.
        // Export only registers in Developer mode; off, its empty
        // active entry is expected, not a failed registration.
        const ok = SHORTCUT_ACTIONS.every(([a]) => ((a === "export" || a === "guard") && !s.developerMode) || norm(active.find(([x]) => x === a)?.[1] ?? "") === norm(shortcuts[a] ?? ""));
        if (!ok) {
          setDupMsg("Some shortcuts could not be registered (another app probably owns one), so nothing was saved.");
          return invoke<[string, string][]>("set_shortcuts", { shortcuts: prev, developerMode: s.developerMode }).then(refresh).catch(() => {});
        }
        patch({ shortcuts });
        refresh(active);
        setPrevShortcuts(undo);
      })
      .catch(() => setDupMsg("Could not register those shortcuts. Nothing was saved."))
      .finally(() => setBusy(false));
  };
  const reset = () => {
    setCapturing(null);
    setDupMsg("");
    applyShortcuts({ ...SHORTCUT_DEFAULTS }, { ...SHORTCUT_DEFAULTS, ...s.shortcuts });
  };

  const peekName = s.peekKey === "off" ? "Off (General)" : `Hold ${s.peekKey[0].toUpperCase() + s.peekKey.slice(1)} over the notch`;
  const rows: [string, string][] = [
    ["Ctrl + Tab / Ctrl + Shift + Tab (in Ask)", "Switch between Ask and Translate"],
    ["Enter / Shift + Enter", "Send or translate / new line"],
    ["Ctrl + N (in Ask)", "New chat"],
    ["Ctrl + Z / Ctrl + Shift + Z", "Undo / redo in Translate"],
    ["Esc", "Close the panel, Ask, Translate or OCR"],
    [peekName, "See and click behind it (key can be changed in General)"],
  ];
  const normCombo = (v: string) => v.replace(/Super/i, "Win").toLowerCase();
  const moved = Object.keys(defaults).filter(
    (a) => (s.developerMode || (a !== "export" && a !== "guard")) && normCombo(keys[a] ?? "") !== normCombo(s.shortcuts[a] ?? defaults[a]),
  );
  return (
    <>
      <h1>Shortcuts</h1>
      <p className="lead">Click Edit, then press the new key combination. It needs Ctrl, Alt or Win (Shift can join them), except F-keys, which can be used alone. Esc cancels.</p>
      {moved.length > 0 && (
        <div className="card" style={{ marginBottom: 14, borderColor: "rgba(255,194,97,.4)" }}>
          <div style={{ color: "var(--warn)", fontWeight: 600, marginBottom: 4 }}>Some shortcuts could not be registered</div>
          <div className="faint" style={{ fontSize: 12, lineHeight: 1.5 }}>
            {moved.map((a) => `${s.shortcuts[a] ?? defaults[a]} → ${keys[a] || "none free"}`).join(" · ")}. Another app probably owns that combination, so Paranoia fell back to a free one. Pick a different combination, or close the other app's shortcut and restart Paranoia. Tray menu labels refresh after a restart.
          </div>
        </div>
      )}
      {SHORTCUT_GROUPS.map(([group, rows]) => (
        <div key={group}>
          <h2>{group}</h2>
          <div className="list">
            {rows.filter(([action]) => s.developerMode || (action !== "export" && action !== "guard")).map(([action, label]) => (
              <div key={action} className="item">
                <span className="grow">{label}</span>
                <kbd>{capturing === action ? "Press keys…" : s.shortcuts[action] ?? SHORTCUT_DEFAULTS[action]}</kbd>
                <button className="btn sm ghost" disabled={applying} onClick={() => setCapturing(capturing === action ? null : action)}>
                  {capturing === action ? "Cancel" : "Edit"}
                </button>
              </div>
            ))}
          </div>
        </div>
      ))}
      {capturing && (
        <div className="faint" style={{ fontSize: 12, marginTop: 8 }}>
          Listening… press a combination with Ctrl, Alt or Win (F1–F12 can be used alone), or Esc to cancel.
        </div>
      )}
      {dupMsg && <div className="error" style={{ marginTop: 8 }}>{dupMsg}</div>}
      <div className="row" style={{ marginTop: 14 }}>
        <button className="btn" disabled={applying} onClick={reset}>
          Reset to defaults
        </button>
        <span className="faint">Defaults use Ctrl+Alt plus a letter (Space for Ask, Shift+M for output mute).</span>
        {prevShortcuts && (
          <button className="btn" disabled={applying} onClick={() => applyShortcuts(prevShortcuts, null)}>Undo reset</button>
        )}
      </div>
      <h2>Fixed shortcuts</h2>
      <div className="list">
        {rows.map(([key, v]) => (
          <div key={v} className="item">
            <span className="grow">{v}</span>
            <kbd>{key}</kbd>
          </div>
        ))}
      </div>
    </>
  );
}


export function Settings() {
  const [sec, setSec] = useState(() => (location.hash.slice(1) && SECTIONS.some((x) => x.id === location.hash.slice(1)) ? location.hash.slice(1) : "general"));
  const [query, setQuery] = useState("");
  const [laterVersion, setLaterVersion] = useKv<string>("updateLaterVersion", "");
  const [bannerState, setBannerState] = useState<string | null>(null);
  const [portable, setPortable] = useState(false);
  useEffect(() => { void isPortableBuild().then(setPortable); }, []);
  const showUpdateBanner = !!laterVersion && isNewer(laterVersion, CURRENT_VERSION);
  const bannerPresence = usePresence(showUpdateBanner ? laterVersion : null);
  useEvent<string>("settings-section", (x) => SECTIONS.some((s) => s.id === x) && setSec(x));
  useEffect(() => {
    if (sec === "welcome") void kvSet("onboarded", true);
  }, [sec]);
  // No native title bar: Esc closes, like the integrated close button.
  // Skip when typing so Esc still clears/blurs fields first.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const t = e.target as HTMLElement | null;
      if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT" || t.isContentEditable)) return;
      void getCurrentWindow().close();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  const q = query.trim().toLowerCase();
  // Search matches individual settings (keywords), not just section names.
  const shown = SECTIONS.filter((x) => !q || x.name.toLowerCase().includes(q) || x.kw.includes(q));
  const kwHit = (x: (typeof SECTIONS)[number]) =>
    q && !x.name.toLowerCase().includes(q) ? x.kw.split(" ").filter((w) => w.includes(q)).slice(0, 3).join(" ") : "";
  return (
    <div className="settings">
      <header className="set-titlebar" data-tauri-drag-region>
        <button
          className="set-close"
          onClick={() => void getCurrentWindow().close()}
          aria-label="Close settings"
          title="Close"
        >
          <Icon name="x" size={13} />
        </button>
      </header>
      <nav className="side">
        <div className="brand">
          <img src={iconUrl} alt="" />
          <div>
            <div>Paranoia</div>
            <div className="brand-sub">Version {CURRENT_VERSION}</div>
          </div>
        </div>
        <label className="side-search">
          <Icon name="search" size={13} />
          <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search" aria-label="Search settings" />
          {query && (
            <button className="side-search-clear" onClick={() => setQuery("")} aria-label="Clear search">
              <Icon name="x" size={11} />
            </button>
          )}
        </label>
        {bannerPresence.value && (
          <div className={`update-banner m-exit${bannerPresence.closing ? " is-closing" : ""}`}>
            <button
              className="update-banner-main"
              disabled={bannerState !== null && bannerState !== "failed"}
              onClick={() => {
                setBannerState("Downloading…");
                installAnyUpdate((pct) => setBannerState(pct === null ? "Downloading…" : `Downloading ${pct}%`))
                  .catch(() => setBannerState("failed"));
              }}
            >
              <strong>A newer update available!</strong>
              <span>Version {bannerPresence.value}</span>
              <span>{bannerState === "failed" ? "Update failed. Click to retry." : bannerState ?? (portable ? "Click to update this portable folder and restart." : "Click to install and restart.")}</span>
            </button>
            <button className="update-banner-x" aria-label="Dismiss update banner" title="Dismiss" onClick={() => setLaterVersion("")}>
              <Icon name="x" size={12} />
            </button>
          </div>
        )}
        {shown.map((x) => (
          <button key={x.id} className={`nav ${sec === x.id ? "on" : ""}`} aria-current={sec === x.id ? "page" : undefined} onClick={() => setSec(x.id)}>
            <span className="nav-ico">
              <Icon name={x.icon} size={17} />
            </span>
            {x.name}
            {kwHit(x) && <span className="faint" style={{ marginLeft: "auto", fontSize: 11 }}>{kwHit(x)}</span>}
          </button>
        ))}
        {shown.length === 0 && <div className="side-empty w-val">No results</div>}
      </nav>
      <main className="content">
        <div className="content-page" key={sec}>
        {sec === "welcome" && <Welcome go={setSec} />}
        {sec === "general" && <General />}
        {sec === "widgets" && <Widgets />}
        {sec === "media" && <MediaPlayer />}
        {sec === "appearance" && <Appearance />}
        {sec === "sections" && <Sections />}
        {sec === "ask" && <AskSection />}
        {sec === "calendar" && <Calendar />}
        {sec === "prayer" && <Prayer />}
        {sec === "tools" && <Tools />}
        {sec === "shortcuts" && <Shortcuts />}
        {sec === "dock" && <DockSection />}
        {sec === "about" && <About />}
        </div>
      </main>
    </div>
  );
}
