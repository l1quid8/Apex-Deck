import json, pathlib, unittest

SIDE = pathlib.Path(__file__).resolve().parents[1]
WHISPER_REV = '3d3d5dee26484f91867d81cb899cfcf72b96be6c'
PYTHON_URL = (
    'https://github.com/astral-sh/python-build-standalone/releases/download/20261020/'
    'cpython-3.11.17%2B20261020-x86_64-pc-windows-msvc-install_only_stripped.tar.gz'
)
# The Windows runtime must ship the same engine versions as the Linux CPU
# runtime so both non-Mac platforms behave identically.
SHARED_PINS = {
    'faster-whisper': '1.2.1',
    'ctranslate2': '4.8.3',
    'kokoro-onnx': '0.6.1',
    'onnxruntime': '1.31.0',
    'transformers': '5.20.2',
    'websockets': '17.3',
    'silero-vad': '6.2.3',
}


class WindowsManifestTests(unittest.TestCase):
    def setUp(self):
        self.m = json.loads((SIDE / 'runtime-manifest-win32-x64.json').read_text())

    def test_pins_platform_python_and_packages(self):
        m = self.m
        self.assertEqual((m['version'], m['platform'], m['arch']), ('1', 'win32', 'x64'))
        self.assertEqual(m['python']['url'], PYTHON_URL)
        pins = {w['name'].lower(): w['version'] for w in m['wheels']}
        for name, version in SHARED_PINS.items():
            self.assertEqual(pins.get(name), version, name)
        self.assertEqual(
            [n for n in pins if n in ('torch', 'torchaudio', 'triton') or n.startswith(('nvidia-', 'mlx'))],
            [],
        )

    def test_every_wheel_is_installable_on_windows(self):
        for w in self.m['wheels']:
            filename = w['filename']
            self.assertRegex(
                filename,
                r'-(py3-none-any|py2\.py3-none-any|py3-none-win_amd64|cp311-cp311-win_amd64|cp3\d+-abi3-win_amd64)\.whl$',
                w['name'],
            )
            # A manylinux or macOS wheel would install but fail to import.
            self.assertNotIn('manylinux', filename)
            self.assertNotIn('macosx', filename)

    def test_engines_are_available_on_windows(self):
        pins = {w['name'].lower(): w['version'] for w in self.m['wheels']}
        for engine in ('ctranslate2', 'onnxruntime', 'kokoro-onnx', 'espeakng-loader', 'websockets'):
            self.assertIn(engine, pins)
        # espeak-ng is the only bundled native binary Kokoro needs to speak.
        self.assertEqual(pins['espeakng-loader'], '0.2.4')

    def test_models_hashes_and_totals(self):
        m = self.m
        by_path = {x['path']: x for x in m['models']}
        self.assertEqual(
            set(by_path),
            {f'models/whisper-base-en/{f}' for f in ('config.json', 'model.bin', 'tokenizer.json', 'vocabulary.txt')}
            | {'models/kokoro/kokoro-v1.0.onnx', 'models/kokoro/voices-v1.0.bin', 'models/smart-turn/smart-turn-v3.2-cpu.onnx'},
        )
        self.assertIn(f'/{WHISPER_REV}/', by_path['models/whisper-base-en/model.bin']['url'])
        self.assertEqual(
            by_path['models/whisper-base-en/model.bin']['sha256'],
            '2a166925539a16005f14ff328359f9b9adb9dc4fb631bb3b227526862e93e2ef',
        )
        self.assertEqual(
            by_path['models/kokoro/kokoro-v1.0.onnx']['sha256'],
            '7d5df8ecf7d4b1878015a32686053fd0eebe2bc377234608764cc0ef3636a6c5',
        )
        self.assertEqual(
            by_path['models/kokoro/voices-v1.0.bin']['sha256'],
            'bca610b8308e8d99f32e6fe4197e7ec01679264efed0cac9140fe9c29f1fbf7d',
        )
        mac = json.loads((SIDE / 'runtime-manifest.json').read_text())
        smart = next(x for x in mac['models'] if x['path'] == 'models/smart-turn/smart-turn-v3.2-cpu.onnx')
        self.assertEqual(by_path[smart['path']], smart)
        items = [m['python'], *m['wheels'], *m['models']]
        for x in items:
            self.assertRegex(x['sha256'], r'^[0-9a-f]{64}$')
            self.assertGreater(x['size'], 0)
            self.assertTrue(x['url'].startswith('https://'))
        self.assertEqual(m['downloadBytes'], sum(x['size'] for x in items))
        self.assertEqual(m['requiredDiskBytes'], 3 * m['downloadBytes'])

    def test_matches_linux_where_it_should(self):
        linux = json.loads((SIDE / 'runtime-manifest-linux-x86_64.json').read_text())
        win = self.m
        win_pins = {w['name']: w['version'] for w in win['wheels']}
        linux_pins = {w['name']: w['version'] for w in linux['wheels']}
        self.assertEqual(win_pins, linux_pins)
        # Same model payload on every CPU platform: only the wheels differ.
        self.assertEqual(win['models'], linux['models'])

    def test_lock_file_is_complete(self):
        lock = (SIDE / 'requirements-win32.lock').read_text().splitlines()
        pins = {w['name']: w['version'] for w in self.m['wheels']}
        self.assertEqual(dict(line.split('==') for line in lock if line.strip()), pins)
