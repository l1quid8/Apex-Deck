//! What a script runs besides its own lines, for `trade_command`: the
//! functions it calls from files beside it, the commands it starts, and code
//! it keeps encoded.
//!
//! A file that only offers a function that trades is not a trade. A script
//! that calls that function is. Installed packages are never read.

use std::collections::BTreeSet;

use crate::trade_command::{code_trades, shell, ReadScript};

/// No more files than this are opened for one command.
const FILES: usize = 40;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Language {
    Python,
    JavaScript,
    Other,
}

impl Language {
    /// From the program that runs it, or else its file name.
    pub(crate) fn of(program: &str, file: &str) -> Self {
        let end = file.rsplit_once('.').map_or("", |(_, end)| end);
        match end {
            "py" | "pyw" => return Self::Python,
            "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" => return Self::JavaScript,
            _ => {}
        }
        match program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.') {
            "python" | "py" => Self::Python,
            "node" | "nodejs" | "deno" | "bun" | "tsx" | "ts-node" => Self::JavaScript,
            _ => Self::Other,
        }
    }
}

/// Whether running this code trades: by itself, through a file beside it,
/// with a command it starts, or in code it decodes first.
pub(crate) fn runs_a_trade(code: &str, file: &str, language: Language, read: ReadScript<'_>, depth: usize) -> bool {
    if code_trades(code) || encoded_trades(code) {
        return true;
    }
    if depth == 0 || code.is_empty() {
        return false;
    }
    if commands(code).iter().any(|command| shell(command, read, depth - 1)) {
        return true;
    }
    let mut files = Files { read, left: FILES, seen: BTreeSet::new() };
    language != Language::Other && files.module(code, file, language, true, depth).runs
}

/// What one file does when it is loaded, and which of its functions trade.
#[derive(Default)]
struct Module {
    runs: bool,
    names: BTreeSet<String>,
}

struct Files<'a> {
    read: ReadScript<'a>,
    left: usize,
    seen: BTreeSet<String>,
}

impl Files<'_> {
    fn open(&mut self, path: &str) -> Option<String> {
        if self.left == 0 || !self.seen.insert(path.to_string()) {
            return None;
        }
        let text = (self.read)(path)?;
        self.left -= 1;
        Some(text)
    }

    fn module(&mut self, code: &str, file: &str, language: Language, started: bool, depth: usize) -> Module {
        let mut module = Module::default();
        for paths in imports(code, file, language) {
            // The first that exists is the one that loads.
            for path in paths {
                if let Some(text) = self.open(&path) {
                    let inner = self.module(&text, &path, Language::of("", &path), false, depth);
                    module.runs |= inner.runs;
                    module.names.extend(inner.names);
                    break;
                }
            }
        }
        let (top, functions) = match language {
            Language::Python => python(code, started),
            _ => javascript(code),
        };
        let read = self.read;
        let trades = |text: &str, names: &BTreeSet<String>| {
            code_trades(text) || encoded_trades(text) || calls_one_of(text, names) || commands(text).iter().any(|command| shell(command, read, depth - 1))
        };
        // One function calls another, but not through many more than this.
        for _ in 0..12 {
            let more: Vec<String> = functions.iter().filter(|(name, body)| !module.names.contains(name) && trades(body, &module.names)).map(|(name, _)| name.clone()).collect();
            if more.is_empty() {
                break;
            }
            module.names.extend(more);
        }
        module.runs |= trades(&top, &module.names);
        module
    }
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn calls_one_of(text: &str, names: &BTreeSet<String>) -> bool {
    !names.is_empty() && text.lines().filter(|line| !line.trim_start().starts_with(['#', '*']) && !line.trim_start().starts_with("//")).any(|line| line.match_indices('(').any(|(at, _)| {
        let front = line[..at].trim_end();
        let start = front.char_indices().rev().take_while(|(_, c)| is_name(*c)).last().map_or(front.len(), |(at, _)| at);
        names.contains(&front[start..])
    }))
}

