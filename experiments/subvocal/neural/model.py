"""From-scratch dual-stream neural architecture for silent lipreading.

Trained exclusively from the user's local recordings (zero pretrained weights).
Designed specifically for minor and medium silent lip movements by combining:
  1. Visual stream: 88x88 mouth crop + amplified frame-to-frame motion +
     amplified displacement from the resting mouth frame.
  2. Geometric stream: 46 head-normalized lip landmarks + resting-baseline
     deltas + velocity + acceleration.
  3. Temporal backbone: 2-layer Bidirectional GRU + masked attention pooling +
     temperature-scaled cosine classifier head.
"""

from __future__ import annotations

import math
import time
from typing import Any

import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

SHAPE_LENGTH = 92  # 46 (x, y) lip contour points
MAX_SEQ_FRAMES = 64  # Cap sequence steps for fast MPS training & inference


def pick_device() -> torch.device:
    if torch.backends.mps.is_available():
        return torch.device("mps")
    return torch.device("cpu")


def resample_indices(length: int, target: int) -> np.ndarray:
    if length <= target:
        return np.arange(length, dtype=np.int64)
    return np.linspace(0, length - 1, num=target).round().astype(np.int64)


def prepare_visual(pixels: np.ndarray, augment: bool = False) -> torch.Tensor:
    """Convert (T, 88, 88) uint8 mouth crops into (T, 3, 88, 88) float32 tensor.

    Channels:
      0: per-take standardized mouth luminance
      1: amplified frame-to-frame velocity (highlights tiny lip twitches)
      2: amplified delta from resting start frames (highlights subtle posture)
    """
    arr = pixels.astype(np.float32) / 255.0
    if arr.shape[0] > MAX_SEQ_FRAMES:
        arr = arr[resample_indices(arr.shape[0], MAX_SEQ_FRAMES)]

    if augment and arr.shape[0] >= 8:
        # Mild temporal speed jitter (0.90x - 1.10x)
        scale = float(np.random.uniform(0.90, 1.10))
        new_len = max(6, min(MAX_SEQ_FRAMES, int(round(arr.shape[0] * scale))))
        arr = arr[resample_indices(arr.shape[0], new_len)]
        # Mild spatial shift (+-3 px) to tolerate small tracking jitter
        dy = int(np.random.randint(-3, 4))
        dx = int(np.random.randint(-3, 4))
        if dy or dx:
            arr = np.roll(arr, shift=(dy, dx), axis=(1, 2))
        # Mild brightness / contrast jitter
        gain = float(np.random.uniform(0.88, 1.12))
        bias = float(np.random.uniform(-0.06, 0.06))
        arr = np.clip(arr * gain + bias, 0.0, 1.0)

    mean = float(arr.mean())
    std = max(float(arr.std()), 0.05)
    norm = (arr - mean) / std

    vel = np.zeros_like(norm)
    if norm.shape[0] > 1:
        vel[1:] = np.clip((norm[1:] - norm[:-1]) * 4.0, -5.0, 5.0)

    rest = norm[: min(3, norm.shape[0])].mean(axis=0, keepdims=True)
    delta = np.clip((norm - rest) * 3.0, -5.0, 5.0)

    stacked = np.stack([norm, vel, delta], axis=1)  # (T, 3, 88, 88)
    return torch.from_numpy(stacked)


