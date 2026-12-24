// SPDX-License-Identifier: MIT
//
// Internal lock-free ring buffer interface shared between ring.c and driver.c.

#ifndef GHOSTEX_MICROPHONE_RING_H
#define GHOSTEX_MICROPHONE_RING_H

#include "GhostexMicrophoneDriver.h"

#include <stdbool.h>
#include <stdint.h>

void GhostexRingInit(void);
void GhostexRingBeginSinkSession(void);
void GhostexRingAcquireReader(UInt32 inClientID);
void GhostexRingReleaseReader(UInt32 inClientID);
void GhostexRingWrite(const float *src, uint32_t frameCount);
void GhostexRingRead(
    UInt32 inClientID,
    const AudioServerPlugInIOCycleInfo *inIOCycleInfo,
    bool active,
    float *dst,
    uint32_t frameCount
);

#endif // GHOSTEX_MICROPHONE_RING_H
