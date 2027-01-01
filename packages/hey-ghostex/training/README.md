# Training the "Hey Ghostex" listener

The listener's weights are in `../model/hey-ghostex.bin`. These scripts made them. Nobody's own voice was recorded: every "Hey Ghostex" is a synthetic voice.

1. `get.sh` in an empty `dl/` folder downloads the sound: LibriSpeech (speech, CC BY 4.0), MUSAN (noise and music, Creative Commons and public domain) and the Piper voices.
2. In a `train/` folder beside it, with these scripts: `gen.py train`, `gen.py train2`, `gen.py test`, `gen.py accent` speak the name and phrases that sound like it (an hour or two on the processor).
3. `train.py hey 18` trains for 18 minutes on a graphics card with 4 GB free, and `train.py hey2 16 hey.pt` goes on from it. Both print how often the listener hears voices it never met, and how often it is wrong in hours of talk and noise. The weights here come from two such rounds: the first without `train2`, the second with it.
4. `export.py hey2.pt ../model/hey-ghostex.bin <check folder>` writes the weights. `cargo run --release --example scores -- <check folder>` in the crate shows that the Rust listener scores the same sounds the same way.

Needs Python with torch, numpy, scipy, soundfile, piper-tts and onnxruntime.

Training voices: LibriTTS, LibriTTS-R and VCTK (all CC BY 4.0). The L2-ARCTIC and ARCTIC voices only test accents: L2-ARCTIC is for non-commercial use, so it must never go into training.

Measured on 24 December 2026 at the default threshold (0.4), on sound that was not trained on: 98 to 99 of 100 names from new voices, 85 of 100 with a strong foreign accent, and 49 mistaken wake-ups in 5.4 hours of speech and 3.7 hours of noise and music. Hex turned all 49 down. Together with Hex's check, 91 of 100 new voices and 62 of 100 with a strong accent get through at the first try, before setup has learned how Hex writes that voice, and 15 of 690 phrases made to sound like the name do too. Voices of other languages (Piper's French, German, Spanish and so on) were tried for training and left out: speech to text can't read their "Hey Ghostex" either.
