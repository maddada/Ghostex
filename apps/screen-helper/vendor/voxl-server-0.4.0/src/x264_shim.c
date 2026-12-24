#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <x264.h>

typedef struct {
    x264_t *h;
    x264_param_t param;
    x264_picture_t pic;
    int64_t pts;
} voxl_x264_t;

voxl_x264_t *voxl_x264_open(
    int width,
    int height,
    uint32_t fps,
    const char *preset,
    int threads,
    float crf,
    uint32_t max_kbps,
    uint32_t vbv_buf_kbit,
    int log_level,
    int use_mb_info
) {
    voxl_x264_t *enc = (voxl_x264_t *)calloc(1, sizeof(voxl_x264_t));
    if (!enc) return NULL;
    /* Ghostex: "screen" sits between ultrafast and superfast (see --preset in help.rs). */
    int screen = strcmp(preset, "screen") == 0;
    if (x264_param_default_preset(&enc->param, screen ? "ultrafast" : preset, "zerolatency") < 0) {
        free(enc);
        return NULL;
    }
    if (screen) {
        enc->param.b_cabac = 1;
        enc->param.analyse.i_subpel_refine = 1;
        enc->param.analyse.b_transform_8x8 = 1;
        enc->param.analyse.intra = X264_ANALYSE_I4x4 | X264_ANALYSE_I8x8;
        enc->param.analyse.inter = X264_ANALYSE_I4x4 | X264_ANALYSE_I8x8;
    }
    enc->param.i_width = width;
    enc->param.i_height = height;
    enc->param.i_csp = X264_CSP_I420;
    enc->param.i_fps_num = fps;
    enc->param.i_fps_den = 1;
    enc->param.i_timebase_num = 1;
    enc->param.i_timebase_den = 1000;
    enc->param.b_vfr_input = 0;
    enc->param.i_threads = threads;
    enc->param.b_sliced_threads = threads > 1 ? 1 : 0;
    enc->param.i_slice_count = threads;
    enc->param.i_keyint_max = X264_KEYINT_MAX_INFINITE;
    enc->param.i_keyint_min = 1;
    enc->param.i_scenecut_threshold = 0;
    enc->param.b_intra_refresh = 0;
    enc->param.i_bframe = 0;
    enc->param.b_annexb = 1;
    enc->param.b_repeat_headers = 1;
    enc->param.b_aud = 0;
    enc->param.i_log_level = log_level;
    enc->param.rc.i_rc_method = X264_RC_CRF;
    enc->param.rc.f_rf_constant = crf;
    enc->param.rc.i_lookahead = 0;
    enc->param.analyse.i_me_method = X264_ME_UMH;
    enc->param.analyse.i_me_range = 64;
    enc->param.analyse.b_mb_info = use_mb_info ? 1 : 0;
    enc->param.i_sync_lookahead = 0;
    enc->param.rc.b_mb_tree = 0;
    if (max_kbps > 0) {
        enc->param.rc.i_vbv_max_bitrate = (int)max_kbps;
        enc->param.rc.i_vbv_buffer_size = (int)(vbv_buf_kbit > 0 ? vbv_buf_kbit : 1);
    }
    enc->param.vui.i_colorprim = 1;
    enc->param.vui.i_transfer = 13;
    enc->param.vui.i_colmatrix = 6;
    enc->param.vui.b_fullrange = 0;
    x264_param_apply_profile(&enc->param, "high");

    enc->h = x264_encoder_open(&enc->param);
    if (!enc->h) {
        free(enc);
        return NULL;
    }
    x264_picture_init(&enc->pic);
    enc->pic.img.i_csp = X264_CSP_I420;
    enc->pic.img.i_plane = 3;
    enc->pts = 0;
    return enc;
}

void voxl_x264_set_rate_buf(voxl_x264_t *enc, float crf, uint32_t max_kbps, uint32_t buf_kbit) {
    if (!enc || !enc->h) return;
    enc->param.rc.f_rf_constant = crf;
    if (max_kbps > 0) {
        enc->param.rc.i_vbv_max_bitrate = (int)max_kbps;
        enc->param.rc.i_vbv_buffer_size = (int)(buf_kbit > 0 ? buf_kbit : 1);
    }
    x264_encoder_reconfig(enc->h, &enc->param);
}

int voxl_x264_encode(
    voxl_x264_t *enc,
    const uint8_t *y,
    const uint8_t *u,
    const uint8_t *v,
    int stride_y,
    int stride_uv,
    int64_t ts_ms,
    int force_idr,
    int qpplus1,
    uint8_t *mb_info,
    const uint8_t **out_payload,
    int *out_keyframe,
    int *out_qpplus1,
    double *out_crf_avg,
    int *out_delayed,
    int64_t *out_pts
) {
    if (!enc || !enc->h) return -1;
    enc->pic.img.plane[0] = (uint8_t *)y;
    enc->pic.img.plane[1] = (uint8_t *)u;
    enc->pic.img.plane[2] = (uint8_t *)v;
    enc->pic.img.i_stride[0] = stride_y;
    enc->pic.img.i_stride[1] = stride_uv;
    enc->pic.img.i_stride[2] = stride_uv;
    enc->pic.i_type = force_idr ? X264_TYPE_IDR : X264_TYPE_AUTO;
    enc->pic.i_qpplus1 = qpplus1;
    enc->pic.prop.mb_info = mb_info;
    enc->pic.prop.mb_info_free = NULL;
    enc->pts = ts_ms > enc->pts + 1 ? ts_ms : enc->pts + 1;
    enc->pic.i_pts = enc->pts;

    x264_nal_t *nals = NULL;
    int n = 0;
    x264_picture_t pic_out;
    memset(&pic_out, 0, sizeof(pic_out));
    int size = x264_encoder_encode(enc->h, &nals, &n, &enc->pic, &pic_out);
    if (size < 0) return -1;
    *out_payload = (size > 0 && nals) ? nals[0].p_payload : NULL;
    *out_keyframe = pic_out.b_keyframe;
    *out_qpplus1 = pic_out.i_qpplus1;
    *out_crf_avg = pic_out.prop.f_crf_avg;
    *out_delayed = x264_encoder_delayed_frames(enc->h);
    *out_pts = pic_out.i_pts;
    return size;
}

void voxl_x264_close(voxl_x264_t *enc) {
    if (!enc) return;
    if (enc->h) x264_encoder_close(enc->h);
    free(enc);
}