def prepare_shapes(shapes: np.ndarray, augment: bool = False) -> torch.Tensor:
    """Convert (T, 92) lip-contour sequence into (T, 368) motion-amplified tensor.

    Features per point:
      - centered coordinate (s_t - mean_t)
      - amplified delta from resting baseline (s_t - s_rest) * 8
      - amplified velocity (s_t - s_{t-1}) * 12
      - amplified acceleration (v_t - v_{t-1}) * 12
    """
    arr = shapes.astype(np.float32)
    if arr.shape[0] > MAX_SEQ_FRAMES:
        arr = arr[resample_indices(arr.shape[0], MAX_SEQ_FRAMES)]

    if augment and arr.shape[0] >= 8:
        scale = float(np.random.uniform(0.90, 1.10))
        new_len = max(6, min(MAX_SEQ_FRAMES, int(round(arr.shape[0] * scale))))
        arr = arr[resample_indices(arr.shape[0], new_len)]
        # Small isotropic scale + subtle Gaussian noise
        arr = arr * float(np.random.uniform(0.96, 1.04))
        arr = arr + np.random.normal(0.0, 0.0012, size=arr.shape).astype(np.float32)

    centered = arr - arr.mean(axis=0, keepdims=True)
    rest = arr[: min(3, arr.shape[0])].mean(axis=0, keepdims=True)
    rest_delta = np.clip((arr - rest) * 8.0, -5.0, 5.0)

    vel = np.zeros_like(arr)
    if arr.shape[0] > 1:
        vel[1:] = np.clip((arr[1:] - arr[:-1]) * 12.0, -5.0, 5.0)

    acc = np.zeros_like(arr)
    if arr.shape[0] > 2:
        acc[2:] = np.clip((vel[2:] - vel[1:-1]), -5.0, 5.0)

    feat = np.concatenate([centered * 4.0, rest_delta, vel, acc], axis=1)  # (T, 368)
    return torch.from_numpy(feat)


class VisualStream(nn.Module):
    def __init__(self, out_dim: int = 96):
        super().__init__()
        self.net = nn.Sequential(
            nn.Conv2d(3, 24, kernel_size=5, stride=2, padding=2, bias=False),
            nn.GroupNorm(4, 24),
            nn.SiLU(),
            nn.Conv2d(24, 48, kernel_size=3, stride=2, padding=1, bias=False),
            nn.GroupNorm(8, 48),
            nn.SiLU(),
            nn.Conv2d(48, 64, kernel_size=3, stride=2, padding=1, bias=False),
            nn.GroupNorm(8, 64),
            nn.SiLU(),
            nn.Conv2d(64, 96, kernel_size=3, stride=2, padding=1, bias=False),
            nn.GroupNorm(8, 96),
            nn.SiLU(),
            nn.AdaptiveAvgPool2d((2, 2)),
        )
        self.proj = nn.Sequential(
            nn.Linear(96 * 4, out_dim),
            nn.LayerNorm(out_dim),
            nn.SiLU(),
        )

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        # x: (B, T, 3, 88, 88)
        b, t, c, h, w = x.shape
        y = self.net(x.reshape(b * t, c, h, w))
        y = y.reshape(b, t, -1)
        return self.proj(y)


class LipStream(nn.Module):
    def __init__(self, in_dim: int = SHAPE_LENGTH * 4, out_dim: int = 96):
        super().__init__()
        self.in_proj = nn.Sequential(
            nn.Linear(in_dim, 128),
            nn.LayerNorm(128),
            nn.SiLU(),
            nn.Dropout(0.15),
        )
        self.temporal = nn.Conv1d(128, 128, kernel_size=3, padding=1, groups=4)
        self.temporal_norm = nn.LayerNorm(128)
        self.out_proj = nn.Sequential(
            nn.Linear(128, out_dim),
            nn.LayerNorm(out_dim),
            nn.SiLU(),
        )

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        # x: (B, T, 368)
        h = self.in_proj(x)
        # Temporal conv over (B, C, T)
        t_out = self.temporal(h.transpose(1, 2)).transpose(1, 2)
        h = F.silu(self.temporal_norm(h + t_out))
        return self.out_proj(h)


