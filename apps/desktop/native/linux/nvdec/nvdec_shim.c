/*
 * Unpacks H.264 on an NVIDIA graphics card (NVDEC) for the Linux remote screen viewer
 * (src/app/window/remote_screen/decoder.rs, which also names the fallback).
 *
 * The driver's libraries are opened at run time, so the app builds and starts the same on a
 * computer without an NVIDIA card; gx_nvdec_open then returns NULL. The dynlink_*.h headers are
 * NVIDIA's, MIT-licensed, from FFmpeg/nv-codec-headers n11.1.5.3 (driver 470 or newer).
 */
#include <dlfcn.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "dynlink_cuda.h"
#include "dynlink_nvcuvid.h"

typedef struct {
    void *cuda;
    void *cuvid;
    tcuCtxDestroy_v2 *ctx_destroy;
    tcuCtxPushCurrent_v2 *ctx_push;
    tcuCtxPopCurrent_v2 *ctx_pop;
    tcuMemcpy2D_v2 *copy;
    tcuvidCreateDecoder *create;
    tcuvidDestroyDecoder *destroy;
    tcuvidDecodePicture *decode;
    tcuvidMapVideoFrame64 *map;
    tcuvidUnmapVideoFrame64 *unmap;
    tcuvidParseVideoData *parse;
    tcuvidDestroyVideoParser *parser_destroy;
    CUcontext ctx;
    CUvideoparser parser;
    CUvideodecoder decoder;
    /* Of the picture people see, without the padding to whole blocks. */
    int width;
    int height;
    int ready;
    CUVIDPARSERDISPINFO picture;
    CUresult error;
} gx_nvdec_t;

static int CUDAAPI on_sequence(void *user, CUVIDEOFORMAT *format) {
    gx_nvdec_t *d = (gx_nvdec_t *)user;
    int surfaces = format->min_num_decode_surfaces > 2 ? format->min_num_decode_surfaces : 2;
    if (d->decoder) d->destroy(d->decoder);
    d->decoder = NULL;
    d->ready = 0;
    d->width = format->display_area.right - format->display_area.left;
    d->height = format->display_area.bottom - format->display_area.top;
    CUVIDDECODECREATEINFO info;
    memset(&info, 0, sizeof info);
    info.CodecType = format->codec;
    info.ChromaFormat = format->chroma_format;
    info.OutputFormat = cudaVideoSurfaceFormat_NV12;
    info.ulWidth = info.ulMaxWidth = format->coded_width;
    info.ulHeight = info.ulMaxHeight = format->coded_height;
    info.display_area.left = (short)format->display_area.left;
    info.display_area.top = (short)format->display_area.top;
    info.display_area.right = (short)format->display_area.right;
    info.display_area.bottom = (short)format->display_area.bottom;
    info.ulTargetWidth = (tcu_ulong)d->width;
    info.ulTargetHeight = (tcu_ulong)d->height;
    info.ulNumDecodeSurfaces = (tcu_ulong)surfaces;
    info.ulNumOutputSurfaces = 1;
    info.ulCreationFlags = cudaVideoCreate_PreferCUVID;
    info.DeinterlaceMode = cudaVideoDeinterlaceMode_Weave;
    if (format->chroma_format != cudaVideoChromaFormat_420 || format->bit_depth_luma_minus8) {
        d->error = CUDA_ERROR_UNKNOWN;
    } else {
        d->error = d->create(&d->decoder, &info);
    }
    return d->error ? 0 : surfaces;
}

static int CUDAAPI on_decode(void *user, CUVIDPICPARAMS *picture) {
    gx_nvdec_t *d = (gx_nvdec_t *)user;
    if (!d->decoder) return 0;
    CUresult r = d->decode(d->decoder, picture);
    if (r) d->error = r;
    return r ? 0 : 1;
}

static int CUDAAPI on_display(void *user, CUVIDPARSERDISPINFO *picture) {
    gx_nvdec_t *d = (gx_nvdec_t *)user;
    if (!picture) return 1;
    d->picture = *picture;
    d->ready = 1;
    return 1;
}

void gx_nvdec_close(gx_nvdec_t *d) {
    if (!d) return;
    if (d->ctx) {
        CUcontext old;
        d->ctx_push(d->ctx);
        if (d->parser) d->parser_destroy(d->parser);
        if (d->decoder) d->destroy(d->decoder);
        d->ctx_pop(&old);
        d->ctx_destroy(d->ctx);
    }
    if (d->cuvid) dlclose(d->cuvid);
    if (d->cuda) dlclose(d->cuda);
    free(d);
}

