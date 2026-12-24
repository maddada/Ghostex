// SPDX-License-Identifier: MIT
//
// In-process contract and multi-reader verification for the compiled
// GhostexMicrophone.driver AudioServerPlugIn bundle. Runs during build.sh
// without installing into /Library/Audio/Plug-Ins/HAL/ or restarting coreaudiod.

#include "GhostexMicrophoneDriver.h"

#include <CoreFoundation/CoreFoundation.h>
#include <dlfcn.h>
#include <math.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define CHECK(cond, msg)                                                                           \
    do {                                                                                           \
        if (!(cond)) {                                                                             \
            fprintf(stderr, "FAIL [%s:%d]: %s\n", __FILE__, __LINE__, (msg));                      \
            exit(1);                                                                               \
        }                                                                                          \
    } while (0)

typedef void *(*FactoryFn)(CFAllocatorRef, CFUUIDRef);

// Device-list and owned-object changes the plug-in announces on itself (the way a device arrives).
static _Atomic int gDeviceListChanges = 0;
static _Atomic int gOwnedObjectsChanges = 0;

static OSStatus MockPropertiesChanged(
    AudioServerPlugInHostRef inHost,
    AudioObjectID inObjectID,
    UInt32 inNumberAddresses,
    const AudioObjectPropertyAddress *inAddresses
) {
    (void)inHost;
    if (inObjectID != kAudioObjectPlugInObject || inAddresses == NULL) {
        return kAudioHardwareNoError;
    }
    for (UInt32 i = 0; i < inNumberAddresses; ++i) {
        if (inAddresses[i].mSelector == kAudioPlugInPropertyDeviceList) {
            atomic_fetch_add(&gDeviceListChanges, 1);
        } else if (inAddresses[i].mSelector == kAudioObjectPropertyOwnedObjects) {
            atomic_fetch_add(&gOwnedObjectsChanges, 1);
        }
    }
    return kAudioHardwareNoError;
}

static double MonotonicMs(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1e6;
}

static AudioServerPlugInHostInterface gMockHost = {
    .PropertiesChanged = MockPropertiesChanged,
    .CopyFromStorage = NULL,
    .WriteToStorage = NULL,
    .DeleteFromStorage = NULL,
    .RequestDeviceConfigurationChange = NULL,
};

static uint32_t GetU32Prop(
    AudioServerPlugInDriverRef driver,
    AudioObjectID obj,
    AudioObjectPropertySelector sel,
    AudioObjectPropertyScope scope
) {
    AudioObjectPropertyAddress addr = {
        .mSelector = sel,
        .mScope = scope,
        .mElement = kAudioObjectPropertyElementMain,
    };
    UInt32 value = 0xDEADBEEFu;
    UInt32 size = sizeof(value);
    OSStatus st = (*driver)->GetPropertyData(driver, obj, 0, &addr, 0, NULL, sizeof(value), &size, &value);
    CHECK(st == kAudioHardwareNoError, "GetPropertyData(UInt32) failed");
    CHECK(size == sizeof(value), "GetPropertyData(UInt32) wrong size");
    return value;
}

static CFStringRef GetStrProp(
    AudioServerPlugInDriverRef driver,
    AudioObjectID obj,
    AudioObjectPropertySelector sel
) {
    AudioObjectPropertyAddress addr = {
        .mSelector = sel,
        .mScope = kAudioObjectPropertyScopeGlobal,
        .mElement = kAudioObjectPropertyElementMain,
    };
    CFStringRef value = NULL;
    UInt32 size = sizeof(value);
    OSStatus st = (*driver)->GetPropertyData(driver, obj, 0, &addr, 0, NULL, sizeof(value), &size, &value);
    CHECK(st == kAudioHardwareNoError && value != NULL, "GetPropertyData(CFStringRef) failed");
    return value;
}