class SubvocalNet(nn.Module):
    """Dual-stream neural sequence model trained completely from scratch."""

    def __init__(self, num_classes: int, mode: str = "combined"):
        super().__init__()
        if mode not in ("combined", "image", "shape"):
            raise ValueError(f"Unsupported mode: {mode}")
        self.mode = mode
        self.num_classes = num_classes
        self.visual = VisualStream(96) if mode in ("combined", "image") else None
        self.lips = LipStream(SHAPE_LENGTH * 4, 96) if mode in ("combined", "shape") else None
        fused_in = 192 if mode == "combined" else 96
        self.fuse = nn.Sequential(
            nn.Linear(fused_in, 128),
            nn.LayerNorm(128),
            nn.SiLU(),
        )
        self.rnn = nn.GRU(
            input_size=128,
            hidden_size=96,
            num_layers=2,
            batch_first=True,
            bidirectional=True,
            dropout=0.15,
        )
        self.attn = nn.Sequential(
            nn.Linear(192, 64),
            nn.Tanh(),
            nn.Linear(64, 1),
        )
        self.embed_norm = nn.LayerNorm(192)
        self.dropout = nn.Dropout(0.25)
        self.prototypes = nn.Parameter(torch.empty(num_classes, 192))
        nn.init.xavier_uniform_(self.prototypes)
        self.logit_scale = nn.Parameter(torch.tensor(math.log(10.0)))

    def forward(
        self,
        visual: torch.Tensor | None,
        shapes: torch.Tensor | None,
        lengths: torch.Tensor,
    ) -> torch.Tensor:
        parts = []
        if self.visual is not None:
            parts.append(self.visual(visual))
        if self.lips is not None:
            parts.append(self.lips(shapes))
        h = self.fuse(torch.cat(parts, dim=-1) if len(parts) > 1 else parts[0])
        seq, _ = self.rnn(h)  # (B, T, 192)

        max_t = seq.shape[1]
        mask = torch.arange(max_t, device=seq.device).unsqueeze(0) < lengths.unsqueeze(1)
        scores = self.attn(seq).squeeze(-1)
        scores = scores.masked_fill(~mask, -1e4)
        weights = torch.softmax(scores, dim=-1).unsqueeze(-1)
        pooled = (seq * weights).sum(dim=1)  # (B, 192)

        emb = self.dropout(self.embed_norm(pooled))
        emb = F.normalize(emb, dim=-1)
        proto = F.normalize(self.prototypes, dim=-1)
        scale = self.logit_scale.exp().clamp(max=30.0)
        return scale * (emb @ proto.t())


def collate_takes(
    takes: list[dict[str, Any]],
    mode: str,
    augment: bool,
    device: torch.device,
) -> tuple[torch.Tensor | None, torch.Tensor | None, torch.Tensor, torch.Tensor]:
    vis_list, lip_list, lengths, labels = [], [], [], []
    for item in takes:
        v = prepare_visual(item["pixels"], augment=augment) if mode in ("combined", "image") else None
        s = prepare_shapes(item["shapes"], augment=augment) if mode in ("combined", "shape") else None
        # Keep visual and lip lengths aligned after independent speed jitter
        if v is not None and s is not None and v.shape[0] != s.shape[0]:
            t = min(v.shape[0], s.shape[0])
            v = v[resample_indices(v.shape[0], t)]
            s = s[resample_indices(s.shape[0], t)]
        t_len = v.shape[0] if v is not None else s.shape[0]
        lengths.append(t_len)
        if v is not None:
            vis_list.append(v)
        if s is not None:
            lip_list.append(s)
        labels.append(item.get("y", 0))

    max_t = max(lengths)
    vis_batch = None
    if vis_list:
        vis_batch = torch.zeros((len(takes), max_t, 3, 88, 88), dtype=torch.float32)
        for i, v in enumerate(vis_list):
            vis_batch[i, : v.shape[0]] = v
        vis_batch = vis_batch.to(device)

    lip_batch = None
    if lip_list:
        lip_batch = torch.zeros((len(takes), max_t, SHAPE_LENGTH * 4), dtype=torch.float32)
        for i, s in enumerate(lip_list):
            lip_batch[i, : s.shape[0]] = s
        lip_batch = lip_batch.to(device)

    return (
        vis_batch,
        lip_batch,
        torch.tensor(lengths, dtype=torch.long, device=device),
        torch.tensor(labels, dtype=torch.long, device=device),
    )


