// The number on the app's icon: how many things need the person or have failed.
// macOS and Linux draw it from a count. Windows has no count, only a small
// picture laid over a window's taskbar button, so Deck brings its own.

/** 32x32 PNGs in base64: 1 to 9, then 9+. */
export const BADGE_PICTURES = [
  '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',
];

/**
 * `windows` holds the Deck entries whose `badge` counts add up to the total.
 * `popouts` holds other Deck windows, which show the total and add nothing:
 * Windows groups them all under one taskbar icon.
 */
export function createBadge({ app, nativeImage, windows, popouts, platform = process.platform }) {
  const total = () => [...windows.values()].reduce((sum, entry) => sum + entry.badge, 0);

  /** Put `count` on one window's taskbar button (Windows). */
  function overlay(win, count) {
    try {
      if (win.isDestroyed()) return;
      let picture = null;
      if (count > 0) {
        try {
          const image = nativeImage.createFromDataURL(`data:image/png;base64,${BADGE_PICTURES[Math.min(Math.ceil(count), 10) - 1]}`);
          if (!image.isEmpty()) picture = image;
        } catch (error) {
          // No picture: clear the old badge rather than leave a wrong number up.
          console.warn(`Could not draw the taskbar badge: ${error.message}`);
        }
      }
      win.setOverlayIcon(picture, picture ? `${count} ${count === 1 ? 'item needs' : 'items need'} attention` : '');
    } catch (error) {
      console.warn(`Could not set the taskbar badge: ${error.message}`);
    }
  }

  /** Show the current total everywhere. */
  function update() {
    const count = total();
    if (platform !== 'win32') {
      app.setBadgeCount(count);
      return;
    }
    for (const { win } of [...windows.values(), ...popouts()]) overlay(win, count);
  }

  /** A new window shows the total at once, and again when its page has loaded. */
  function attach(win) {
    if (platform !== 'win32') return;
    const show = () => overlay(win, total());
    win.webContents.on('did-finish-load', show);
    show();
  }

  return { update, attach };
}
