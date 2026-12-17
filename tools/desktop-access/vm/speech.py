"""Render the requested words with the repository's locked Kokoro stack."""

import json
import wave
from pathlib import Path

import numpy as np

from wake_train.synth import _kokoro

root = Path.home() / "vm/ghost"
out = root / "speech"
out.mkdir(exist_ok=True)
model = _kokoro(root / "models")
here = Path(__file__).parent
plan = {
    **json.loads((here / "requests.json").read_text()),
    **json.loads((here / "real.json").read_text()),
}
for name, text in plan.items():
    audio, rate = model.create(text, voice="am_michael", speed=1, lang="en-us")
    end = np.flatnonzero(np.abs(audio) > 0.01)[-1] + 1
    pcm = np.clip(audio[:end] * 32767, -32768, 32767).astype("<i2")
    with wave.open(str(out / f"{name}.wav"), "wb") as f:
        f.setparams((1, 2, rate, 0, "NONE", ""))
        f.writeframes(bytes(rate) + pcm.tobytes())
