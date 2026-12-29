const remote = {
  settings: "The desktop app can’t change protected settings on a remote host.",
  memory: "The desktop app can read and search notes on a remote host, but it can’t edit them.",
  schedule: "The desktop app can’t cancel schedules on a remote host.",
  watches: "The desktop app can’t change watches or cancel schedules on a remote host.",
  proposal: "The desktop app can’t change preferences on a remote host.",
  machine: "The desktop app can’t change older computer links on a remote host.",
  unlink: "The desktop app can’t remove another computer from a remote host.",
} as const;

export function desktopActionLimits(routeHostId: string, desktop = typeof window !== "undefined" && !!window.apexDeck) {
  return desktop && routeHostId !== "local" ? remote : undefined;
}
