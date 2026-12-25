// One line at the top when something affects the whole page.
import { useState } from "react";
import { Clock, Laptop } from "../../phone/icons";
import { useAlfred } from "../useAlfred.tsx";
import "./Banner.css";

export default function Banner() {
  const { lane, record, name, machineName, offline, run } = useAlfred();
  const [busy, setBusy] = useState(false);
  if (offline) return <div className="al-banner" role="status">
    <div className="al-banner-words"><Laptop size={16} /><span>{machineName} is offline. You can look, but changes need it back online.</span></div>
  </div>;
  // The saved record, so pausing or resuming elsewhere shows here too.
  if (!record.paused) return null;
  const pause = lane.pause;
  const resume = async (button: HTMLElement) => {
    // The line goes away, so hand focus to the page's title (the photo on the desktop main page).
    const page = button.closest(".al-screen") ?? button.closest(".al-settings");
    page?.querySelector<HTMLElement>("[data-page-title],.al-photo-button")?.focus({ preventScroll: true });
    setBusy(true);
    await run(() => pause!(false), `${name} is working again`, () => void run(() => pause!(true), "Put back"));
    setBusy(false);
  };
  return <div className="al-banner" role="status">
    <div className="al-banner-words"><Clock size={16} /><span>{name} is paused.</span></div>
    {pause && <button type="button" className="al-button al-banner-button" disabled={busy} onClick={(e) => void resume(e.currentTarget)}>Resume</button>}
  </div>;
}
