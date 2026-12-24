#!/bin/bash
# The sound the listener is trained and tested on, into the folder this script is in.
cd "$(dirname "$0")" && mkdir -p speech dev noise voices || exit 1
(curl -sfL https://www.openslr.org/resources/12/dev-clean.tar.gz | tar xz -C dev; echo "dev ${PIPESTATUS[*]}") &
(curl -sfL https://www.openslr.org/resources/12/train-clean-100.tar.gz | tar xz -C speech; echo "speech ${PIPESTATUS[*]}") &
(curl -sfL https://www.openslr.org/resources/17/musan.tar.gz | tar xz -C noise --exclude='*speech*'; echo "noise ${PIPESTATUS[*]}") &
H=https://huggingface.co/rhasspy/piper-voices/resolve/main/en
for v in en_US/libritts/high en_US/libritts_r/medium en_GB/vctk/medium en_US/l2arctic/medium en_US/arctic/medium; do
 n=$(echo $v | tr / -); curl -sfL -o voices/$n.onnx $H/$v/$n.onnx && curl -sfL -o voices/$n.onnx.json $H/$v/$n.onnx.json && curl -sfL -o voices/$n.card.md $H/$v/MODEL_CARD && echo "voice $n" || echo "voice $n FAILED"; done
wait
