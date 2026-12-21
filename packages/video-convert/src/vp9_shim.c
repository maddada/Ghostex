/* A narrow C face on libvpx's VP9 encoder, compiled against the headers of the libvpx this crate
 * builds (vp9-src), so Rust never copies libvpx's large, version-dependent config struct by hand
 * and no bindgen (libclang) is needed to build. */

#include <stdlib.h>
#include <string.h>

#include "vpx/vp8cx.h"
#include "vpx/vpx_encoder.h"

typedef struct gx_vp9 {
  vpx_codec_ctx_t codec;
  vpx_image_t image;
  vpx_codec_iter_t iter;
} gx_vp9;

/* Opens an encoder for `width` x `height` I420 frames with timestamps in milliseconds: constant
 * quality `cq_level` (ffmpeg's `-crf`, with `-b:v 0`), the realtime deadline at `cpu_used`, row
 * multithreading on `threads` threads and a keyframe at least every `keyframe_ms`. NULL when
 * libvpx refuses. */
gx_vp9 *gx_vp9_open(unsigned width, unsigned height, unsigned threads, int cq_level, int cpu_used) {
  vpx_codec_enc_cfg_t cfg;
  if (vpx_codec_enc_config_default(vpx_codec_vp9_cx(), &cfg, 0) != VPX_CODEC_OK) return NULL;
  cfg.g_w = width;
  cfg.g_h = height;
  cfg.g_timebase.num = 1;
  cfg.g_timebase.den = 1000;
  cfg.g_threads = threads;
  cfg.g_lag_in_frames = 0;
  cfg.g_pass = VPX_RC_ONE_PASS;
  cfg.rc_end_usage = VPX_Q;
  cfg.rc_target_bitrate = 0;
  cfg.rc_min_quantizer = 0;
  cfg.rc_max_quantizer = 63;
  cfg.kf_mode = VPX_KF_AUTO;
  cfg.kf_min_dist = 0;
  /* kf_max_dist counts frames, not time; the caller forces a keyframe every 2 seconds instead. */
  cfg.kf_max_dist = 100000;
  gx_vp9 *enc = (gx_vp9 *)calloc(1, sizeof(gx_vp9));
  if (!enc) return NULL;
  if (vpx_codec_enc_init(&enc->codec, vpx_codec_vp9_cx(), &cfg, 0) != VPX_CODEC_OK) {
    free(enc);
    return NULL;
  }
  vpx_codec_control(&enc->codec, VP8E_SET_CPUUSED, cpu_used);
  vpx_codec_control(&enc->codec, VP8E_SET_CQ_LEVEL, (unsigned)cq_level);
  vpx_codec_control(&enc->codec, VP9E_SET_ROW_MT, 1u);
  vpx_codec_control(&enc->codec, VP9E_SET_TILE_COLUMNS, 2);
  return enc;
}

/* Encodes one I420 frame (planes and their strides) shown at `pts_ms` for `duration_ms`, as a
 * keyframe when `force_keyframe`; with `y` NULL it flushes. Returns 0 on success. Packets are then read with gx_vp9_packet. */
int gx_vp9_encode(gx_vp9 *enc, const unsigned char *y, int y_stride, const unsigned char *u,
                  int u_stride, const unsigned char *v, int v_stride, long long pts_ms,
                  unsigned long duration_ms, int force_keyframe) {
  vpx_image_t *image = NULL;
  if (y) {
    image = &enc->image;
    memset(image, 0, sizeof(*image));
    vpx_img_wrap(image, VPX_IMG_FMT_I420, enc->codec.config.enc->g_w,
                 enc->codec.config.enc->g_h, 1, (unsigned char *)y);
    image->planes[VPX_PLANE_Y] = (unsigned char *)y;
    image->planes[VPX_PLANE_U] = (unsigned char *)u;
    image->planes[VPX_PLANE_V] = (unsigned char *)v;
    image->stride[VPX_PLANE_Y] = y_stride;
    image->stride[VPX_PLANE_U] = u_stride;
    image->stride[VPX_PLANE_V] = v_stride;
  }
  enc->iter = NULL;
  return vpx_codec_encode(&enc->codec, image, pts_ms, duration_ms,
                          force_keyframe ? VPX_EFLAG_FORCE_KF : 0, VPX_DL_REALTIME) ==
                 VPX_CODEC_OK
             ? 0
             : -1;
}

/* The next compressed frame from the last gx_vp9_encode: 1 with its bytes, time and keyframe
 * flag filled in, 0 when there is none left. */
int gx_vp9_packet(gx_vp9 *enc, const unsigned char **data, size_t *size, long long *pts_ms,
                  int *keyframe) {
  const vpx_codec_cx_pkt_t *packet;
  while ((packet = vpx_codec_get_cx_data(&enc->codec, &enc->iter)) != NULL) {
    if (packet->kind != VPX_CODEC_CX_FRAME_PKT) continue;
    *data = (const unsigned char *)packet->data.frame.buf;
    *size = packet->data.frame.sz;
    *pts_ms = packet->data.frame.pts;
    *keyframe = (packet->data.frame.flags & VPX_FRAME_IS_KEY) != 0;
    return 1;
  }
  return 0;
}

void gx_vp9_close(gx_vp9 *enc) {
  if (!enc) return;
  vpx_codec_destroy(&enc->codec);
  free(enc);
}