static void RunMultiReaderTests(
    AudioServerPlugInDriverRef driver,
    AudioObjectID micId,
    AudioObjectID sinkId
) {
    // 1. Two distinct CoreAudio clients reading simultaneously with valid sample timestamps
    // must BOTH receive 100% of audio after the initial preroll reserve.
    CHECK((*driver)->StartIO(driver, sinkId, 1) == kAudioHardwareNoError, "StartIO(sink)");
    CHECK((*driver)->StartIO(driver, micId, 10) == kAudioHardwareNoError, "StartIO(mic client 10)");
    CHECK((*driver)->StartIO(driver, micId, 11) == kAudioHardwareNoError, "StartIO(mic client 11)");

    AudioServerPlugInIOCycleInfo writeInfo, readInfo;
    memset(&writeInfo, 0, sizeof(writeInfo));
    memset(&readInfo, 0, sizeof(readInfo));
    readInfo.mInputTime.mFlags = kAudioTimeStampSampleTimeValid;
    float in[256], outA[256], outB[256];
    // Pre-write idle read (mirrors real coreaudiod startup) must not starve client 11.
    readInfo.mInputTime.mSampleTime = 0.0;
    CHECK((*driver)->DoIOOperation(driver, micId, 3, 10, kAudioServerPlugInIOOperationReadInput, 256, &readInfo, outA, NULL) == kAudioHardwareNoError, "Pre-write ReadInput");

    unsigned long n = 0;
    unsigned long heardA = 0, heardB = 0, asked = 0;
    const unsigned long cycles = 400;
    for (unsigned long i = 0; i < cycles; ++i) {
        for (int k = 0; k < 256; ++k) {
            in[k] = 0.25f + 0.0001f * (float)(n++ % 1000);
        }
        CHECK((*driver)->DoIOOperation(driver, sinkId, 5, 1, kAudioServerPlugInIOOperationWriteMix, 256, &writeInfo, in, NULL) == kAudioHardwareNoError, "WriteMix");
        readInfo.mInputTime.mSampleTime = (Float64)((i + 1) * 256);
        CHECK((*driver)->DoIOOperation(driver, micId, 3, 10, kAudioServerPlugInIOOperationReadInput, 256, &readInfo, outA, NULL) == kAudioHardwareNoError, "ReadInput client 10");
        CHECK((*driver)->DoIOOperation(driver, micId, 3, 11, kAudioServerPlugInIOOperationReadInput, 256, &readInfo, outB, NULL) == kAudioHardwareNoError, "ReadInput client 11");
        if (i >= 4) {
            asked += 256;
            for (int k = 0; k < 256; ++k) {
                if (outA[k] >= 0.25f) ++heardA;
                if (outB[k] >= 0.25f) ++heardB;
                CHECK(fabsf(outA[k] - outB[k]) < 1e-6f, "Concurrent clients received diverging samples");
            }
        }
    }
    CHECK(heardA == asked, "Client 10 did not hear 100% of voice");
    CHECK(heardB == asked, "Client 11 did not hear 100% of voice");

    // 2. Late-joining client 12 mid-stream joins with bounded low latency and hears 100% after cushion.
    CHECK((*driver)->StartIO(driver, micId, 12) == kAudioHardwareNoError, "StartIO(mic client 12 late)");
    unsigned long heardLate = 0, askedLate = 0;
    for (unsigned long i = 0; i < 64; ++i) {
        for (int k = 0; k < 256; ++k) in[k] = 0.40f + 0.0002f * (float)k;
        CHECK((*driver)->DoIOOperation(driver, sinkId, 5, 1, kAudioServerPlugInIOOperationWriteMix, 256, &writeInfo, in, NULL) == kAudioHardwareNoError, "WriteMix late");
        readInfo.mInputTime.mSampleTime = (Float64)((cycles + 1 + i) * 256);
        CHECK((*driver)->DoIOOperation(driver, micId, 3, 10, kAudioServerPlugInIOOperationReadInput, 256, &readInfo, outA, NULL) == kAudioHardwareNoError, "ReadInput 10 late");
        CHECK((*driver)->DoIOOperation(driver, micId, 3, 12, kAudioServerPlugInIOOperationReadInput, 256, &readInfo, outB, NULL) == kAudioHardwareNoError, "ReadInput 12 late");
        if (i >= 4) {
            askedLate += 256;
            for (int k = 0; k < 256; ++k) {
                if (outB[k] >= 0.40f) ++heardLate;
            }
        }
    }
    CHECK(heardLate == askedLate, "Late-joining client 12 did not hear 100% after cushion");

    // 3. Independent per-client fade-out to silence when sink stops.
    CHECK((*driver)->StopIO(driver, sinkId, 1) == kAudioHardwareNoError, "StopIO(sink)");
    readInfo.mInputTime.mSampleTime = (Float64)((cycles + 66) * 256);
    CHECK((*driver)->DoIOOperation(driver, micId, 3, 10, kAudioServerPlugInIOOperationReadInput, 256, &readInfo, outA, NULL) == kAudioHardwareNoError, "Fade client 10");
    CHECK((*driver)->DoIOOperation(driver, micId, 3, 11, kAudioServerPlugInIOOperationReadInput, 256, &readInfo, outB, NULL) == kAudioHardwareNoError, "Fade client 11");
    CHECK(outA[0] > 0.1f && outA[255] == 0.0f, "Client 10 fade-out missing or did not reach silence");
    CHECK(outB[0] > 0.1f && outB[255] == 0.0f, "Client 11 fade-out missing or did not reach silence");
    readInfo.mInputTime.mSampleTime = (Float64)((cycles + 67) * 256);
    CHECK((*driver)->DoIOOperation(driver, micId, 3, 10, kAudioServerPlugInIOOperationReadInput, 256, &readInfo, outA, NULL) == kAudioHardwareNoError, "Post-stop silence");
    for (int k = 0; k < 256; ++k) {
        CHECK(outA[k] == 0.0f, "Mic did not output silence after fade-out");
    }
    CHECK((*driver)->StopIO(driver, micId, 10) == kAudioHardwareNoError, "StopIO(mic 10)");
    CHECK((*driver)->StopIO(driver, micId, 11) == kAudioHardwareNoError, "StopIO(mic 11)");
    CHECK((*driver)->StopIO(driver, micId, 12) == kAudioHardwareNoError, "StopIO(mic 12)");

    // 4. Timestamped non-consuming reads: re-reading the same mSampleTime returns identical samples.
    CHECK((*driver)->StartIO(driver, sinkId, 1) == kAudioHardwareNoError, "StartIO(sink ts)");
    CHECK((*driver)->StartIO(driver, micId, 20) == kAudioHardwareNoError, "StartIO(mic 20)");
    AudioServerPlugInIOCycleInfo tsInfo;
    memset(&tsInfo, 0, sizeof(tsInfo));
    tsInfo.mInputTime.mFlags = kAudioTimeStampSampleTimeValid;
    for (unsigned long i = 0; i < 64; ++i) {
        for (int k = 0; k < 256; ++k) {
            in[k] = 0.50f + 0.0002f * (float)k;
        }
        tsInfo.mInputTime.mSampleTime = (Float64)(i * 256);
        CHECK((*driver)->DoIOOperation(driver, sinkId, 5, 1, kAudioServerPlugInIOOperationWriteMix, 256, &tsInfo, in, NULL) == kAudioHardwareNoError, "WriteMix ts");
        CHECK((*driver)->DoIOOperation(driver, micId, 3, 20, kAudioServerPlugInIOOperationReadInput, 256, &tsInfo, outA, NULL) == kAudioHardwareNoError, "ReadInput ts 1");
        CHECK((*driver)->DoIOOperation(driver, micId, 3, 20, kAudioServerPlugInIOOperationReadInput, 256, &tsInfo, outB, NULL) == kAudioHardwareNoError, "ReadInput ts 2 (same sampleTime)");
        for (int k = 0; k < 256; ++k) {
            CHECK(fabsf(outB[k] - outA[k]) < 1e-6f, "Same-sampleTime second read mismatch");
            if (i >= 4) {
                float expected = 0.50f + 0.0002f * (float)((192 + k) % 256);
                CHECK(fabsf(outA[k] - expected) < 1e-6f, "Timestamped read 1 sample continuity mismatch");
            }
        }
    }
    CHECK((*driver)->StopIO(driver, micId, 20) == kAudioHardwareNoError, "StopIO(mic 20)");
    CHECK((*driver)->StopIO(driver, sinkId, 1) == kAudioHardwareNoError, "StopIO(sink ts)");

    // 5. Real CoreAudio timestamped reads where the listener is already running BEFORE Talk starts,
    // across 128, 256, 512, and 1024 listener block sizes with random phase & jitter (200 presses each).
    static const uint32_t kListenerBlocks[4] = {128u, 256u, 512u, 1024u};
    float bigIn[256];
    float bigOut[1024];
    float bigOut2[256];
    srand48(12345L);
    for (int b = 0; b < 4; ++b) {
        uint32_t N = kListenerBlocks[b];
        int broken = 0;
        for (int trial = 0; trial < 200; ++trial) {
            AudioServerPlugInIOCycleInfo ri, wi;
            memset(&ri, 0, sizeof(ri));
            memset(&wi, 0, sizeof(wi));
            ri.mInputTime.mFlags = kAudioTimeStampSampleTimeValid;
            CHECK((*driver)->StartIO(driver, micId, 30) == kAudioHardwareNoError, "StartIO(mic ts trial)");
            double st = 0.0;
            for (int k = 0; k < 20; ++k, st += (double)N) {
                ri.mInputTime.mSampleTime = st;
                CHECK((*driver)->DoIOOperation(driver, micId, 3, 30, kAudioServerPlugInIOOperationReadInput, N, &ri, bigOut, NULL) == kAudioHardwareNoError, "Idle ts read");
            }
            CHECK((*driver)->StartIO(driver, sinkId, 1) == kAudioHardwareNoError, "StartIO(sink ts trial)");
            double tr = drand48() * (double)N;
            double tw = 0.0;
            unsigned long sampleSeq = 0;
            unsigned long heard = 0;
            unsigned long askedTrial = 0;
            int reads = 0;
            while (reads < 400) {
                double jr = tr + 16.0 * (drand48() - 0.5);
                double jw = tw + 16.0 * (drand48() - 0.5);
                if (jw <= jr) {
                    for (uint32_t k = 0; k < 256u; ++k) {
                        bigIn[k] = 0.25f + 0.0001f * (float)(sampleSeq++ % 1000u);
                    }
                    CHECK((*driver)->DoIOOperation(driver, sinkId, 5, 1, kAudioServerPlugInIOOperationWriteMix, 256u, &wi, bigIn, NULL) == kAudioHardwareNoError, "WriteMix ts trial");
                    tw += 256.0;
                } else {
                    ri.mInputTime.mSampleTime = st;
                    CHECK((*driver)->DoIOOperation(driver, micId, 3, 30, kAudioServerPlugInIOOperationReadInput, N, &ri, bigOut, NULL) == kAudioHardwareNoError, "ReadInput ts trial");
                    st += (double)N;
                    tr += (double)N;
                    ++reads;
                    if (reads > 50) {
                        askedTrial += N;
                        for (uint32_t k = 0; k < N; ++k) {
                            if (bigOut[k] >= 0.25f) ++heard;
                        }
                    }
                }
            }
            CHECK((*driver)->StopIO(driver, sinkId, 1) == kAudioHardwareNoError, "StopIO(sink ts trial)");
            CHECK((*driver)->StopIO(driver, micId, 30) == kAudioHardwareNoError, "StopIO(mic ts trial)");
            if (100.0 * (double)heard / (double)askedTrial < 99.0) {
                ++broken;
            }
        }
        CHECK(broken == 0, "Timestamped listener broke during Talk press");
    }

    // 6. Two concurrent timestamped listeners with DIFFERENT block sizes (512 and 256) both hear 100%.
    CHECK((*driver)->StartIO(driver, micId, 40) == kAudioHardwareNoError, "StartIO(mic 40)");
    CHECK((*driver)->StartIO(driver, micId, 41) == kAudioHardwareNoError, "StartIO(mic 41)");
    CHECK((*driver)->StartIO(driver, sinkId, 1) == kAudioHardwareNoError, "StartIO(sink mixed)");
    AudioServerPlugInIOCycleInfo r40, r41, wMix;
    memset(&r40, 0, sizeof(r40));
    memset(&r41, 0, sizeof(r41));
    memset(&wMix, 0, sizeof(wMix));
    r40.mInputTime.mFlags = kAudioTimeStampSampleTimeValid;
    r41.mInputTime.mFlags = kAudioTimeStampSampleTimeValid;
    unsigned long heard40 = 0, asked40 = 0, heard41 = 0, asked41 = 0;
    for (unsigned long i = 0; i < 200; ++i) {
        for (uint32_t k = 0; k < 256u; ++k) bigIn[k] = 0.35f;
        CHECK((*driver)->DoIOOperation(driver, sinkId, 5, 1, kAudioServerPlugInIOOperationWriteMix, 256u, &wMix, bigIn, NULL) == kAudioHardwareNoError, "WriteMix mixed");
        r41.mInputTime.mSampleTime = (Float64)(i * 256u);
        CHECK((*driver)->DoIOOperation(driver, micId, 3, 41, kAudioServerPlugInIOOperationReadInput, 256u, &r41, bigOut2, NULL) == kAudioHardwareNoError, "ReadInput 41");
        if (i >= 10) {
            asked41 += 256u;
            for (uint32_t k = 0; k < 256u; ++k) heard41 += (bigOut2[k] >= 0.30f);
        }
        if ((i & 1u) == 1u) {
            r40.mInputTime.mSampleTime = (Float64)((i / 2u) * 512u);
            CHECK((*driver)->DoIOOperation(driver, micId, 3, 40, kAudioServerPlugInIOOperationReadInput, 512u, &r40, bigOut, NULL) == kAudioHardwareNoError, "ReadInput 40");
            if (i >= 10) {
                asked40 += 512u;
                for (uint32_t k = 0; k < 512u; ++k) heard40 += (bigOut[k] >= 0.30f);
            }
        }
    }
    CHECK(heard40 == asked40, "Concurrent timestamped 512-frame listener missed voice");
    CHECK(heard41 == asked41, "Concurrent timestamped 256-frame listener missed voice");
    CHECK((*driver)->StopIO(driver, sinkId, 1) == kAudioHardwareNoError, "StopIO(sink mixed)");
    CHECK((*driver)->StopIO(driver, micId, 40) == kAudioHardwareNoError, "StopIO(mic 40)");
    CHECK((*driver)->StopIO(driver, micId, 41) == kAudioHardwareNoError, "StopIO(mic 41)");
    printf("PASS Multi-reader & timestamped CoreAudio tests (128/256/512/1024 blocks 0/200 broken, mixed-block 2 readers 100%%/100%%)\n");
}