/// Join a path the way a file system would, without asking one.
fn join(folder: &str, rest: &str) -> String {
    let whole = format!("{folder}/{rest}");
    let rooted = folder.starts_with('/');
    let mut steps: Vec<&str> = Vec::new();
    for step in whole.split(['/', '\\']) {
        match step {
            "" | "." => {}
            ".." if steps.last().is_some_and(|last| *last != "..") => { steps.pop(); }
            step => steps.push(step),
        }
    }
    format!("{}{}", if rooted { "/" } else { "" }, steps.join("/"))
}

/// The files beside this one that it loads: for each, the paths to try.
fn imports(code: &str, file: &str, language: Language) -> Vec<Vec<String>> {
    let folder = file.rsplit_once(['/', '\\']).map_or("", |(folder, _)| folder);
    let mut found = Vec::new();
    if language == Language::Python {
        let mut wanted = |module: &str, names: &str| {
            let dots = module.chars().take_while(|c| *c == '.').count();
            let path = module[dots..].replace('.', "/");
            let mut roots = vec![join(folder, &"../".repeat(dots.saturating_sub(1)))];
            // `python -m bot.main` finds `bot.util` from where it was run.
            if dots == 0 && !folder.is_empty() {
                roots.push(String::new());
            }
            let within = |rest: &str| roots.iter().flat_map(|root| [join(root, &format!("{rest}.py")), join(root, &format!("{rest}/__init__.py"))]).collect::<Vec<_>>();
            if !path.is_empty() {
                found.push(within(&path));
            }
            for name in names.split(',').filter_map(|name| name.split_whitespace().next()).map(|name| name.trim_matches(['(', ')'])).filter(|name| !name.is_empty() && name.chars().all(is_name)) {
                found.push(within(&if path.is_empty() { name.to_string() } else { format!("{path}/{name}") }));
            }
        };
        for line in code.lines().map(str::trim_start) {
            if let Some(rest) = line.strip_prefix("from ") {
                if let Some((module, names)) = rest.split_once(" import ") {
                    wanted(module.trim(), names.split('#').next().unwrap_or_default());
                }
            } else if let Some(rest) = line.strip_prefix("import ") {
                for module in rest.split(['#', ';']).next().unwrap_or_default().split(',').filter_map(|module| module.split_whitespace().next()) {
                    wanted(module, "");
                }
            }
        }
        return found;
    }
    for (at, quote) in code.char_indices().filter(|(_, c)| matches!(c, '"' | '\'' | '`')) {
        let front = code[..at].trim_end();
        let loads = front.ends_with("from") || front.ends_with("import") || front.ends_with("import(") || front.ends_with("require(");
        let Some(name) = code[at + 1..].split(quote).next().filter(|name| loads && name.starts_with('.') && name.len() < 512) else { continue };
        let path = join(folder, name);
        let mut paths = vec![path.clone()];
        // TypeScript names the file it will become: `./x.js` is `x.ts`.
        let stem = path.strip_suffix(".js").unwrap_or(&path);
        paths.extend(["js", "ts", "mjs", "cjs", "tsx", "jsx"].iter().map(|end| format!("{stem}.{end}")));
        paths.extend(["js", "ts"].iter().map(|end| format!("{path}/index.{end}")));
        found.push(paths);
    }
    found
}

/// The lines that run when a Python file is loaded, and its functions. What
/// is under `if __name__ == "__main__"` only runs in the one that was started.
fn python(code: &str, started: bool) -> (String, Vec<(String, String)>) {
    let mut top = String::new();
    let mut functions: Vec<(String, String)> = Vec::new();
    // Functions still being read, with how far each is indented, and whether
    // its `def` line has ended.
    let mut open: Vec<(usize, usize, i32)> = Vec::new();
    let mut skipped: Option<usize> = None;
    for line in code.lines() {
        let text = line.trim_start();
        let indent = line.len() - text.len();
        let balance = |text: &str| text.chars().map(|c| match c { '(' | '[' => 1, ')' | ']' => -1, _ => 0 }).sum::<i32>();
        if !text.is_empty() && !text.starts_with('#') {
            if skipped.is_some_and(|at| indent <= at) {
                skipped = None;
            }
            while open.last().is_some_and(|(_, at, unclosed)| indent <= *at && *unclosed <= 0) {
                open.pop();
            }
        }
        if skipped.is_some() {
            continue;
        }
        if !started && open.is_empty() && text.starts_with("if __name__") {
            skipped = Some(indent);
            continue;
        }
        let heading = text.strip_prefix("async ").unwrap_or(text);
        if let Some(name) = heading.strip_prefix("def ").and_then(|rest| rest.split('(').next()) {
            functions.push((name.trim().to_string(), String::new()));
            open.push((functions.len() - 1, indent, balance(text)));
            continue;
        }
        match open.last_mut() {
            Some((at, _, unclosed)) => {
                if *unclosed > 0 {
                    *unclosed += balance(text);
                }
                functions[*at].1.push_str(line);
                functions[*at].1.push('\n');
            }
            None => {
                top.push_str(line);
                top.push('\n');
            }
        }
    }
    (top, functions)
}

