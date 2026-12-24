// SPDX-License-Identifier: MIT
//
// ring.c
// Lock-free single-producer / multi-consumer timestamped audio ring buffer for
// GhostexMicrophone.driver. WriteMix is the sole writer; each CoreAudio input
// client reads non-destructively via its own slot anchored to mInputTime.mSampleTime.

#include "ring.h"

#include <math.h>
#include <stdatomic.h>
#include <stddef.h>
#include <string.h>

enum {
    kGhostexMaxReaders = 64,
    // Safety margin (frames, ~1.33 ms at 48 kHz) added on top of (listenerBlock + senderBlock)
    // when anchoring a CoreAudio timestamped reader so phase offset and scheduling jitter never
    // chop incoming voice.
    kGhostexTimestampReserveMarginFrames = 64u,
};

typedef struct {
    // 0 = free, 1 = active, 2 = claiming
    _Atomic uint32_t state;
    _Atomic uint32_t clientID;
    _Atomic uint64_t sinkGeneration;
    _Atomic uint64_t anchorRingPos;
    _Atomic uint64_t anchorSampleTimeBits;
    _Atomic uint64_t resumeWritePos;
    _Atomic uint32_t hasAnchorSampleTime;
    _Atomic uint32_t lastOutputSampleBits;
} GhostexReaderSlot;

static float gRingBuffer[GHOSTEX_MIC_RING_CAPACITY];
static _Atomic uint64_t gRingWritePos = 0;
static _Atomic uint64_t gSinkStartWritePos = 0;
static _Atomic uint64_t gSinkGeneration = 1;
static _Atomic uint32_t gLastWriteFrames = 256u;
static GhostexReaderSlot gReaderSlots[kGhostexMaxReaders];

static Float64 GhostexLoadF64(const _Atomic uint64_t *bitsAtom) {
    uint64_t bits = atomic_load_explicit(bitsAtom, memory_order_relaxed);
    Float64 value = 0.0;
    memcpy(&value, &bits, sizeof(value));
    return value;
}

static void GhostexStoreF64(_Atomic uint64_t *bitsAtom, Float64 value) {
    uint64_t bits = 0;
    memcpy(&bits, &value, sizeof(bits));
    atomic_store_explicit(bitsAtom, bits, memory_order_relaxed);
}

static float GhostexLoadF32(const _Atomic uint32_t *bitsAtom) {
    uint32_t bits = atomic_load_explicit(bitsAtom, memory_order_relaxed);
    float value = 0.0f;
    memcpy(&value, &bits, sizeof(value));
    return value;
}

static void GhostexStoreF32(_Atomic uint32_t *bitsAtom, float value) {
    uint32_t bits = 0;
    memcpy(&bits, &value, sizeof(bits));
    atomic_store_explicit(bitsAtom, bits, memory_order_relaxed);
}

void GhostexRingInit(void) {
    atomic_store_explicit(&gRingWritePos, 0, memory_order_release);
    atomic_store_explicit(&gSinkStartWritePos, 0, memory_order_release);
    atomic_store_explicit(&gSinkGeneration, 1, memory_order_release);
    atomic_store_explicit(&gLastWriteFrames, 256u, memory_order_release);
    for (uint32_t i = 0; i < kGhostexMaxReaders; ++i) {
        atomic_store_explicit(&gReaderSlots[i].state, 0, memory_order_relaxed);
        atomic_store_explicit(&gReaderSlots[i].clientID, 0, memory_order_relaxed);
        atomic_store_explicit(&gReaderSlots[i].sinkGeneration, 0, memory_order_relaxed);
        atomic_store_explicit(&gReaderSlots[i].anchorRingPos, 0, memory_order_relaxed);
        atomic_store_explicit(&gReaderSlots[i].anchorSampleTimeBits, 0, memory_order_relaxed);
        atomic_store_explicit(&gReaderSlots[i].resumeWritePos, 0, memory_order_relaxed);
        atomic_store_explicit(&gReaderSlots[i].hasAnchorSampleTime, 0, memory_order_relaxed);
        atomic_store_explicit(&gReaderSlots[i].lastOutputSampleBits, 0, memory_order_relaxed);
    }
    memset(gRingBuffer, 0, sizeof(gRingBuffer));
}

