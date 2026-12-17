"""Transcribe, on the host, what Ghost said during each request.

The guest's speaker is recorded from outside the VM (`vm record`), and a
release build never logs what Ghost heard or said, so this is the rig's
only view of Ghost's words. Each request's window runs from the end of its
playback to the end of the next request's. Parakeet v3, the model Ghost itself uses, reads
each stretch of speech in the window. It also reads the rig's own request
files, so a synthesis fault is not mistaken for a hearing failure.

    uv run --project tools/oracle python -I listen.py RUN_DIR SPEECH_DIR MODEL_DIR
"""

import json
import sys
import wave
from pathlib import Path

RATE = 16000
FRAME = 480  # 30 ms
QUIET_GAP = 20  # frames of silence that end an utterance (0.6 s)


def pcm(path):
    import numpy as np
    import soxr

    with wave.open(str(path)) as f:
        rate, channels = f.getframerate(), f.getnchannels()
        data = np.frombuffer(f.readframes(f.getnframes()), "<i2").astype(np.float32) / 32768
    data = data.reshape(-1, channels).mean(axis=1)
    return soxr.resample(data, rate, RATE) if rate != RATE else data


def utterances(audio, floor=0.01):
    """Spans of sound louder than `floor`, in samples."""
    import numpy as np

    frames = len(audio) // FRAME
    loud = [
        float(np.sqrt(np.mean(audio[i * FRAME : (i + 1) * FRAME] ** 2))) > floor
        for i in range(frames)
    ]
    return [(a * FRAME, b * FRAME) for a, b in spans(loud)]


def spans(loud):
    """Runs of loud frames joined across pauses under QUIET_GAP; clicks dropped."""
    out, start, quiet = [], None, 0
    for i, on in enumerate([*loud, *[False] * QUIET_GAP]):
        if on:
            start = i if start is None else start
            quiet = 0
        elif start is not None:
            quiet += 1
            if quiet >= QUIET_GAP:
                end = i - quiet + 1
                if end - start >= 8:  # under a quarter second is a click
                    out.append((start, end))
                start, quiet = None, 0
    return out


def windows(rows, total, lengths):
    """Each request's window in samples.

    Ghost cannot answer a request before it has heard all of it, so a
    window runs from the end of this request's playback to the end of the
    next one's. A reply that starts while the next request plays still
    belongs to this one.
    """
    starts = [(r["name"], r["played"]) for r in rows if r.get("played") is not None]
    out = {}
    for i, (name, at) in enumerate(starts):
        if i + 1 < len(starts):
            following, then = starts[i + 1]
            end = then + lengths.get(following, 0)
        else:
            end = total / RATE
        out[name] = (int((at + lengths.get(name, 0)) * RATE), int(end * RATE))
    return out


def main(run, speech, model_dir):
    import onnx_asr
    import onnxruntime as ort

    options = ort.SessionOptions()
    options.intra_op_num_threads = 3
    model = onnx_asr.load_model("nemo-parakeet-tdt-0.6b-v3", model_dir, sess_options=options)
    read = lambda a: (model.recognize(a, sample_rate=RATE) or "").strip()  # noqa: E731
    rows = [
        json.loads(s)
        for f in ("results.jsonl", "real.jsonl")
        if (run / f).exists()
        for s in (run / f).read_text().splitlines()
    ]
    speaker = pcm(run / "speaker.wav")
    requests = {r["name"]: pcm(speech / f"{r['name']}.wav") for r in rows}
    lengths = {name: len(audio) / RATE for name, audio in requests.items()}
    said = {}
    for name, (a, b) in windows(rows, len(speaker), lengths).items():
        part = speaker[a:b]
        said[name] = [
            dict(at=round(s / RATE, 2), text=read(part[s:e])) for s, e in utterances(part)
        ]
    played = {name: read(audio) for name, audio in requests.items()}
    (run / "said.json").write_text(json.dumps(dict(said=said, played=played), indent=1))


if __name__ == "__main__":
    main(*map(Path, sys.argv[1:4]))
