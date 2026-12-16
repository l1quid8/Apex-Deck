// Runs the Unified Computer Use typing-bench tests inside the normal suite. They
// need no browser, no app and no Accessibility permission: the scoring tests are
// pure, and the fixture-server tests play the page's part over a loopback port.
// The bench lives next to its fixture under computer-helper/bench/typing, so it
// is pulled in here rather than duplicated.

import "../computer-helper/bench/typing/bench.test.mjs";