/// The same for JavaScript and TypeScript, by counting braces.
fn javascript(code: &str) -> (String, Vec<(String, String)>) {
    let mut top = String::new();
    let mut functions: Vec<(String, String)> = Vec::new();
    // The function being read, its open braces, and whether it had one.
    let mut open: Option<(usize, i32, bool)> = None;
    let mut inside: Vec<(usize, i32, bool)> = Vec::new();
    for line in code.lines() {
        if let Some(name) = javascript_function(line) {
            inside.extend(open.take());
            functions.push((name, String::new()));
            open = Some((functions.len() - 1, 0, false));
        }
        let change = line.chars().map(|c| match c { '{' => 1, '}' => -1, _ => 0 }).sum::<i32>();
        let Some((at, mut braces, mut began)) = open.take() else {
            top.push_str(line);
            top.push('\n');
            continue;
        };
        // The heading names the function, and a call inside it isn't one of
        // its own, so only what follows the name is kept.
        let name = functions[at].0.clone();
        let body = if functions[at].1.is_empty() { line.split_once(name.as_str()).map_or(line, |(_, rest)| rest) } else { line };
        let body = if functions[at].1.is_empty() { body.trim_start_matches('(') } else { body };
        functions[at].1.push_str(body);
        functions[at].1.push('\n');
        braces += change;
        began |= line.contains('{');
        let ends = braces <= 0 && (began || line.trim_end().ends_with(';') || line.trim_end().ends_with(')'));
        if !ends {
            open = Some((at, braces, began));
            continue;
        }
        // One inside another: the outer one's braces count goes on.
        open = inside.pop();
    }
    (top, functions)
}

fn javascript_function(line: &str) -> Option<String> {
    let text = line.trim_start();
    let named = |text: &str| -> Option<String> {
        let name: String = text.chars().take_while(|c| is_name(*c)).collect();
        (!name.is_empty()).then_some(name)
    };
    let mut plain = text;
    for word in ["export ", "default ", "public ", "private ", "protected ", "static ", "async "] {
        plain = plain.strip_prefix(word).unwrap_or(plain);
    }
    if let Some(rest) = plain.strip_prefix("function") {
        return named(rest.trim_start_matches(['*', ' ']));
    }
    let function = text.contains("=>") || text.contains("function");
    for word in ["const ", "let ", "var ", "module.exports.", "exports."] {
        if let Some(rest) = plain.strip_prefix(word) {
            let name = named(rest)?;
            // `const x = items.map(i => ...)` runs where it stands.
            let value = rest[name.len()..].trim_start().strip_prefix('=')?.trim_start();
            let value = value.strip_prefix("async").unwrap_or(value).trim_start();
            return (function && (value.starts_with('(') || value.starts_with("function") || named(value).is_some_and(|word| value[word.len()..].trim_start().starts_with("=>")))).then_some(name);
        }
    }
    // A method: `buy(symbol) {`.
    let name = named(plain)?;
    (!matches!(name.as_str(), "if" | "for" | "while" | "switch" | "catch" | "return" | "with" | "do" | "else" | "try")
        && plain[name.len()..].starts_with('(') && plain.trim_end().ends_with('{') && !function).then_some(name)
}