void GhostexRingBeginSinkSession(void) {
    atomic_store_explicit(
        &gSinkStartWritePos,
        atomic_load_explicit(&gRingWritePos, memory_order_acquire),
        memory_order_release
    );
    atomic_store_explicit(&gLastWriteFrames, 256u, memory_order_release);
    atomic_fetch_add_explicit(&gSinkGeneration, 1, memory_order_acq_rel);
}

static GhostexReaderSlot *GhostexFindOrAcquireSlot(UInt32 inClientID) {
    for (uint32_t i = 0; i < kGhostexMaxReaders; ++i) {
        if (atomic_load_explicit(&gReaderSlots[i].state, memory_order_acquire) == 1u &&
            atomic_load_explicit(&gReaderSlots[i].clientID, memory_order_relaxed) == inClientID) {
            return &gReaderSlots[i];
        }
    }
    for (uint32_t i = 0; i < kGhostexMaxReaders; ++i) {
        uint32_t expected = 0u;
        if (atomic_compare_exchange_strong_explicit(
                &gReaderSlots[i].state,
                &expected,
                2u,
                memory_order_acq_rel,
                memory_order_relaxed)) {
            atomic_store_explicit(&gReaderSlots[i].clientID, inClientID, memory_order_relaxed);
            atomic_store_explicit(&gReaderSlots[i].sinkGeneration, 0, memory_order_relaxed);
            atomic_store_explicit(&gReaderSlots[i].anchorRingPos, 0, memory_order_relaxed);
            atomic_store_explicit(&gReaderSlots[i].anchorSampleTimeBits, 0, memory_order_relaxed);
            atomic_store_explicit(&gReaderSlots[i].resumeWritePos, 0, memory_order_relaxed);
            atomic_store_explicit(&gReaderSlots[i].hasAnchorSampleTime, 0, memory_order_relaxed);
            atomic_store_explicit(&gReaderSlots[i].lastOutputSampleBits, 0, memory_order_relaxed);
            atomic_store_explicit(&gReaderSlots[i].state, 1u, memory_order_release);
            return &gReaderSlots[i];
        }
    }
    return NULL;
}

void GhostexRingAcquireReader(UInt32 inClientID) {
    (void)GhostexFindOrAcquireSlot(inClientID);
}

void GhostexRingReleaseReader(UInt32 inClientID) {
    for (uint32_t i = 0; i < kGhostexMaxReaders; ++i) {
        if (atomic_load_explicit(&gReaderSlots[i].state, memory_order_acquire) == 1u &&
            atomic_load_explicit(&gReaderSlots[i].clientID, memory_order_relaxed) == inClientID) {
            atomic_store_explicit(&gReaderSlots[i].state, 0u, memory_order_release);
            return;
        }
    }
}

void GhostexRingWrite(const float *src, uint32_t frameCount) {
    uint64_t writePos = atomic_load_explicit(&gRingWritePos, memory_order_relaxed);

    // If a burst exceeds the entire ring capacity, keep only the newest samples.
    if (frameCount > GHOSTEX_MIC_RING_CAPACITY) {
        src += frameCount - GHOSTEX_MIC_RING_CAPACITY;
        frameCount = GHOSTEX_MIC_RING_CAPACITY;
    }

    uint32_t startIdx = (uint32_t)(writePos & GHOSTEX_MIC_RING_MASK);
    uint32_t firstPart = GHOSTEX_MIC_RING_CAPACITY - startIdx;
    if (firstPart >= frameCount) {
        memcpy(&gRingBuffer[startIdx], src, (size_t)frameCount * sizeof(float));
    } else {
        memcpy(&gRingBuffer[startIdx], src, (size_t)firstPart * sizeof(float));
        memcpy(&gRingBuffer[0], src + firstPart, (size_t)(frameCount - firstPart) * sizeof(float));
    }

    atomic_store_explicit(&gLastWriteFrames, frameCount, memory_order_release);
    atomic_store_explicit(&gRingWritePos, writePos + frameCount, memory_order_release);
}

