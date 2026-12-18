"""Persistent local JSON-lines worker for SubvocalNet training & inference.

Communicates exclusively over stdin/stdout with the local Node Studio server.
Stores raw 88x88 mouth crops, 46-point lip contours, and trained PyTorch
checkpoints strictly on disk under the configured local data directory.
"""

from __future__ import annotations

import base64
import json
import os
import re
import sys
import traceback
from pathlib import Path
from typing import Any

import numpy as np
import torch

from model import SHAPE_LENGTH, SubvocalNet, pick_device, predict_take, train_subvocal

SAFE_ID = re.compile(r"^[a-zA-Z0-9_-]{1,80}$")
PIXELS_PER_FRAME = 88 * 88
MINIMUM_TAKES = 3


def normalize_label(text: str) -> str:
    return " ".join(str(text or "").strip().split()).lower()


class Store:
    def __init__(self, root: Path):
        self.root = root
        self.samples_dir = root / "samples"
        self.models_dir = root / "models"
        self.manifest_path = root / "manifest.json"
        self.root.mkdir(parents=True, exist_ok=True, mode=0o700)
        self.samples_dir.mkdir(exist_ok=True, mode=0o700)
        self.models_dir.mkdir(exist_ok=True, mode=0o700)
        self.device = pick_device()
        self.cache: dict[int, tuple[SubvocalNet, list[str]]] = {}
        self.state = self._load_manifest()

    def _load_manifest(self) -> dict[str, Any]:
        if self.manifest_path.exists():
            try:
                data = json.loads(self.manifest_path.read_text("utf-8"))
                if isinstance(data, dict) and isinstance(data.get("samples"), list) and isinstance(data.get("models"), list):
                    return data
            except Exception:
                pass
        return {"version": 0, "samples": [], "models": []}

    def _save_manifest(self) -> None:
        tmp = self.manifest_path.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(self.state, indent=2), "utf-8")
        os.replace(tmp, self.manifest_path)

    def _sample_path(self, sample_id: str) -> Path:
        if not SAFE_ID.match(sample_id):
            raise ValueError("Invalid sample id")
        return self.samples_dir / f"{sample_id}.npz"

    def _model_path(self, version: int) -> Path:
        return self.models_dir / f"v{int(version)}.pt"

    def _decode_buffers(self, payload: dict[str, Any]) -> tuple[np.ndarray, np.ndarray | None, int]:
        frames = int(payload.get("frames") or 0)
        if frames < 6 or frames > 300:
            raise ValueError("Take length out of bounds (6-300 frames).")
        pix_raw = base64.b64decode(payload["pixels"], validate=True)
        if len(pix_raw) != frames * PIXELS_PER_FRAME:
            raise ValueError("Mouth crop byte length mismatch.")
        pixels = np.frombuffer(pix_raw, dtype=np.uint8).reshape(frames, 88, 88).copy()

        shapes = None
        if payload.get("shapes"):
            shp_raw = base64.b64decode(payload["shapes"], validate=True)
            if len(shp_raw) != frames * SHAPE_LENGTH * 4:
                raise ValueError("Lip contour byte length mismatch.")
            shapes = np.frombuffer(shp_raw, dtype="<f4").reshape(frames, SHAPE_LENGTH).copy()
            if not np.isfinite(shapes).all():
                raise ValueError("Non-finite lip coordinates.")
        return pixels, shapes, frames

    def _load_take(self, row: dict[str, Any]) -> dict[str, Any] | None:
        path = self._sample_path(row["id"])
        if not path.exists():
            return None
        with np.load(path) as data:
            pixels = data["pixels"]
            shapes = data["shapes"] if "shapes" in data.files and data["shapes"].size > 0 else None
        return {"id": row["id"], "label": row["label"], "test": bool(row["test"]), "pixels": pixels, "shapes": shapes}

    def status(self) -> dict[str, Any]:
        return {
            "available": True,
            "device": self.device.type,
            "torchVersion": torch.__version__,
            "architecture": "SubvocalNet-DualStream-BiGRU",
            "sampleCount": len(self.state["samples"]),
            "models": self.state["models"],
            "version": self.state["version"],
        }

    def save_sample(self, req: dict[str, Any]) -> dict[str, Any]:
        sample_id = str(req.get("id") or "")
        if not SAFE_ID.match(sample_id):
            raise ValueError("Invalid sample id")
        label = normalize_label(req.get("label", ""))
        if not label or len(label) > 120:
            raise ValueError("Invalid label")
        pixels, shapes, frames = self._decode_buffers(req)
        path = self._sample_path(sample_id)
        if shapes is not None:
            np.savez_compressed(path, pixels=pixels, shapes=shapes)
        else:
            np.savez_compressed(path, pixels=pixels, shapes=np.empty((0,), dtype=np.float32))

        entry = {
            "id": sample_id,
            "label": label,
            "test": bool(req.get("test")),
            "frames": frames,
            "fps": int(req.get("fps") or 25),
            "hasShapes": shapes is not None,
            "sensitivity": str(req.get("sensitivity") or "subtle"),
            "created": int(req.get("created") or 0),
        }
        self.state["samples"] = [s for s in self.state["samples"] if s["id"] != sample_id] + [entry]
        self._save_manifest()
        return {"ok": True, "sample": entry}

    def update_sample(self, req: dict[str, Any]) -> dict[str, Any]:
        sample_id = str(req.get("id") or "")
        if not SAFE_ID.match(sample_id):
            raise ValueError("Invalid sample id")
        label = req.get("label")
        if label is None:
            # Delete sample
            self.state["samples"] = [s for s in self.state["samples"] if s["id"] != sample_id]
            path = self._sample_path(sample_id)
            if path.exists():
                path.unlink()
        else:
            clean = normalize_label(label)
            if not clean or len(clean) > 120:
                raise ValueError("Invalid label")
            for s in self.state["samples"]:
                if s["id"] == sample_id:
                    s["label"] = clean

        # Invalidate and purge any neural checkpoint trained on this take
        kept_models = []
        removed = []
        for m in self.state["models"]:
            if sample_id in m.get("ids", []):
                removed.append(m["version"])
                self.cache.pop(m["version"], None)
                mp = self._model_path(m["version"])
                if mp.exists():
                    mp.unlink()
            else:
                kept_models.append(m)
        self.state["models"] = kept_models
        self._save_manifest()
        return {"ok": True, "removedModels": removed, "models": kept_models}

    def _load_model(self, version: int) -> tuple[SubvocalNet, list[str], dict[str, Any]]:
        meta = next((m for m in self.state["models"] if m["version"] == version), None)
        if not meta:
            raise ValueError(f"Model v{version} not found")
        if version in self.cache:
            net, labels = self.cache[version]
            return net, labels, meta
        path = self._model_path(version)
        if not path.exists():
            raise ValueError(f"Checkpoint for v{version} is missing")
        ckpt = torch.load(path, map_location=self.device, weights_only=True)
        labels = list(meta["labels"])
        net = SubvocalNet(num_classes=len(labels), mode=meta["mode"]).to(self.device)
        net.load_state_dict(ckpt)
        net.eval()
        self.cache[version] = (net, labels)
        return net, labels, meta

    def _eligible(self, row: dict[str, Any], mode: str) -> bool:
        if mode == "image":
            return True
        return bool(row.get("hasShapes"))

    def evaluate_model(self, version: int) -> dict[str, Any]:
        net, labels, meta = self._load_model(version)
        mode = meta["mode"]
        trials = []
        correct = 0
        for row in self.state["samples"]:
            if not row.get("test"):
                continue
            if not self._eligible(row, mode):
                trials.append({"id": row["id"], "expected": row["label"], "actual": "", "confidence": 0.0})
                continue
            take = self._load_take(row)
            if not take:
                trials.append({"id": row["id"], "expected": row["label"], "actual": "", "confidence": 0.0})
                continue
            pred = predict_take(net, labels, take, self.device)
            actual = pred["label"]
            if actual == row["label"]:
                correct += 1
            trials.append({
                "id": row["id"],
                "expected": row["label"],
                "actual": actual,
                "confidence": pred["confidence"],
            })
        return {"version": version, "trials": trials, "correct": correct}

    def train(self, req: dict[str, Any]) -> dict[str, Any]:
        mode = str(req.get("mode") or "combined")
        if mode not in ("combined", "image", "shape"):
            raise ValueError("Invalid mode")
        counts: dict[str, int] = {}
        for row in self.state["samples"]:
            if row.get("test") or not self._eligible(row, mode):
                continue
            counts[row["label"]] = counts.get(row["label"], 0) + 1
        labels = sorted(label for label, n in counts.items() if n >= MINIMUM_TAKES)
        if len(labels) < 2:
            raise ValueError("Complete at least three training takes for each of two phrases.")

        train_takes = []
        for row in self.state["samples"]:
            if row.get("test") or row["label"] not in labels or not self._eligible(row, mode):
                continue
            take = self._load_take(row)
            if take is not None:
                train_takes.append(take)

        # Re-verify counts after loading from disk
        disk_counts: dict[str, int] = {}
        for take in train_takes:
            disk_counts[take["label"]] = disk_counts.get(take["label"], 0) + 1
        labels = sorted(label for label, n in disk_counts.items() if n >= MINIMUM_TAKES)
        train_takes = [t for t in train_takes if t["label"] in labels]
        if len(labels) < 2:
            raise ValueError("Complete at least three training takes for each of two phrases.")

        max_epochs = int(req.get("maxEpochs") or 55)
        net, stats = train_subvocal(train_takes, labels, mode=mode, max_epochs=max_epochs)
        next_version = int(self.state["version"]) + 1
        torch.save(net.state_dict(), self._model_path(next_version))
        self.cache[next_version] = (net, labels)

        record = {
            "version": next_version,
            "engine": "neural",
            "mode": mode,
            "labels": labels,
            "ids": [t["id"] for t in train_takes],
            **stats,
        }
        self.state["version"] = next_version
        self.state["models"].append(record)
        self._save_manifest()

        eval_result = self.evaluate_model(next_version)
        return {"model": record, "evaluation": eval_result}

    def predict(self, req: dict[str, Any]) -> dict[str, Any]:
        if not self.state["models"]:
            raise ValueError("No neural model trained yet.")
        version = int(req.get("version") or self.state["models"][-1]["version"])
        net, labels, meta = self._load_model(version)
        pixels, shapes, _ = self._decode_buffers(req)
        if meta["mode"] != "image" and shapes is None:
            raise ValueError("This model requires lip contours.")
        result = predict_take(net, labels, {"pixels": pixels, "shapes": shapes}, self.device)
        return {"version": version, "mode": meta["mode"], **result}

    def evaluate_all(self) -> dict[str, Any]:
        results = {}
        for m in self.state["models"]:
            try:
                results[str(m["version"])] = self.evaluate_model(m["version"])
            except Exception:
                results[str(m["version"])] = {"version": m["version"], "trials": [], "correct": 0}
        return {"evaluations": results, "models": self.state["models"]}


