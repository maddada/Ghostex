/*
 * Ghostex: H.264 on an NVIDIA graphics card (NVENC), with the calls encoder.rs makes to x264.
 *
 * The driver's libraries are opened at run time, so the helper builds and starts the same on a
 * computer without an NVIDIA card; voxl_nvenc_open then returns NULL and encoder.rs uses x264.
 * nvEncodeAPI.h is NVIDIA's MIT-licensed header (FFmpeg/nv-codec-headers n11.1.5.3, driver 470 or
 * newer).
 */
#ifdef _WIN32
#include <windows.h>
#define dlopen(name, how) ((void *)LoadLibraryExA(name, NULL, LOAD_LIBRARY_SEARCH_SYSTEM32))
#define dlsym(library, name) ((void *)GetProcAddress((HMODULE)(library), name))
#define dlclose(library) FreeLibrary((HMODULE)(library))
#define CUDA_LIBRARY "nvcuda.dll"
#define NVENC_LIBRARY "nvEncodeAPI64.dll"
#else
#include <dlfcn.h>
#define CUDA_LIBRARY "libcuda.so.1"
#define NVENC_LIBRARY "libnvidia-encode.so.1"
#endif
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "nvEncodeAPI.h"

typedef int (*cu_init_t)(unsigned);
typedef int (*cu_device_get_t)(int *, int);
typedef int (*cu_ctx_create_t)(void **, unsigned, int);
typedef int (*cu_ctx_destroy_t)(void *);
typedef int (*cu_ctx_push_t)(void *);
typedef int (*cu_ctx_pop_t)(void **);
typedef NVENCSTATUS(NVENCAPI *nvenc_create_t)(NV_ENCODE_API_FUNCTION_LIST *);
typedef NVENCSTATUS(NVENCAPI *nvenc_version_t)(uint32_t *);

typedef struct {
    void *cuda;
    void *nvenc;
    cu_ctx_destroy_t ctx_destroy;
    cu_ctx_push_t ctx_push;
    cu_ctx_pop_t ctx_pop;
    void *ctx;
    void *session;
    NV_ENCODE_API_FUNCTION_LIST api;
    NV_ENC_INITIALIZE_PARAMS init;
    NV_ENC_CONFIG config;
    NV_ENC_INPUT_PTR input;
    NV_ENC_OUTPUT_PTR output;
    int width;
    int height;
    int64_t pts;
    /* The output stays locked, and its bytes readable, until the next call. */
    int locked;
} voxl_nvenc_t;

static void say(char *why, int len, const char *what, int code) {
    snprintf(why, (size_t)len, "%s (%d)", what, code);
}

static void unlock_output(voxl_nvenc_t *e) {
    if (e->locked) e->api.nvEncUnlockBitstream(e->session, e->output);
    e->locked = 0;
}

static void set_rate(voxl_nvenc_t *e, float crf, uint32_t max_kbps, uint32_t buf_kbit) {
    NV_ENC_RC_PARAMS *rc = &e->config.rcParams;
    uint32_t qp = crf < 1.0f ? 1u : crf > 51.0f ? 51u : (uint32_t)crf;
    rc->rateControlMode = NV_ENC_PARAMS_RC_VBR;
    /* Ultra low latency ignores targetQuality and spends the whole bitrate on a still-changing
       picture (54 dB, 32 Mbit/s for a scroll). A QP floor stops it where the picture is sharp. */
    rc->enableMinQP = 1;
    rc->minQP.qpInterP = rc->minQP.qpInterB = rc->minQP.qpIntra = qp;
    rc->averageBitRate = max_kbps * 1000u;
    rc->maxBitRate = max_kbps * 1000u;
    rc->vbvBufferSize = buf_kbit * 1000u;
    rc->vbvInitialDelay = buf_kbit * 1000u;
}