static void GhostexFadeOutSlot(GhostexReaderSlot *slot, float *dst, uint32_t frameCount) {
    float last = (slot != NULL) ? GhostexLoadF32(&slot->lastOutputSampleBits) : 0.0f;
    if (last == 0.0f || frameCount == 0) {
        memset(dst, 0, (size_t)frameCount * sizeof(float));
        if (slot != NULL) {
            GhostexStoreF32(&slot->lastOutputSampleBits, 0.0f);
        }
        return;
    }
    uint32_t fade = frameCount < GHOSTEX_MIC_FADE_FRAMES ? frameCount : GHOSTEX_MIC_FADE_FRAMES;
    for (uint32_t i = 0; i < fade; ++i) {
        float gain = (float)(fade - 1u - i) / (float)fade;
        dst[i] = last * gain;
    }
    if (fade < frameCount) {
        memset(dst + fade, 0, (size_t)(frameCount - fade) * sizeof(float));
    }
    if (slot != NULL) {
        GhostexStoreF32(&slot->lastOutputSampleBits, 0.0f);
    }
}

static void GhostexCopyRingFrames(float *dst, uint64_t readPos, uint32_t count) {
    uint32_t startIdx = (uint32_t)(readPos & GHOSTEX_MIC_RING_MASK);
    uint32_t firstPart = GHOSTEX_MIC_RING_CAPACITY - startIdx;
    if (firstPart >= count) {
        memcpy(dst, &gRingBuffer[startIdx], (size_t)count * sizeof(float));
    } else {
        memcpy(dst, &gRingBuffer[startIdx], (size_t)firstPart * sizeof(float));
        memcpy(dst + firstPart, &gRingBuffer[0], (size_t)(count - firstPart) * sizeof(float));
    }
}