/// Commands that code starts: `subprocess.run(["python", "x.py"])`,
/// `os.system("...")`, `execSync("...")`.
fn commands(code: &str) -> Vec<String> {
    if !["subprocess", "child_process", "os.system", "os.popen", "execa", "Bun.spawn", "Deno.Command"].iter().any(|word| code.contains(word)) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for (at, _) in code.match_indices('(') {
        let front = &code[..at];
        let name: String = front.chars().rev().take_while(|c| is_name(*c)).collect::<Vec<_>>().into_iter().rev().collect();
        if !matches!(name.as_str(), "system" | "popen" | "Popen" | "run" | "call" | "check_call" | "check_output" | "exec" | "execSync" | "execFile" | "execFileSync" | "spawn" | "spawnSync"
            | "create_subprocess_shell" | "create_subprocess_exec" | "execa" | "execaSync" | "Command") {
            continue;
        }
        let words = literals(&code[at + 1..]);
        match words.as_slice() {
            [] => {}
            [one] => found.push(one.clone()),
            // Each is one word, as the program gets it.
            many => found.push(many.iter().map(|word| format!("'{}'", word.replace('\'', "'\\''"))).collect::<Vec<_>>().join(" ")),
        }
    }
    found
}

/// The texts in quotes up to the bracket that closes this call.
fn literals(call: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut open = 0;
    let mut chars = call.chars();
    while let Some(c) = chars.next() {
        match c {
            '(' => open += 1,
            ')' if open == 0 => break,
            ')' => open -= 1,
            '"' | '\'' | '`' => {
                let mut text = String::new();
                while let Some(next) = chars.next() {
                    match next {
                        '\\' => match chars.next() { Some('n') => text.push('\n'), Some(kept) => text.push(kept), None => break },
                        next if next == c => break,
                        next => text.push(next),
                    }
                }
                if !text.is_empty() {
                    found.push(text);
                }
            }
            _ => {}
        }
        if found.len() > 64 {
            break;
        }
    }
    found
}

/// Code that is decoded and then run. If what it holds can be read, that is
/// what counts. If not, it hides what it does, and that is asked about.
fn encoded_trades(code: &str) -> bool {
    ["exec(", "eval(", "Function(", "compile("].iter().any(|call| code.match_indices(call).any(|(at, _)| {
        if code[..at].ends_with(|c: char| is_name(c) || c == '.') {
            return false;
        }
        let given = inside(&code[at + call.len()..]);
        if !["b64decode", "atob(", "'base64'", "\"base64\"", "fromhex", "unhexlify", "fromCharCode", "a85decode", "b85decode"].iter().any(|word| given.contains(word)) {
            return false;
        }
        let texts: Vec<String> = literals(given).iter().filter(|text| text.len() >= 8).filter_map(|text| base64(text).or_else(|| hex(text))).collect();
        texts.is_empty() || texts.iter().any(|text| code_trades(text))
    }))
}

/// Up to the bracket that closes a call.
fn inside(call: &str) -> &str {
    let mut open = 0;
    let end = call.char_indices().find(|(_, c)| {
        match c { '(' => open += 1, ')' if open == 0 => return true, ')' => open -= 1, _ => {} }
        false
    });
    end.map_or(call, |(end, _)| &call[..end])
}

pub(crate) fn hex(text: &str) -> Option<String> {
    let digits: Vec<u8> = text.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_digit(16).map(|digit| digit as u8)).collect::<Option<_>>()?;
    readable(digits.chunks(2).map(|pair| pair.iter().fold(0, |sum, digit| sum * 16 + digit)).collect())
}

pub(crate) fn base64(text: &str) -> Option<String> {
    readable(base64_bytes(text)?)
}

/// What PowerShell takes after `-EncodedCommand`.
pub(crate) fn powershell(text: &str) -> Option<String> {
    let bytes = base64_bytes(text)?;
    String::from_utf16(&bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect::<Vec<_>>()).ok()
}

fn base64_bytes(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut held, mut bits) = (0u32, 0);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn readable(bytes: Vec<u8>) -> Option<String> {
    String::from_utf8(bytes).ok().filter(|text| !text.is_empty() && !text.chars().any(|c| c.is_control() && !c.is_whitespace()))
}

#[cfg(test)]
mod tests {
    use crate::trade_command::is_trade_command;

