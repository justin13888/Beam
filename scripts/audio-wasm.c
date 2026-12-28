/*
 * The two audio decoders beam-web runs as WebAssembly, behind calls that pass
 * numbers (ADR-0027). scripts/build-audio-wasm.sh links it with the decoders
 * FFmpeg has for them; beam-web/src/lib/matroska/softwareAudio.ts is the other
 * side of it, and the two change together.
 *
 * One instance decodes one track at a time. What a call leaves in memory is
 * good until the next one.
 */
#include <libavcodec/avcodec.h>
#include <libavutil/channel_layout.h>
#include <libavutil/log.h>
#include <libavutil/mem.h>
#include <libavutil/opt.h>

#include "libavcodec/dca_lbr.h"
#include "libavcodec/dca_xll.h"

#define EXPORT(name) __attribute__((export_name(name)))

/*
 * DTS-HD's lossless extension and DTS Express are left out: only the original
 * DTS is known to be free of patents. The decoder refers to them by these
 * names, so defining them here keeps FFmpeg's own out of the module. With
 * `core_only` set, none that decodes is called.
 */
int ff_dca_xll_parse(DCAXllDecoder *s, const uint8_t *data, DCAExssAsset *asset)
{
    return AVERROR_DECODER_NOT_FOUND;
}
int ff_dca_xll_filter_frame(DCAXllDecoder *s, AVFrame *frame)
{
    return AVERROR_DECODER_NOT_FOUND;
}
void ff_dca_xll_flush(DCAXllDecoder *s) {}
void ff_dca_xll_close(DCAXllDecoder *s) {}
int ff_dca_lbr_parse(DCALbrDecoder *s, const uint8_t *data, DCAExssAsset *asset)
{
    return AVERROR_DECODER_NOT_FOUND;
}
int ff_dca_lbr_filter_frame(DCALbrDecoder *s, AVFrame *frame)
{
    return AVERROR_DECODER_NOT_FOUND;
}
void ff_dca_lbr_flush(DCALbrDecoder *s) {}
void ff_dca_lbr_init_tables(void) {}
int ff_dca_lbr_init(DCALbrDecoder *s)
{
    return 0;
}
void ff_dca_lbr_close(DCALbrDecoder *s) {}

static AVCodecContext *context;
static AVPacket *packet;
static AVFrame *frame;
static float *samples;
static unsigned samples_size;

/* Decode AC-3 (0) or DTS (1) from now on. 1 when it can. */
EXPORT("open") int audio_open(int is_dts)
{
    const AVCodec *codec =
        avcodec_find_decoder(is_dts ? AV_CODEC_ID_DTS : AV_CODEC_ID_AC3);

    av_log_set_level(AV_LOG_QUIET);
    avcodec_free_context(&context);
    if (!packet)
        packet = av_packet_alloc();
    if (!frame)
        frame = av_frame_alloc();
    context = avcodec_alloc_context3(codec);
    if (!packet || !frame || !context)
        return 0;
    if (is_dts)
        av_opt_set_int(context->priv_data, "core_only", 1, 0);
    return avcodec_open2(context, codec, NULL) == 0;
}

/* Where to put the `size` bytes of the next frame, or 0. */
EXPORT("input") uint8_t *audio_input(int size)
{
    av_packet_unref(packet);
    return av_new_packet(packet, size) == 0 ? packet->data : NULL;
}

/* Decode the frame at `input`: how many samples each channel has, or 0. */
EXPORT("decode") int audio_decode(void)
{
    if (avcodec_send_packet(context, packet) < 0 ||
        avcodec_receive_frame(context, frame) < 0 ||
        frame->format != AV_SAMPLE_FMT_FLTP)
        return 0;
    int channels = frame->ch_layout.nb_channels;
    av_fast_malloc(&samples, &samples_size,
                   sizeof(float) * channels * frame->nb_samples);
    if (!samples)
        return 0;
    for (int channel = 0; channel < channels; channel++) {
        const float *from = (const float *)frame->extended_data[channel];
        for (int i = 0; i < frame->nb_samples; i++)
            samples[i * channels + channel] = from[i];
    }
    return frame->nb_samples;
}

/* What the last frame decoded to: its samples, channel by channel for each
 * moment, how many moments a second has, and which channels there are, as
 * FFmpeg's AV_CH_* bits, in whose order they come. */
EXPORT("samples") const float *audio_samples(void)
{
    return samples;
}
EXPORT("rate") int audio_rate(void)
{
    return frame->sample_rate;
}
EXPORT("layout") unsigned audio_layout(void)
{
    return frame->ch_layout.order == AV_CHANNEL_ORDER_NATIVE
               ? (unsigned)frame->ch_layout.u.mask
               : 0;
}

/* The next frame does not follow the last one. */
EXPORT("reset") void audio_reset(void)
{
    avcodec_flush_buffers(context);
}