def train_subvocal(
    takes: list[dict[str, Any]],
    labels: list[str],
    mode: str = "combined",
    max_epochs: int = 55,
) -> tuple[SubvocalNet, dict[str, Any]]:
    """Train SubvocalNet from scratch on local takes (strictly non-test)."""
    started = time.perf_counter()
    device = pick_device()
    torch.manual_seed(42)
    np.random.seed(42)

    label_to_idx = {label: i for i, label in enumerate(labels)}
    indexed = [{**t, "y": label_to_idx[t["label"]]} for t in takes]

    counts = np.bincount([t["y"] for t in indexed], minlength=len(labels)).astype(np.float32)
    class_weights = counts.sum() / np.maximum(counts * len(labels), 1.0)
    weight_tensor = torch.from_numpy(class_weights).to(device)

    model = SubvocalNet(num_classes=len(labels), mode=mode).to(device)
    optimizer = torch.optim.AdamW(model.parameters(), lr=1.8e-3, weight_decay=1e-2)
    epochs = max(25, min(max_epochs, 70 - len(indexed) // 6))
    scheduler = torch.optim.lr_scheduler.CosineAnnealingLR(optimizer, T_max=epochs, eta_min=1e-4)
    criterion = nn.CrossEntropyLoss(weight=weight_tensor, label_smoothing=0.05)

    batch_size = min(16, max(4, len(indexed)))
    final_loss = 0.0
    ran_epochs = 0

    model.train()
    for epoch in range(epochs):
        ran_epochs = epoch + 1
        perm = np.random.permutation(len(indexed))
        epoch_loss = 0.0
        batches = 0
        for start in range(0, len(indexed), batch_size):
            chunk = [indexed[i] for i in perm[start : start + batch_size]]
            vis, lip, lengths, targets = collate_takes(chunk, mode, augment=True, device=device)
            optimizer.zero_grad(set_to_none=True)
            logits = model(vis, lip, lengths)
            loss = criterion(logits, targets)
            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            optimizer.step()
            epoch_loss += float(loss.item())
            batches += 1
        scheduler.step()
        final_loss = epoch_loss / max(1, batches)
        if epoch >= 18 and final_loss < 0.09:
            break

    # Measure clean training fit accuracy (no augmentation)
    model.eval()
    correct = 0
    with torch.no_grad():
        for start in range(0, len(indexed), batch_size):
            chunk = indexed[start : start + batch_size]
            vis, lip, lengths, targets = collate_takes(chunk, mode, augment=False, device=device)
            preds = model(vis, lip, lengths).argmax(dim=-1)
            correct += int((preds == targets).sum().item())

    duration_ms = int(round((time.perf_counter() - started) * 1000))
    params = sum(p.numel() for p in model.parameters())
    meta = {
        "architecture": "SubvocalNet-DualStream-BiGRU",
        "device": device.type,
        "torchVersion": torch.__version__,
        "epochs": ran_epochs,
        "finalLoss": round(final_loss, 4),
        "trainAccuracy": round(correct / max(1, len(indexed)), 4),
        "parameters": params,
        "durationMs": duration_ms,
    }
    return model, meta


def predict_take(
    model: SubvocalNet,
    labels: list[str],
    take: dict[str, Any],
    device: torch.device | None = None,
) -> dict[str, Any]:
    """Run inference on one take, abstaining when confidence or margin is low."""
    started = time.perf_counter()
    dev = device or next(model.parameters()).device
    model.eval()
    with torch.no_grad():
        vis, lip, lengths, _ = collate_takes([take], model.mode, augment=False, device=dev)
        logits = model(vis, lip, lengths)[0]
        probs = torch.softmax(logits, dim=-1).cpu().numpy()

    order = np.argsort(-probs)
    best = int(order[0])
    second = int(order[1]) if len(order) > 1 else best
    confidence = float(probs[best])
    margin = float(probs[best] - probs[second]) if len(order) > 1 else confidence
    raw_label = labels[best]
    abstain = confidence < 0.42 or margin < 0.12
    top3 = [
        {"label": labels[int(i)], "score": round(float(probs[int(i)]), 4)}
        for i in order[:3]
    ]
    return {
        "label": "" if abstain else raw_label,
        "rawLabel": raw_label,
        "confidence": round(confidence, 4),
        "margin": round(margin, 4),
        "top3": top3,
        "latencyMs": int(round((time.perf_counter() - started) * 1000)),
        "device": dev.type,
    }