/* NULL when this computer has no NVIDIA card that can do it. */
gx_nvdec_t *gx_nvdec_open(void) {
    gx_nvdec_t *d = (gx_nvdec_t *)calloc(1, sizeof *d);
    if (!d) return NULL;
    d->cuda = dlopen("libcuda.so.1", RTLD_NOW | RTLD_LOCAL);
    d->cuvid = dlopen("libnvcuvid.so.1", RTLD_NOW | RTLD_LOCAL);
    if (!d->cuda || !d->cuvid) goto failed;
    tcuInit *init = (tcuInit *)dlsym(d->cuda, "cuInit");
    tcuDeviceGet *device_get = (tcuDeviceGet *)dlsym(d->cuda, "cuDeviceGet");
    tcuCtxCreate_v2 *ctx_create = (tcuCtxCreate_v2 *)dlsym(d->cuda, "cuCtxCreate_v2");
    tcuvidCreateVideoParser *parser_create =
        (tcuvidCreateVideoParser *)dlsym(d->cuvid, "cuvidCreateVideoParser");
    d->ctx_destroy = (tcuCtxDestroy_v2 *)dlsym(d->cuda, "cuCtxDestroy_v2");
    d->ctx_push = (tcuCtxPushCurrent_v2 *)dlsym(d->cuda, "cuCtxPushCurrent_v2");
    d->ctx_pop = (tcuCtxPopCurrent_v2 *)dlsym(d->cuda, "cuCtxPopCurrent_v2");
    d->copy = (tcuMemcpy2D_v2 *)dlsym(d->cuda, "cuMemcpy2D_v2");
    d->create = (tcuvidCreateDecoder *)dlsym(d->cuvid, "cuvidCreateDecoder");
    d->destroy = (tcuvidDestroyDecoder *)dlsym(d->cuvid, "cuvidDestroyDecoder");
    d->decode = (tcuvidDecodePicture *)dlsym(d->cuvid, "cuvidDecodePicture");
    d->map = (tcuvidMapVideoFrame64 *)dlsym(d->cuvid, "cuvidMapVideoFrame64");
    d->unmap = (tcuvidUnmapVideoFrame64 *)dlsym(d->cuvid, "cuvidUnmapVideoFrame64");
    d->parse = (tcuvidParseVideoData *)dlsym(d->cuvid, "cuvidParseVideoData");
    d->parser_destroy = (tcuvidDestroyVideoParser *)dlsym(d->cuvid, "cuvidDestroyVideoParser");
    if (!init || !device_get || !ctx_create || !parser_create || !d->ctx_destroy || !d->ctx_push ||
        !d->ctx_pop || !d->copy || !d->create || !d->destroy || !d->decode || !d->map || !d->unmap ||
        !d->parse || !d->parser_destroy)
        goto failed;
    CUdevice device;
    if (init(0) || device_get(&device, 0)) goto failed;
    if (ctx_create(&d->ctx, CU_CTX_SCHED_BLOCKING_SYNC, device)) {
        d->ctx = NULL;
        goto failed;
    }
    CUcontext old;
    d->ctx_pop(&old);
    CUVIDPARSERPARAMS params;
    memset(&params, 0, sizeof params);
    params.CodecType = cudaVideoCodec_H264;
    params.ulMaxNumDecodeSurfaces = 1;
    params.ulMaxDisplayDelay = 0;
    params.pUserData = d;
    params.pfnSequenceCallback = on_sequence;
    params.pfnDecodePicture = on_decode;
    params.pfnDisplayPicture = on_display;
    if (parser_create(&d->parser, &params)) {
        d->parser = NULL;
        goto failed;
    }
    return d;
failed:
    gx_nvdec_close(d);
    return NULL;
}

/* One whole frame. 1 with its size when it gave a picture, 0 when not yet, negative when the card
 * can't go on. */
int gx_nvdec_decode(gx_nvdec_t *d, const uint8_t *data, size_t len, int *width, int *height) {
    CUcontext old;
    CUVIDSOURCEDATAPACKET packet;
    memset(&packet, 0, sizeof packet);
    packet.flags = CUVID_PKT_ENDOFPICTURE;
    packet.payload = data;
    packet.payload_size = (tcu_ulong)len;
    d->error = CUDA_SUCCESS;
    d->ready = 0;
    d->ctx_push(d->ctx);
    CUresult r = d->parse(d->parser, &packet);
    d->ctx_pop(&old);
    if (d->error) r = d->error;
    if (r) return -(int)r;
    *width = d->width;
    *height = d->height;
    return d->ready;
}

/* Copies the picture gx_nvdec_decode just gave: brightness, then blue and red side by side at half
 * the size, both `stride` bytes per row. 0 when it worked. */
int gx_nvdec_read(gx_nvdec_t *d, uint8_t *brightness, uint8_t *colour, size_t stride) {
    CUcontext old;
    unsigned long long frame = 0;
    unsigned int pitch = 0;
    CUVIDPROCPARAMS how;
    memset(&how, 0, sizeof how);
    how.progressive_frame = d->picture.progressive_frame;
    how.top_field_first = d->picture.top_field_first;
    how.unpaired_field = d->picture.repeat_first_field < 0;
    d->ctx_push(d->ctx);
    CUresult r = d->map(d->decoder, d->picture.picture_index, &frame, &pitch, &how);
    if (!r) {
        CUDA_MEMCPY2D copy;
        memset(&copy, 0, sizeof copy);
        copy.srcMemoryType = CU_MEMORYTYPE_DEVICE;
        copy.srcDevice = (CUdeviceptr)frame;
        copy.srcPitch = pitch;
        copy.dstMemoryType = CU_MEMORYTYPE_HOST;
        copy.dstHost = brightness;
        copy.dstPitch = stride;
        copy.WidthInBytes = (size_t)d->width;
        copy.Height = (size_t)d->height;
        r = d->copy(&copy);
        /* The colours start below the rows, which the card keeps an even number of. */
        copy.srcDevice = (CUdeviceptr)(frame + (size_t)pitch * (((size_t)d->height + 1) & ~(size_t)1));
        copy.dstHost = colour;
        copy.Height = ((size_t)d->height + 1) / 2;
        if (!r) r = d->copy(&copy);
        d->unmap(d->decoder, frame);
    }
    d->ctx_pop(&old);
    return (int)r;
}