def main() -> None:
    data_dir = Path(os.environ.get("SUBVOCAL_DATA_DIR") or Path.home() / "Library/Application Support/dev.apexdeck.app/subvocal")
    store = Store(data_dir)
    # Signal readiness
    sys.stdout.write(json.dumps({"ready": True, "status": store.status()}) + "\n")
    sys.stdout.flush()

    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        req_id = None
        try:
            msg = json.loads(line)
            req_id = msg.get("reqId")
            op = msg.get("op")
            payload = msg.get("payload") or {}
            if op == "status":
                out = store.status()
            elif op == "save_sample":
                out = store.save_sample(payload)
            elif op == "update_sample":
                out = store.update_sample(payload)
            elif op == "train":
                out = store.train(payload)
            elif op == "predict":
                out = store.predict(payload)
            elif op == "evaluate_all":
                out = store.evaluate_all()
            else:
                raise ValueError(f"Unknown op: {op}")
            reply = {"reqId": req_id, "ok": True, "data": out}
        except Exception as exc:
            reply = {
                "reqId": req_id,
                "ok": False,
                "error": str(exc) or "Neural backend error",
                "detail": traceback.format_exc(limit=2),
            }
        sys.stdout.write(json.dumps(reply) + "\n")
        sys.stdout.flush()


if __name__ == "__main__":
    main()
