"""Exercise the installed feed reader against a local release mirror."""
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

module = Path(__file__).resolve().parents[1] / "scripts/linux-installer/fetch-nightly.py"
spec = importlib.util.spec_from_file_location("fetch_nightly", module)
reader = importlib.util.module_from_spec(spec)
spec.loader.exec_module(reader)


class NativeFeed(unittest.TestCase):
    def test_downloads_only_release_inputs_and_checks_feed_identity(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            name = "Apex-Deck-Nightly_20261128_abcdef0_arm64.linux-installer"
            bundle = root / (name + ".tar")
            manifest = dict(channel="nightly", version="1", buildNumber=12, commit="abcdef0" + "1"*33)
            inputs = {"manifest.json": json.dumps(manifest).encode(), "payload.tar": b"payload", "manifest.sig": bytes(64)}
            with tarfile.open(bundle, "w") as archive:
                for filename, data in inputs.items():
                    info = tarfile.TarInfo(name + "/release/" + filename)
                    info.size = len(data)
                    archive.addfile(info, io.BytesIO(data))
            raw = bundle.read_bytes()
            asset = dict(arch="arm64", name=bundle.name, size=len(raw), sha256=hashlib.sha256(raw).hexdigest())
            feed = dict(manifest, platform="linux", assetTag="nightly-linux-20261128-abcdef0", installers=[asset])

            def download(url, path, limit):
                data = json.dumps(feed).encode() if url.endswith(".json") else raw
                self.assertLessEqual(len(data), limit)
                path.write_bytes(data)

            with patch.object(reader, "download", download):
                work = root / "work"
                work.mkdir()
                reader.fetch(work, "arm64")
                for filename, data in inputs.items():
                    self.assertEqual((work / filename).read_bytes(), data)
                feed["buildNumber"] += 1
                other = root / "other"
                other.mkdir()
                with self.assertRaisesRegex(ValueError, "identity differs"):
                    reader.fetch(other, "arm64")

    def test_stable_takes_the_installer_beside_the_latest_release(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            name = "Apex-Deck_1.2.0_x86_64.linux-installer"
            asked = []

            def mirror(version):
                raw = io.BytesIO()
                inputs = {"manifest.json": json.dumps(dict(channel="stable", version=version)).encode(), "payload.tar": b"payload", "manifest.sig": bytes(64)}
                with tarfile.open(fileobj=raw, mode="w") as archive:
                    for filename, data in inputs.items():
                        info = tarfile.TarInfo(name + "/release/" + filename)
                        info.size = len(data)
                        archive.addfile(info, io.BytesIO(data))

                def download(url, path, limit):
                    asked.append(url)
                    path.write_bytes(raw.getvalue())
                return inputs, download

            with patch.object(reader, "latest_version", lambda: "1.2.0"):
                inputs, download = mirror("1.2.0")
                work = root / "work"
                work.mkdir()
                with patch.object(reader, "download", download):
                    reader.fetch_stable(work, "x86_64")
                self.assertEqual(asked, [f"{reader.BASE}/v1.2.0/{name}.tar"])
                self.assertEqual({path.name: path.read_bytes() for path in work.iterdir()}, inputs)
                other = root / "other"
                other.mkdir()
                with patch.object(reader, "download", mirror("1.1.0")[1]), self.assertRaisesRegex(ValueError, "identity differs"):
                    reader.fetch_stable(other, "x86_64")

                def missing(url, path, limit):
                    raise reader.subprocess.CalledProcessError(22, "curl")
                with patch.object(reader, "download", missing), self.assertRaisesRegex(SystemExit, "Nothing was changed"):
                    reader.fetch_stable(other, "x86_64")


if __name__ == "__main__":
    unittest.main()
