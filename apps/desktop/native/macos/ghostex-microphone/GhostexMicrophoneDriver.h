// SPDX-License-Identifier: MIT
//
// Shared identifiers and constants for the Ghostex Microphone CoreAudio
// AudioServerPlugIn driver.

#ifndef GHOSTEX_MICROPHONE_DRIVER_H
#define GHOSTEX_MICROPHONE_DRIVER_H

#include <CoreAudio/AudioServerPlugIn.h>

#define GHOSTEX_MIC_DRIVER_BUNDLE_ID "com.madda.ghostex.microphone.driver"
#define GHOSTEX_MIC_DRIVER_FACTORY_UUID "EDC1754A-9FF3-406E-B56C-1B99BBBF94A6"
#define GHOSTEX_MIC_DRIVER_INSTALL_PATH "/Library/Audio/Plug-Ins/HAL/GhostexMicrophone.driver"

#define GHOSTEX_MIC_MANUFACTURER "Ghostex"
#define GHOSTEX_MIC_DEVICE_NAME "Ghostex Microphone"
#define GHOSTEX_MIC_DEVICE_UID "com.madda.ghostex.microphone"
#define GHOSTEX_MIC_MODEL_UID "com.madda.ghostex.microphone.model"

#define GHOSTEX_MIC_SINK_NAME "Ghostex Microphone (Internal Sink)"
#define GHOSTEX_MIC_SINK_UID "com.madda.ghostex.microphone.sink"
#define GHOSTEX_MIC_SINK_MODEL_UID "com.madda.ghostex.microphone.sink.model"

// The visible microphone arrives this long after the plug-in loads (GhostexInitialize in driver.c):
// past the moment Core Audio's clients are back after a restart, well inside gxserver's 10 s wait.
#define GHOSTEX_MIC_ARRIVAL_DELAY_MS 3000u

#define GHOSTEX_MIC_SAMPLE_RATE 48000.0
#define GHOSTEX_MIC_CHANNELS 1u
#define GHOSTEX_MIC_BITS_PER_CHANNEL 32u
#define GHOSTEX_MIC_BYTES_PER_FRAME 4u
#define GHOSTEX_MIC_ZERO_TIMESTAMP_PERIOD 4800u
#define GHOSTEX_MIC_SAFETY_OFFSET 64u

// Power-of-two capacity in mono float32 frames (16384 frames = ~341.3 ms at 48 kHz).
#define GHOSTEX_MIC_RING_CAPACITY 16384u
#define GHOSTEX_MIC_RING_MASK (GHOSTEX_MIC_RING_CAPACITY - 1u)

// Maximum buffered frames above the startup reserve before skipping forward so
// end-to-end driver ring latency stays bounded under ~20 ms.
#define GHOSTEX_MIC_MAX_RING_LATENCY_FRAMES 960u
// Short linear fade-out length on underrun or sink stop (~0.67 ms) to avoid clicks.
#define GHOSTEX_MIC_FADE_FRAMES 32u

#endif // GHOSTEX_MICROPHONE_DRIVER_H
