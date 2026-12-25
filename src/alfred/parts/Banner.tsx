// One line at the top when something affects the whole page.
import { useEffect, useState, useSyncExternalStore } from "react";
import { Clock, Laptop, RefreshCw } from "../../phone/icons";
import { MAC_NAME, change, onRecord, record } from "../host.ts";
import { offline, say, useSettings } from "../useAlfred.tsx";
import "./Banner.css";

function Offline() {
  const [tries, setTries] = useState(0), [busy, setBusy] = useState(false);
  useEffect(() => {
    if (!busy) return;
    const wait = setTimeout(() => { setBusy(false); setTries((n) => n + 1); }, 1200);
    return () => clearTimeout(wait);
  }, [busy]);
  return <div className="al-banner" role="status">
    <div className="al-banner-words"><Laptop size={16} /><span>{!busy && tries > 0 ? `${MAC_NAME} is still offline. Changes need it back online.` : `${MAC_NAME} is offline. You can look, but changes need it back online.`}</span></div>
    {/* Not the kit's Button: this one has to work while offline. */}
    <button type="button" className="al-button al-banner-button" aria-busy={busy} onClick={() => setBusy(true)}><RefreshCw size={14} />Try again</button>
  </div>;
}

function Paused() {
  const { name } = useSettings();
  const resume = (button: HTMLElement) => {
    // The line goes away, so hand focus to the page's title (the photo on the desktop main page).
    const page = button.closest(".al-screen") ?? button.closest(".al-settings");
    page?.querySelector<HTMLElement>("[data-page-title],.al-photo-button")?.focus({ preventScroll: true });
    change({ paused: false });
    say(`${name} is working again`, { undo: () => { change({ paused: true }); say("Put back"); } });
  };
  return <div className="al-banner" role="status">
    <div className="al-banner-words"><Clock size={16} /><span>{name} is paused.</span></div>
    <button type="button" className="al-button al-banner-button" onClick={(e) => resume(e.currentTarget)}>Resume</button>
  </div>;
}

export default function Banner() {
  // Read from the saved record, so Resume, Undo and pausing elsewhere all show here.
  const paused = useSyncExternalStore(onRecord, () => !!record.paused);
  return offline ? <Offline /> : paused ? <Paused /> : null;
}