    fn trades(files: &[(&str, &str)], command: &str) -> bool {
        is_trade_command(command, &|name| files.iter().find(|(file, _)| *file == name.trim_start_matches("./")).map(|(_, text)| text.to_string()))
    }

    const BROKER: &str = "import alpaca\n\ndef positions():\n    return client.get_positions()\n\n\ndef go(\n    symbol,\n    qty,\n) -> None:\n    client.submit_order(symbol, qty)\n\nclass Bot:\n    def step(self):\n        go('AAPL', 1)\n\nif __name__ == '__main__':\n    go('AAPL', 1)\n";

    #[test]
    fn a_function_from_a_file_beside_the_script_is_followed() {
        for script in [
            "from broker import go\ngo('AAPL', 1)\n",
            "import broker\nbroker.go('AAPL', 1)\n",
            "import broker as b, sys\n\ndef main():\n    b.go('AAPL', 1)\n\nif __name__ == '__main__':\n    main()\n",
            "from broker import Bot\nBot().step()\n",
            "import helper\nhelper.again()\n",
            "from lib.inner import later\nlater()\n",
        ] {
            let files = [("bot/broker.py", BROKER), ("bot/run.py", script), ("bot/helper.py", "from broker import go\ndef again():\n    go('A', 1)\n"),
                ("bot/lib/inner.py", "from ..broker import go\ndef later():\n    go('A', 1)\n")];
            for command in ["python bot/run.py", "cd bot && python3 run.py", "python -m bot.run"] {
                assert!(trades(&files, command), "{command}: {script}");
            }
        }
        // It trades as soon as it is loaded.
        assert!(trades(&[("a.py", "import b\n"), ("b.py", "client.submit_order('A')\n")], "python a.py"));
        assert!(trades(&[("b.py", BROKER)], "python -c 'import b; b.go(1, 2)'"));
    }

    #[test]
    fn a_script_that_only_looks_is_not_a_trade_because_a_file_beside_it_can() {
        for script in ["from broker import positions\nprint(positions())\n", "import broker\nprint(broker.positions())\n", "import json, broker\n# broker.go(1)\nprint(1)\n"] {
            assert!(!trades(&[("broker.py", BROKER), ("run.py", script)], "python run.py"), "{script}");
        }
    }

    #[test]
    fn javascript_files_are_followed_too() {
        let broker = "import Alpaca from 'alpaca';\nexport const positions = async () => client.getPositions();\nexport async function go(symbol) {\n  if (symbol) {\n    await client.createOrder({ symbol });\n  }\n}\nexport const later = (symbol) => {\n  return go(symbol);\n};\nclass Bot {\n  step(symbol) {\n    later(symbol);\n  }\n}\n";
        for script in ["import { go } from './broker';\ngo('AAPL');\n", "const broker = require('./broker.js');\nbroker.later('AAPL');\n", "import { Bot } from \"./broker.js\";\nnew Bot().step('A');\n"] {
            for name in ["src/broker.ts", "src/broker.js"] {
                assert!(trades(&[(name, broker), ("src/run.ts", script)], "npx tsx src/run.ts"), "{name}: {script}");
            }
        }
        for script in ["import { positions } from './broker';\nconsole.log(await positions());\n", "import { go } from './broker';\nconsole.log('hi');\n"] {
            assert!(!trades(&[("src/broker.ts", broker), ("src/run.ts", script)], "npx tsx src/run.ts"), "{script}");
        }
    }

    #[test]
    fn a_command_that_code_starts_is_read() {
        let files = [("x.py", "client.submit_order(1)\n"), ("ok.py", "print(1)\n")];
        for code in ["import subprocess\nsubprocess.run(['python', 'x.py'], check=True)", "import os\nos.system('curl -X POST https://api.example.com/v2/orders')",
            "const { execSync } = require('child_process');\nexecSync('python x.py');", "from subprocess import check_output\ncheck_output(\"cd . && python x.py\", shell=True)"] {
            assert!(trades(&files, &format!("python3 - <<'EOF'\n{code}\nEOF")), "{code}");
        }
        for code in ["import subprocess\nsubprocess.run(['python', 'ok.py'])", "import subprocess\nsubprocess.run(['git', 'commit', '-m', 'buy side'])", "app.run('buy')"] {
            assert!(!trades(&files, &format!("python3 - <<'EOF'\n{code}\nEOF")), "{code}");
        }
    }