void voxl_nvenc_close(voxl_nvenc_t *e) {
    if (!e) return;
    if (e->ctx) e->ctx_push(e->ctx);
    if (e->session) {
        unlock_output(e);
        if (e->input) e->api.nvEncDestroyInputBuffer(e->session, e->input);
        if (e->output) e->api.nvEncDestroyBitstreamBuffer(e->session, e->output);
        e->api.nvEncDestroyEncoder(e->session);
    }
    if (e->ctx) {
        void *old = NULL;
        e->ctx_pop(&old);
        e->ctx_destroy(e->ctx);
    }
    if (e->nvenc) dlclose(e->nvenc);
    if (e->cuda) dlclose(e->cuda);
    free(e);
}

static int start(voxl_nvenc_t *e, uint32_t fps, float crf, uint32_t max_kbps, uint32_t buf_kbit,
                 char *why, int len) {
    e->cuda = dlopen(CUDA_LIBRARY, RTLD_NOW | RTLD_LOCAL);
    e->nvenc = dlopen(NVENC_LIBRARY, RTLD_NOW | RTLD_LOCAL);
    if (!e->cuda || !e->nvenc) return say(why, len, "no NVIDIA encoder on this computer", 0), -1;
    cu_init_t cu_init = (cu_init_t)dlsym(e->cuda, "cuInit");
    cu_device_get_t cu_device_get = (cu_device_get_t)dlsym(e->cuda, "cuDeviceGet");
    cu_ctx_create_t cu_ctx_create = (cu_ctx_create_t)dlsym(e->cuda, "cuCtxCreate_v2");
    e->ctx_destroy = (cu_ctx_destroy_t)dlsym(e->cuda, "cuCtxDestroy_v2");
    e->ctx_push = (cu_ctx_push_t)dlsym(e->cuda, "cuCtxPushCurrent_v2");
    e->ctx_pop = (cu_ctx_pop_t)dlsym(e->cuda, "cuCtxPopCurrent_v2");
    nvenc_create_t create = (nvenc_create_t)dlsym(e->nvenc, "NvEncodeAPICreateInstance");
    nvenc_version_t version = (nvenc_version_t)dlsym(e->nvenc, "NvEncodeAPIGetMaxSupportedVersion");
    if (!cu_init || !cu_device_get || !cu_ctx_create || !e->ctx_destroy || !e->ctx_push ||
        !e->ctx_pop || !create || !version)
        return say(why, len, "the NVIDIA driver lacks a function", 0), -1;
    uint32_t newest = 0;
    if (version(&newest) != NV_ENC_SUCCESS ||
        newest < ((NVENCAPI_MAJOR_VERSION << 4) | NVENCAPI_MINOR_VERSION))
        return say(why, len, "the NVIDIA driver is older than 470", (int)newest), -1;
    int device = 0;
    int r = cu_init(0);
    if (r || (r = cu_device_get(&device, 0))) return say(why, len, "CUDA found no card", r), -1;
    /* 4: CU_CTX_SCHED_BLOCKING_SYNC, wait without spinning. */
    if ((r = cu_ctx_create(&e->ctx, 4, device))) {
        e->ctx = NULL;
        return say(why, len, "the NVIDIA card gave no context", r), -1;
    }

    e->api.version = NV_ENCODE_API_FUNCTION_LIST_VER;
    if ((r = create(&e->api))) return say(why, len, "NvEncodeAPICreateInstance", r), -1;
    NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS open = {0};
    open.version = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;
    open.deviceType = NV_ENC_DEVICE_TYPE_CUDA;
    open.device = e->ctx;
    open.apiVersion = NVENCAPI_VERSION;
    if ((r = e->api.nvEncOpenEncodeSessionEx(&open, &e->session))) {
        /* A session that failed to open must still be destroyed (NVIDIA's guide). */
        if (e->session) e->api.nvEncDestroyEncoder(e->session);
        e->session = NULL;
        return say(why, len, "the NVIDIA card opened no encoder", r), -1;
    }

    NV_ENC_PRESET_CONFIG preset = {0};
    preset.version = NV_ENC_PRESET_CONFIG_VER;
    preset.presetCfg.version = NV_ENC_CONFIG_VER;
    r = e->api.nvEncGetEncodePresetConfigEx(e->session, NV_ENC_CODEC_H264_GUID, NV_ENC_PRESET_P1_GUID,
                                            NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY, &preset);
    if (r) return say(why, len, "the NVIDIA card has no H.264 preset", r), -1;
    e->config = preset.presetCfg;
    e->config.profileGUID = NV_ENC_H264_PROFILE_HIGH_GUID;
    e->config.gopLength = NVENC_INFINITE_GOPLENGTH;
    e->config.frameIntervalP = 1;
    e->config.rcParams.zeroReorderDelay = 1;
    e->config.rcParams.enableLookahead = 0;
    set_rate(e, crf, max_kbps, buf_kbit);
    NV_ENC_CONFIG_H264 *h264 = &e->config.encodeCodecConfig.h264Config;
    h264->idrPeriod = NVENC_INFINITE_GOPLENGTH;
    h264->repeatSPSPPS = 1;
    h264->outputAUD = 0;
    h264->chromaFormatIDC = 1;
    h264->maxNumRefFrames = 1;
    /* The same colours as x264_shim.c says, and no waiting for later frames when decoding. */
    NV_ENC_CONFIG_H264_VUI_PARAMETERS *vui = &h264->h264VUIParameters;
    vui->videoSignalTypePresentFlag = 1;
    vui->videoFormat = 5;
    vui->videoFullRangeFlag = 0;
    vui->colourDescriptionPresentFlag = 1;
    vui->colourPrimaries = 1;
    vui->transferCharacteristics = 13;
    vui->colourMatrix = 6;
    vui->bitstreamRestrictionFlag = 1;

    e->init.version = NV_ENC_INITIALIZE_PARAMS_VER;
    e->init.encodeGUID = NV_ENC_CODEC_H264_GUID;
    e->init.presetGUID = NV_ENC_PRESET_P1_GUID;
    e->init.tuningInfo = NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;
    e->init.encodeWidth = e->init.maxEncodeWidth = (uint32_t)e->width;
    e->init.encodeHeight = e->init.maxEncodeHeight = (uint32_t)e->height;
    e->init.darWidth = (uint32_t)e->width;
    e->init.darHeight = (uint32_t)e->height;
    e->init.frameRateNum = fps;
    e->init.frameRateDen = 1;
    e->init.enablePTD = 1;
    e->init.encodeConfig = &e->config;
    if ((r = e->api.nvEncInitializeEncoder(e->session, &e->init)))
        return say(why, len, "the NVIDIA card refused this picture", r), -1;

    NV_ENC_CREATE_INPUT_BUFFER in = {0};
    in.version = NV_ENC_CREATE_INPUT_BUFFER_VER;
    in.width = (uint32_t)e->width;
    in.height = (uint32_t)e->height;
    in.bufferFmt = NV_ENC_BUFFER_FORMAT_IYUV;
    if ((r = e->api.nvEncCreateInputBuffer(e->session, &in)))
        return say(why, len, "the NVIDIA card gave no picture buffer", r), -1;
    e->input = in.inputBuffer;
    NV_ENC_CREATE_BITSTREAM_BUFFER out = {0};
    out.version = NV_ENC_CREATE_BITSTREAM_BUFFER_VER;
    if ((r = e->api.nvEncCreateBitstreamBuffer(e->session, &out)))
        return say(why, len, "the NVIDIA card gave no output buffer", r), -1;
    e->output = out.bitstreamBuffer;
    return 0;
}

