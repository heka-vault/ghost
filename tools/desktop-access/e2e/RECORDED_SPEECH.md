# Running Desktop Scenarios with Recorded Human Speech

By default, `tools/desktop-access/e2e/run.sh` renders each scenario utterance
with Kokoro synthetic speech and feeds it into Parakeet. To test real microphone
speech instead (real pacing, room acoustics, breaths, and phrasing), point
`GHOST_E2E_AUDIO_DIR` at a private folder of WAV recordings outside the git
repository. Never commit personal voice recordings.

## 1. List the utterances you want to record

```bash
python3 tools/desktop-access/e2e/recorded_speech.py list --scenario ns-b1-search-shoes --scenario ns-a1-open-calculator
```

Each line prints the target relative WAV path and the utterance text:

```text
ns-b1-search-shoes/step-01.wav	Search for new shoes.
ns-a1-open-calculator/step-01.wav	Open the calculator.
```

For steps with multiple utterances in `say` (or `recover`), files are numbered
`step-01-01.wav`, `step-01-02.wav`, and `step-01-recover.wav` (or
`step-01-recover-01.wav`). You may also add an optional `manifest.json` in the
root of `GHOST_E2E_AUDIO_DIR`:

```json
{
  "steps": {
    "ns-b1-search-shoes/step-01": "takes/shoes-take2.wav"
  },
  "utterances": {
    "Open the calculator.": "takes/calc.wav"
  }
}
```

## 2. Record 16 kHz mono 16-bit PCM WAVs

Use PipeWire (`pw-record`) or ALSA (`arecord`). Speak naturally and press
`Ctrl+C` half a second after finishing:

```bash
AUDIO_DIR=~/ghost-voice-takes
mkdir -p "$AUDIO_DIR/ns-b1-search-shoes"
pw-record --rate=16000 --channels=1 --format=s16 "$AUDIO_DIR/ns-b1-search-shoes/step-01.wav"
# Or with ALSA:
# arecord -f S16_LE -r 16000 -c 1 "$AUDIO_DIR/ns-b1-search-shoes/step-01.wav"
```

Other sample rates (such as 44.1 kHz or 48 kHz) and stereo 16-bit PCM or 32-bit
float WAVs are also accepted and automatically mixed to mono and resampled to
16 kHz before entering Parakeet.

## 3. Validate the folder before running

```bash
python3 tools/desktop-access/e2e/recorded_speech.py check "$AUDIO_DIR" --scenario ns-b1-search-shoes
```

This checks that each WAV exists, is readable PCM, is at least 0.15 s long, and
is not silent. It never accesses your microphone.

## 4. Run the scenarios through the same recognition stage

```bash
GHOST_E2E_AUDIO_DIR="$AUDIO_DIR" \
  tools/desktop-access/e2e/run.sh /path/to/compositor-prefix --release --scenarios ns-b1-search-shoes
```

- Set `GHOST_E2E_AUDIO_REQUIRED=1` to fail immediately if any utterance is
  missing a WAV instead of falling back to Kokoro for unrecorded lines.
- Each attempt is tagged with `"audio_source": "recorded"` (or `"synthetic"`
  when falling back) and `"audio_files"`.
- `score.py` appends a **Speech recognition (recorded)** section to the
  scorecard with mean word recall and a **Said vs Heard** table so recognition
  errors are visible separately from desktop action errors.
