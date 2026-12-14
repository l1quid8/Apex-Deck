#!/usr/bin/env python3
"""Resolve and verify a Windows x86-64 CPU runtime.

A Linux or macOS host cannot execute the pinned Windows CPython, so unlike
scripts/voice-linux-manifest.py this never runs the target interpreter. It
resolves wheels with the host pip under explicit cross-platform flags
(--platform win_amd64 --python-version 3.11 --abi cp311) and then downloads and
hash-verifies every artifact itself. The result is a complete, pinned manifest
that can be produced from CI without Windows hardware.

The package set is pinned to the Linux lock so both CPU platforms ship identical
versions; only the wheel filenames differ.
"""
import argparse
import hashlib
import json
import pathlib
import shutil
import subprocess
import sys
import urllib.request

PYTHON_URL = (
    'https://github.com/astral-sh/python-build-standalone/releases/download/20261020/'
    'cpython-3.11.17%2B20261020-x86_64-pc-windows-msvc-install_only_stripped.tar.gz'
)
REV = '3d3d5dee26484f91867d81cb899cfcf72b96be6c'
PLATFORM, ARCH = 'win32', 'x64'
PY_VERSION, ABI = '3.11', 'cp311'
FORBIDDEN = ('torch', 'torchaudio', 'triton')
MANIFEST = 'runtime-manifest-win32-x64.json'
LOCK = 'requirements-win32.lock'


def download(url, cache, expected=None):
    dest = cache / hashlib.sha256(url.encode()).hexdigest()
    if not dest.exists():
        partial = dest.with_suffix('.partial')
        print('Downloading', url.rsplit('/', 1)[-1], flush=True)
        with urllib.request.urlopen(url, timeout=120) as source, partial.open('wb') as out:
            shutil.copyfileobj(source, out, 1024 * 1024)
        partial.replace(dest)
    with dest.open('rb') as source:
        digest = hashlib.file_digest(source, 'sha256').hexdigest()
    if expected and digest != expected:
        dest.unlink()
        raise ValueError('Download hash mismatch: ' + url)
    return dest, dict(url=url, sha256=digest, size=dest.stat().st_size)


def resolve(side, work):
    """Resolve the Windows wheel set with the host pip."""
    constraints = work / 'constraints.txt'
    keep = [
        line
        for line in (side / 'requirements-linux.lock').read_text().splitlines()
        # silero-vad declares an unconditional torch requirement; the Linux
        # generator adds it by hand for the same reason. The sidecar installs
        # wheels with --no-deps, so torch never reaches the runtime.
        if line.strip() and not line.lower().startswith('silero-vad')
    ]
    constraints.write_text('\n'.join(keep) + '\n')
    report = work / 'report.json'
    target = work / 'resolve'
    target.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [
            sys.executable, '-I', '-m', 'pip', 'install', '--dry-run',
            '--ignore-installed', '--only-binary=:all:',
            '--platform', 'win_amd64', '--python-version', PY_VERSION,
            '--implementation', 'cp', '--abi', ABI,
            '--target', str(target), '--report', str(report),
            '-c', str(constraints), '-r', str(side / 'requirements-linux.in'),
        ],
        check=True,
    )
    return json.loads(report.read_text())['install']


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--sidecar', type=pathlib.Path, required=True)
    parser.add_argument('--work', type=pathlib.Path, required=True)
    args = parser.parse_args()
    side, work = args.sidecar.resolve(), args.work.resolve()
    cache = work / 'cache'
    cache.mkdir(parents=True, exist_ok=True)

    entries = resolve(side, work)
    with urllib.request.urlopen('https://pypi.org/pypi/silero-vad/6.2.3/json') as response:
        silero = next(x for x in json.load(response)['urls'] if x['filename'].endswith('py3-none-any.whl'))
    entries.append({
        'metadata': {'name': 'silero-vad', 'version': '6.2.3'},
        'download_info': {'url': silero['url'], 'archive_info': {'hashes': {'sha256': silero['digests']['sha256']}}},
    })

    archive, python = download(PYTHON_URL, cache)
    wheels, wheel_files = [], []
    for entry in entries:
        meta, info = entry['metadata'], entry['download_info']
        name = meta['name'].lower().replace('_', '-')
        if name in FORBIDDEN or name.startswith(('nvidia-', 'mlx')):
            raise ValueError('Forbidden CPU runtime dependency: ' + name)
        source, item = download(info['url'], cache, info['archive_info']['hashes']['sha256'])
        filename = info['url'].rsplit('/', 1)[-1]
        if 'win_amd64' not in filename and not filename.endswith(('-py3-none-any.whl', '-py2.py3-none-any.whl')):
            raise ValueError('Non-Windows wheel for ' + name + ': ' + filename)
        wheel_file = work / 'wheels' / filename
        wheel_file.parent.mkdir(exist_ok=True)
        shutil.copyfile(source, wheel_file)
        wheel_files.append(wheel_file)
        wheels.append(dict(
            name=name,
            version=meta['version'],
            filename=filename,
            license=str(meta.get('license_expression') or meta.get('license') or 'See wheel dist-info')[:80],
            **item,
        ))

    models, model_files = [], []
    for file in ('config.json', 'model.bin', 'tokenizer.json', 'vocabulary.txt'):
        source, item = download(f'https://huggingface.co/Systran/faster-whisper-base.en/resolve/{REV}/{file}', cache)
        models.append(dict(path='models/whisper-base-en/' + file, **item))
        model_files.append(source)
    for file in ('kokoro-v1.0.onnx', 'voices-v1.0.bin'):
        source, item = download('https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/' + file, cache)
        models.append(dict(path='models/kokoro/' + file, **item))
        model_files.append(source)
    smart = next(
        x
        for x in json.loads((side / 'runtime-manifest.json').read_text())['models']
        if x['path'] == 'models/smart-turn/smart-turn-v3.2-cpu.onnx'
    )
    source, item = download(smart['url'], cache, smart['sha256'])
    if item['size'] != smart['size']:
        raise ValueError('Smart Turn size mismatch')
    models.append(smart)
    model_files.append(source)

    total = sum(x['size'] for x in [python, *wheels, *models])
    manifest = dict(
        version='1',
        platform=PLATFORM,
        arch=ARCH,
        python=python,
        wheels=sorted(wheels, key=lambda x: x['name']),
        models=models,
        downloadBytes=total,
        requiredDiskBytes=total * 3,
    )
    (side / MANIFEST).write_text(json.dumps(manifest, indent=2) + '\n')
    (side / LOCK).write_text(''.join(f"{w['name']}=={w['version']}\n" for w in manifest['wheels']))
    print('wheels', len(wheels), 'models', len(models), 'downloadBytes', total, flush=True)
    print('manifest', side / MANIFEST, flush=True)


if __name__ == '__main__':
    main()