/* NULL with the reason in `why` when the card can't be used. */
voxl_nvenc_t *voxl_nvenc_open(int width, int height, uint32_t fps, float crf, uint32_t max_kbps,
                              uint32_t buf_kbit, char *why, int why_len) {
    voxl_nvenc_t *e = (voxl_nvenc_t *)calloc(1, sizeof(voxl_nvenc_t));
    if (!e) return NULL;
    e->width = width;
    e->height = height;
    int r = start(e, fps, crf, max_kbps, buf_kbit, why, why_len);
    if (e->ctx) {
        void *old = NULL;
        e->ctx_pop(&old);
    }
    if (r) {
        voxl_nvenc_close(e);
        return NULL;
    }
    return e;
}

/* Takes effect on the next picture, without a keyframe. */
int voxl_nvenc_set_rate(voxl_nvenc_t *e, float crf, uint32_t max_kbps, uint32_t buf_kbit) {
    void *old = NULL;
    set_rate(e, crf, max_kbps, buf_kbit);
    NV_ENC_RECONFIGURE_PARAMS change = {0};
    change.version = NV_ENC_RECONFIGURE_PARAMS_VER;
    change.reInitEncodeParams = e->init;
    e->ctx_push(e->ctx);
    int r = e->api.nvEncReconfigureEncoder(e->session, &change);
    e->ctx_pop(&old);
    return r;
}