void GhostexRingRead(
    UInt32 inClientID,
    const AudioServerPlugInIOCycleInfo *inIOCycleInfo,
    bool active,
    float *dst,
    uint32_t frameCount
) {
    uint64_t writePos = atomic_load_explicit(&gRingWritePos, memory_order_acquire);
    uint64_t sinkStartPos = atomic_load_explicit(&gSinkStartWritePos, memory_order_acquire);
    uint64_t sinkGen = atomic_load_explicit(&gSinkGeneration, memory_order_acquire);
    GhostexReaderSlot *slot = GhostexFindOrAcquireSlot(inClientID);

    if (!active) {
        if (slot != NULL) {
            atomic_store_explicit(&slot->sinkGeneration, sinkGen, memory_order_relaxed);
            atomic_store_explicit(&slot->hasAnchorSampleTime, 0u, memory_order_relaxed);
            atomic_store_explicit(&slot->resumeWritePos, writePos, memory_order_relaxed);
        }
        GhostexFadeOutSlot(slot, dst, frameCount);
        return;
    }

    uint64_t sessionWritten = (writePos >= sinkStartPos) ? (writePos - sinkStartPos) : 0;
    uint32_t senderBlock = atomic_load_explicit(&gLastWriteFrames, memory_order_acquire);
    if (senderBlock < 256u) {
        senderBlock = 256u;
    }

    // Reserve behind writePos before a timestamped CoreAudio client anchors: covers one listener
    // block + one sender write cadence + jitter margin so any phase offset streams cleanly.
    uint64_t startReserve = (uint64_t)frameCount + (uint64_t)senderBlock +
                            (uint64_t)kGhostexTimestampReserveMarginFrames;
    if (startReserve > GHOSTEX_MIC_RING_CAPACITY / 2u) {
        startReserve = GHOSTEX_MIC_RING_CAPACITY / 2u;
    }

    uint64_t tsMaxAllowed = startReserve + (uint64_t)senderBlock +
                            (uint64_t)GHOSTEX_MIC_MAX_RING_LATENCY_FRAMES;
    if (tsMaxAllowed > (GHOSTEX_MIC_RING_CAPACITY * 3u) / 4u) {
        tsMaxAllowed = (GHOSTEX_MIC_RING_CAPACITY * 3u) / 4u;
    }

    bool hasSampleTime = (inIOCycleInfo != NULL) &&
                         ((inIOCycleInfo->mInputTime.mFlags & kAudioTimeStampSampleTimeValid) != 0);

    uint64_t readPos = sinkStartPos;
    if (slot == NULL) {
        // Fallback when more than kGhostexMaxReaders clients exist simultaneously.
        readPos = (sessionWritten >= frameCount) ? (writePos - frameCount) : sinkStartPos;
    } else if (!hasSampleTime) {
        GhostexFadeOutSlot(slot, dst, frameCount);
        return;
    } else {
        Float64 inputSampleTime = inIOCycleInfo->mInputTime.mSampleTime;
        if (atomic_load_explicit(&slot->sinkGeneration, memory_order_relaxed) != sinkGen) {
            atomic_store_explicit(&slot->sinkGeneration, sinkGen, memory_order_relaxed);
            atomic_store_explicit(&slot->hasAnchorSampleTime, 0u, memory_order_relaxed);
            atomic_store_explicit(&slot->resumeWritePos, sinkStartPos + startReserve, memory_order_relaxed);
        }

        if (atomic_load_explicit(&slot->hasAnchorSampleTime, memory_order_relaxed) == 0u) {
            uint64_t resumeAt = atomic_load_explicit(&slot->resumeWritePos, memory_order_relaxed);
            uint64_t minReady = sinkStartPos + startReserve;
            if (resumeAt < minReady) {
                resumeAt = minReady;
            }
            if (writePos < resumeAt) {
                // Preroll silence while the sender fills the initial reserve (or recovers after
                // an underrun pause): never replay stale samples.
                GhostexFadeOutSlot(slot, dst, frameCount);
                return;
            }
            readPos = writePos - startReserve;
            if (readPos < sinkStartPos) {
                readPos = sinkStartPos;
            }
            atomic_store_explicit(&slot->anchorRingPos, readPos, memory_order_relaxed);
            GhostexStoreF64(&slot->anchorSampleTimeBits, inputSampleTime);
            atomic_store_explicit(&slot->hasAnchorSampleTime, 1u, memory_order_relaxed);
        } else {
            Float64 anchorSt = GhostexLoadF64(&slot->anchorSampleTimeBits);
            uint64_t anchorRp = atomic_load_explicit(&slot->anchorRingPos, memory_order_relaxed);
            int64_t delta = (int64_t)llround(inputSampleTime - anchorSt);
            if (delta >= 0) {
                readPos = anchorRp + (uint64_t)delta;
            } else if ((uint64_t)(-delta) <= anchorRp) {
                readPos = anchorRp - (uint64_t)(-delta);
            } else {
                readPos = sinkStartPos;
            }
            if (readPos < sinkStartPos) {
                readPos = sinkStartPos;
            }
            if (readPos > writePos) {
                readPos = writePos;
            } else if ((writePos - readPos) > tsMaxAllowed) {
                readPos = (sessionWritten >= startReserve) ? (writePos - startReserve) : sinkStartPos;
                atomic_store_explicit(&slot->anchorRingPos, readPos, memory_order_relaxed);
                GhostexStoreF64(&slot->anchorSampleTimeBits, inputSampleTime);
            }
        }
    }

    uint64_t available = (writePos >= readPos) ? (writePos - readPos) : 0;
    uint32_t toCopy = (available < (uint64_t)frameCount) ? (uint32_t)available : frameCount;
    if (toCopy > 0) {
        GhostexCopyRingFrames(dst, readPos, toCopy);
        if (slot != NULL) {
            GhostexStoreF32(&slot->lastOutputSampleBits, dst[toCopy - 1u]);
        }
    }

    if (toCopy < frameCount) {
        GhostexFadeOutSlot(slot, dst + toCopy, frameCount - toCopy);
        // Self-heal timestamped readers after any underrun: unanchor and wait for fresh reserve
        // past writePos so we never stay chopped and never replay already-heard audio.
        if (slot != NULL) {
            atomic_store_explicit(&slot->hasAnchorSampleTime, 0u, memory_order_relaxed);
            atomic_store_explicit(&slot->resumeWritePos, writePos + startReserve, memory_order_relaxed);
        }
    }
}
