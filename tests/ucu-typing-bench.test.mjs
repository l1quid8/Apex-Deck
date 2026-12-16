// Runs the Unified Computer Use typing-bench scoring tests inside the normal
// suite. They are pure: no browser, no Accessibility permission, no network.
// The bench lives next to its fixture under computer-helper/bench/typing, so it
// is pulled in here rather than duplicated.

import "../computer-helper/bench/typing/bench.test.mjs";