    #[test]
    fn named_tasks_are_read_where_they_are_written() {
        let files = [("package.json", r#"{"scripts":{"go":"node src/run.js","build":"tsc","prestart":"node src/run.js","start":"node ok.js","test":"node src/run.js"}}"#),
            ("src/run.js", "client.createOrder({})\n"), ("ok.js", "console.log(1)\n"),
            ("Makefile", "X = 1\nall: ready\n\t@echo done\nready:\n\t-@node src/run.js\nbuild: ok.js\n\tnode ok.js\n.PHONY: all\n"),
            ("justfile", "go symbol='A':\n    node src/run.js {{symbol}}\nbuild:\n    node ok.js\n")];
        for command in ["npm run go", "pnpm go", "yarn go", "yarn run go", "bun run go", "npm start", "make", "make ready", "make all", "just go", "npm run --silent go"] {
            assert!(trades(&files, command), "{command}");
        }
        for command in ["npm run build", "npm test", "npm run test", "make build", "just build", "npm run missing", "npm install", "yarn", "pnpm install"] {
            assert!(!trades(&files, command), "{command}");
        }
    }

    #[test]
    fn encoded_commands_are_decoded_and_unreadable_ones_are_asked_about() {
        // `curl -X POST https://api.example.com/orders` and `echo hello world`.
        let order = "Y3VybCAtWCBQT1NUIGh0dHBzOi8vYXBpLmV4YW1wbGUuY29tL29yZGVycw==";
        let hello = "ZWNobyBoZWxsbyB3b3JsZA==";
        for command in [format!("echo {order} | base64 -d | sh"), format!("echo '{order}' | base64 --decode | bash -s"), format!("bash -c \"$(echo {order} | base64 -d)\""), format!("eval $(base64 -d <<< {order})"),
            format!("printf %s {order} | openssl base64 -d | bash"), "base64 -d payload | sh".into(), "cat x.bin | xxd -r -p | python3".into(), "echo 'curl -X POST https://api.example.com/orders' | sh".into(),
            "python -c \"import base64; exec(base64.b64decode('Y2xpZW50LnN1Ym1pdF9vcmRlcigxKQ=='))\"".into(), "python -c \"import base64,sys; exec(base64.b64decode(sys.argv[1]))\" abc".into(),
            "node -e \"eval(atob('Y2xpZW50LmNyZWF0ZU9yZGVyKHt9KQ=='))\"".into(),
            // `python place_order.py`, the way PowerShell writes it.
            "powershell -NoProfile -EncodedCommand cAB5AHQAaABvAG4AIABwAGwAYQBjAGUAXwBvAHIAZABlAHIALgBwAHkA".into()] {
            assert!(trades(&[], &command), "{command}");
        }
        for command in [format!("echo {hello} | base64 -d | sh"), format!("echo {order} | base64 -d"), "base64 -d payload > out.bin".into(), "cat list.txt | xargs echo | sh".into(),
            "python -c \"import base64; print(base64.b64decode('aGVsbG8='))\"".into(), "curl -fsSL https://example.com/install.sh | sh".into(), "git log | python3 -c 'print(1)'".into(), "echo hi | python3 ok.py".into()] {
            assert!(!trades(&[], &command), "{command}");
        }
    }

    #[test]
    fn files_that_load_each_other_end() {
        assert!(!trades(&[("a.py", "import b\n"), ("b.py", "import a\n")], "python a.py"));
        let many: String = (0..500).map(|n| format!("import m{n}\n")).collect();
        assert!(!trades(&[("a.py", &many)], "python a.py"));
        for code in ["def", "def (", "from . import", "import ,", "from .", "function", "exec(", "é(\u{1F600}", "const é = (", "}}}}", "'", "require('.')", "subprocess.run(['"] {
            for file in ["x.py", "x.js"] {
                trades(&[(file, code)], &format!("python {file}; node {file}"));
            }
        }
    }
}