int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "Usage: %s <path/to/GhostexMicrophone.driver/Contents/MacOS/GhostexMicrophone>\n", argv[0]);
        return 2;
    }

    void *handle = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL);
    CHECK(handle != NULL, dlerror());

    FactoryFn factory = (FactoryFn)dlsym(handle, "GhostexMicrophoneDriverCreate");
    CHECK(factory != NULL, "GhostexMicrophoneDriverCreate symbol not found");

    // Wrong type UUID must return NULL.
    CFUUIDRef badUuid = CFUUIDCreate(NULL);
    CHECK(factory(NULL, badUuid) == NULL, "Factory accepted invalid UUID");
    CFRelease(badUuid);

    AudioServerPlugInDriverRef driver = (AudioServerPlugInDriverRef)factory(NULL, kAudioServerPlugInTypeUUID);
    CHECK(driver != NULL && *driver != NULL, "Factory returned NULL for kAudioServerPlugInTypeUUID");

    // IUnknown checks.
    void *iface = NULL;
    CFUUIDBytes drvBytes = CFUUIDGetUUIDBytes(kAudioServerPlugInDriverInterfaceUUID);
    CHECK((*driver)->QueryInterface(driver, drvBytes, &iface) == kAudioHardwareNoError && iface == driver,
          "QueryInterface(kAudioServerPlugInDriverInterfaceUUID) failed");
    CHECK((*driver)->AddRef(driver) >= 2, "AddRef failed");
    (*driver)->Release(driver);
    (*driver)->Release(driver);

    // Initialize.
    CHECK((*driver)->Initialize(driver, &gMockHost) == kAudioHardwareNoError, "Initialize failed");
    double initializedAt = MonotonicMs();

    AudioObjectPropertyAddress devListAddr = {
        .mSelector = kAudioPlugInPropertyDeviceList,
        .mScope = kAudioObjectPropertyScopeGlobal,
        .mElement = kAudioObjectPropertyElementMain,
    };
    AudioObjectPropertyAddress translateAddr = {
        .mSelector = kAudioPlugInPropertyTranslateUIDToDevice,
        .mScope = kAudioObjectPropertyScopeGlobal,
        .mElement = kAudioObjectPropertyElementMain,
    };
    CFStringRef micUid = CFSTR(GHOSTEX_MIC_DEVICE_UID);
    CFStringRef sinkUid = CFSTR(GHOSTEX_MIC_SINK_UID);
    CFStringRef missingUid = CFSTR("com.madda.ghostex.does-not-exist");
    UInt32 outSize = sizeof(AudioObjectID);

    // The microphone arrives a moment after Core Audio starts, as a plugged-in device does: apps
    // running across a Core Audio restart (an install, an update, Restart sound) rebuild their
    // device lists after it and learn only devices that arrive later. Until then only the hidden
    // sink is listed and the microphone's UID is unknown.
    UInt32 listSize = 0;
    CHECK((*driver)->GetPropertyDataSize(driver, kAudioObjectPlugInObject, 0, &devListAddr, 0, NULL, &listSize) ==
          kAudioHardwareNoError,
          "GetPropertyDataSize(DeviceList) failed");
    CHECK(listSize == sizeof(AudioObjectID), "Before the microphone arrives only the hidden sink is listed");
    AudioObjectID earlyMicId = 999;
    CHECK((*driver)->GetPropertyData(driver, kAudioObjectPlugInObject, 0, &translateAddr, sizeof(micUid), &micUid, sizeof(earlyMicId), &outSize, &earlyMicId) == kAudioHardwareNoError &&
          earlyMicId == kAudioObjectUnknown,
          "The microphone's UID must be unknown before it arrives");
    CHECK(atomic_load(&gDeviceListChanges) == 0, "No device-list change before the microphone arrives");

    // It arrives with one change of the plug-in's device list and owned objects, no sooner than
    // 1 s (Core Audio's clients are back by then) and well inside gxserver's 10 s wait.
    while (atomic_load(&gDeviceListChanges) == 0 && MonotonicMs() - initializedAt < 8000.0) {
        struct timespec sleep10ms = { .tv_sec = 0, .tv_nsec = 10000000 };
        nanosleep(&sleep10ms, NULL);
    }
    double arrivedAfterMs = MonotonicMs() - initializedAt;
    CHECK(atomic_load(&gDeviceListChanges) == 1, "The microphone must arrive with exactly one device-list change on the plug-in");
    CHECK(atomic_load(&gOwnedObjectsChanges) == 1, "The arrival must also announce the plug-in's owned objects");
    CHECK(arrivedAfterMs >= 1000.0, "The microphone must not arrive before Core Audio's clients are back (1 s)");
    printf("PASS Microphone arrives %.0f ms after Initialize with one device-list change\n", arrivedAfterMs);

    // PlugIn device list: exactly 2 devices.
    CHECK((*driver)->GetPropertyDataSize(driver, kAudioObjectPlugInObject, 0, &devListAddr, 0, NULL, &listSize) ==
          kAudioHardwareNoError,
          "GetPropertyDataSize(DeviceList) failed");
    CHECK(listSize == 2 * sizeof(AudioObjectID), "Expected exactly 2 devices");
    AudioObjectID devs[2] = {0, 0};
    CHECK((*driver)->GetPropertyData(driver, kAudioObjectPlugInObject, 0, &devListAddr, 0, NULL, sizeof(devs), &listSize, devs) ==
          kAudioHardwareNoError,
          "GetPropertyData(DeviceList) failed");

    // UID translation.
    AudioObjectID micId = kAudioObjectUnknown;
    AudioObjectID sinkId = kAudioObjectUnknown;
    AudioObjectID missingId = 999;
    CHECK((*driver)->GetPropertyData(driver, kAudioObjectPlugInObject, 0, &translateAddr, sizeof(micUid), &micUid, sizeof(micId), &outSize, &micId) == kAudioHardwareNoError, "Translate mic UID");
    CHECK((*driver)->GetPropertyData(driver, kAudioObjectPlugInObject, 0, &translateAddr, sizeof(sinkUid), &sinkUid, sizeof(sinkId), &outSize, &sinkId) == kAudioHardwareNoError, "Translate sink UID");
    CHECK((*driver)->GetPropertyData(driver, kAudioObjectPlugInObject, 0, &translateAddr, sizeof(missingUid), &missingUid, sizeof(missingId), &outSize, &missingId) == kAudioHardwareNoError, "Translate missing UID");
    CHECK(micId == devs[0] && sinkId == devs[1] && missingId == kAudioObjectUnknown, "Unexpected UID translation");

    // Verify visible input-only "Ghostex Microphone" and hidden output-only sink.
    CFStringRef micName = GetStrProp(driver, micId, kAudioObjectPropertyName);
    CHECK(CFStringCompare(micName, CFSTR(GHOSTEX_MIC_DEVICE_NAME), 0) == kCFCompareEqualTo, "Wrong mic name");
    CHECK(GetU32Prop(driver, micId, kAudioDevicePropertyIsHidden, kAudioObjectPropertyScopeGlobal) == 0, "Mic must be visible");
    CHECK(GetU32Prop(driver, micId, kAudioDevicePropertyDeviceCanBeDefaultDevice, kAudioObjectPropertyScopeInput) == 1, "Mic must be eligible default input");
    CHECK(GetU32Prop(driver, micId, kAudioDevicePropertyDeviceCanBeDefaultDevice, kAudioObjectPropertyScopeOutput) == 0, "Mic must NOT be eligible default output");
    CHECK(GetU32Prop(driver, micId, kAudioDevicePropertyDeviceCanBeDefaultSystemDevice, kAudioObjectPropertyScopeOutput) == 0, "Mic must NOT be system alert output");

    CHECK(GetU32Prop(driver, sinkId, kAudioDevicePropertyIsHidden, kAudioObjectPropertyScopeGlobal) == 1, "Internal sink MUST be hidden from output list");
    CHECK(GetU32Prop(driver, sinkId, kAudioDevicePropertyDeviceCanBeDefaultDevice, kAudioObjectPropertyScopeOutput) == 0, "Hidden sink must NOT be default output");
    CHECK(GetU32Prop(driver, sinkId, kAudioDevicePropertyDeviceCanBeDefaultDevice, kAudioObjectPropertyScopeInput) == 0, "Hidden sink must NOT be default input");

    // Verify stream directions and counts.
    AudioObjectPropertyAddress inStreams = { kAudioDevicePropertyStreams, kAudioObjectPropertyScopeInput, kAudioObjectPropertyElementMain };
    AudioObjectPropertyAddress outStreams = { kAudioDevicePropertyStreams, kAudioObjectPropertyScopeOutput, kAudioObjectPropertyElementMain };
    UInt32 sz = 999;
    CHECK((*driver)->GetPropertyDataSize(driver, micId, 0, &inStreams, 0, NULL, &sz) == kAudioHardwareNoError && sz == sizeof(AudioObjectID), "Mic must have 1 input stream");
    CHECK((*driver)->GetPropertyDataSize(driver, micId, 0, &outStreams, 0, NULL, &sz) == kAudioHardwareNoError && sz == 0, "Mic must have 0 output streams");
    CHECK((*driver)->GetPropertyDataSize(driver, sinkId, 0, &outStreams, 0, NULL, &sz) == kAudioHardwareNoError && sz == sizeof(AudioObjectID), "Sink must have 1 output stream");
    CHECK((*driver)->GetPropertyDataSize(driver, sinkId, 0, &inStreams, 0, NULL, &sz) == kAudioHardwareNoError && sz == 0, "Sink must have 0 input streams");

    // Verify WillDoIOOperation.
    Boolean willDo = false, inPlace = false;
    CHECK((*driver)->WillDoIOOperation(driver, micId, 0, kAudioServerPlugInIOOperationReadInput, &willDo, &inPlace) == kAudioHardwareNoError && willDo && inPlace, "Mic ReadInput");
    CHECK((*driver)->WillDoIOOperation(driver, micId, 0, kAudioServerPlugInIOOperationWriteMix, &willDo, &inPlace) == kAudioHardwareNoError && !willDo, "Mic must not WriteMix");
    CHECK((*driver)->WillDoIOOperation(driver, sinkId, 0, kAudioServerPlugInIOOperationWriteMix, &willDo, &inPlace) == kAudioHardwareNoError && willDo && inPlace, "Sink WriteMix");
    CHECK((*driver)->WillDoIOOperation(driver, sinkId, 0, kAudioServerPlugInIOOperationReadInput, &willDo, &inPlace) == kAudioHardwareNoError && !willDo, "Sink must not ReadInput");

    // Verify GetZeroTimeStamp advances monotonically.
    CHECK((*driver)->StartIO(driver, micId, 1) == kAudioHardwareNoError, "StartIO(mic)");
    Float64 st0 = -1.0, st1 = -1.0;
    UInt64 ht0 = 0, ht1 = 0, seed0 = 0, seed1 = 0;
    CHECK((*driver)->GetZeroTimeStamp(driver, micId, 1, &st0, &ht0, &seed0) == kAudioHardwareNoError, "GetZeroTimeStamp 0");
    struct timespec sleep110ms = { .tv_sec = 0, .tv_nsec = 110000000 };
    nanosleep(&sleep110ms, NULL);
    CHECK((*driver)->GetZeroTimeStamp(driver, micId, 1, &st1, &ht1, &seed1) == kAudioHardwareNoError, "GetZeroTimeStamp 1");
    CHECK(st1 > st0 && ht1 > ht0 && seed1 == seed0, "GetZeroTimeStamp did not advance cleanly");
    CHECK((*driver)->StopIO(driver, micId, 1) == kAudioHardwareNoError, "StopIO(mic)");

    printf("PASS AudioServerPlugIn contract tests (visible mic + hidden sink + streams + clock)\n");

    RunMultiReaderTests(driver, micId, sinkId);

    dlclose(handle);
    return 0;
}