static void copy_plane(uint8_t *to, uint32_t pitch, const uint8_t *from, int stride, int width,
                       int height) {
    for (int y = 0; y < height; y++) memcpy(to + (size_t)y * pitch, from + (size_t)y * stride, width);
}

static int encode(voxl_nvenc_t *e, const uint8_t *y, const uint8_t *u, const uint8_t *v,
                  int stride_y, int stride_uv, int64_t ts_ms, int force_idr,
                  const uint8_t **payload, int *keyframe, int *average_qp) {
    unlock_output(e);
    NV_ENC_LOCK_INPUT_BUFFER in = {0};
    in.version = NV_ENC_LOCK_INPUT_BUFFER_VER;
    in.inputBuffer = e->input;
    int r = e->api.nvEncLockInputBuffer(e->session, &in);
    if (r) return -r;
    uint8_t *luma = (uint8_t *)in.bufferDataPtr;
    uint8_t *cb = luma + (size_t)in.pitch * e->height;
    uint8_t *cr = cb + (size_t)(in.pitch / 2) * (e->height / 2);
    copy_plane(luma, in.pitch, y, stride_y, e->width, e->height);
    copy_plane(cb, in.pitch / 2, u, stride_uv, e->width / 2, e->height / 2);
    copy_plane(cr, in.pitch / 2, v, stride_uv, e->width / 2, e->height / 2);
    if ((r = e->api.nvEncUnlockInputBuffer(e->session, e->input))) return -r;

    e->pts = ts_ms > e->pts ? ts_ms : e->pts + 1;
    NV_ENC_PIC_PARAMS pic = {0};
    pic.version = NV_ENC_PIC_PARAMS_VER;
    pic.inputBuffer = e->input;
    pic.bufferFmt = NV_ENC_BUFFER_FORMAT_IYUV;
    pic.inputWidth = (uint32_t)e->width;
    pic.inputHeight = (uint32_t)e->height;
    pic.inputPitch = in.pitch;
    pic.outputBitstream = e->output;
    pic.pictureStruct = NV_ENC_PIC_STRUCT_FRAME;
    pic.inputTimeStamp = (uint64_t)e->pts;
    if (force_idr) pic.encodePicFlags = NV_ENC_PIC_FLAG_FORCEIDR | NV_ENC_PIC_FLAG_OUTPUT_SPSPPS;
    if ((r = e->api.nvEncEncodePicture(e->session, &pic))) return -r;

    NV_ENC_LOCK_BITSTREAM out = {0};
    out.version = NV_ENC_LOCK_BITSTREAM_VER;
    out.outputBitstream = e->output;
    if ((r = e->api.nvEncLockBitstream(e->session, &out))) return -r;
    e->locked = 1;
    *payload = (const uint8_t *)out.bitstreamBufferPtr;
    *keyframe = out.pictureType == NV_ENC_PIC_TYPE_IDR;
    *average_qp = (int)out.frameAvgQP;
    return (int)out.bitstreamSizeInBytes;
}

/* Bytes written, readable at `*payload` until the next call; negative when the card failed.
 * `*average_qp` tells how sharp the picture came out (sharpen.rs). */
int voxl_nvenc_encode(voxl_nvenc_t *e, const uint8_t *y, const uint8_t *u, const uint8_t *v,
                      int stride_y, int stride_uv, int64_t ts_ms, int force_idr,
                      const uint8_t **payload, int *keyframe, int *average_qp) {
    void *old = NULL;
    e->ctx_push(e->ctx);
    int r = encode(e, y, u, v, stride_y, stride_uv, ts_ms, force_idr, payload, keyframe, average_qp);
    e->ctx_pop(&old);
    return r;
}
