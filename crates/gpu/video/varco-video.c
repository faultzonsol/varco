// The pictures of a video, decoded by the graphics card and left there (Linux, VA-API).
//
// A program of its own beside FFmpeg's, whose libraries it uses: a driver that crashes takes
// this down and not the app, which goes on with FFmpeg's own decoders. The pictures leave as
// DMA-BUFs over a socket: nothing is copied.
//
//   varco-video <render node> <from, seconds> <format or -> <file, or pipe:0>
//   varco-video <render node>
//
// Its output is the socket. The second says what the card decodes, a line each: the codec, its
// bits, the largest width and height.
//
// A video comes from any site: before its first byte is read, the file and the card are open and
// the process gives up everything else (`lock_in`).
//
// After the last picture it sends one byte. Ends with 0 when the video is over, 3 when the card
// cannot decode it (nothing was sent), and 4 when it gave up on the way.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <poll.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <unistd.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_drm.h>
#include <libavutil/pixdesc.h>
#include <va/va.h>
#include <va/va_drm.h>

#include "lock-in.h"

enum { NOT_HERE = 3, GAVE_UP = 4, PLANES = 4 };
// Pictures the app may hold at a time; the decoder's own references come on top.
// More than it ever does (six queued, and those on their way to the screen): a decoder that waits
// for one back looks like one that hangs.
enum { HELD = 16 };

// What the app reads: crates/gpu/src/decoder.rs.
struct picture {
    double at;              // seconds
    uint32_t width, height; // of what is to be seen
    uint32_t x, y;          // where it begins
    uint32_t coded_width, coded_height;
    uint32_t format;        // DRM's: NV12, P010
    uint32_t planes;
    uint32_t matrix;        // H.273's numbers, 2: not said
    uint32_t full_range;
    uint64_t modifier;
    uint32_t file[PLANES];  // which of the files that come with it
    uint32_t offset[PLANES], pitch[PLANES];
    uint32_t files;
    uint32_t place;         // its number: what the app says when it is done with it
};

static const int sock = STDOUT_FILENO;
// The pictures the app has: the decoder would write the next ones over those it is given back.
static AVFrame *held[HELD];
static int holding;

static void die(int code, const char *what, int err) {
    char why[128] = "";
    if (err < 0) av_strerror(err, why, sizeof why);
    fprintf(stderr, "%s %s\n", what, why);
    exit(code);
}

// The app says which pictures it is done with, a byte for each. Waits while it holds too many.
static void take_back(void) {
    for (;;) {
        struct pollfd wait = { .fd = sock, .events = POLLIN };
        int n = poll(&wait, 1, holding >= HELD ? -1 : 0);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return;
        unsigned char bytes[64];
        ssize_t got = recv(sock, bytes, sizeof bytes, 0);
        if (got <= 0) exit(0); // The app is done with it.
        for (ssize_t i = 0; i < got; i++)
            if (bytes[i] < HELD && held[bytes[i]]) {
                av_frame_free(&held[bytes[i]]);
                holding--;
            }
    }
}

// After `take_back`: there is a place.
static void send_picture(AVFrame *frame, double at) {
    uint32_t place = 0;
    while (held[place]) place++;
    AVFrame *drm = av_frame_alloc();
    drm->format = AV_PIX_FMT_DRM_PRIME;
    int err = av_hwframe_map(drm, frame, AV_HWFRAME_MAP_READ | AV_HWFRAME_MAP_DIRECT);
    if (err < 0) die(GAVE_UP, "map:", err);
    const AVDRMFrameDescriptor *desc = (const AVDRMFrameDescriptor *)drm->data[0];
    const AVHWFramesContext *frames = (const AVHWFramesContext *)frame->hw_frames_ctx->data;

    struct picture p = {
        .at = at,
        .width = frame->width - frame->crop_left - frame->crop_right,
        .height = frame->height - frame->crop_top - frame->crop_bottom,
        .x = frame->crop_left,
        .y = frame->crop_top,
        .coded_width = frames->width,
        .coded_height = frames->height,
        .format = frames->sw_format == AV_PIX_FMT_NV12 ? 0x3231564e : 0x30313050,
        .matrix = frame->colorspace,
        .full_range = frame->color_range == AVCOL_RANGE_JPEG,
        .modifier = desc->objects[0].format_modifier,
        .place = place,
    };
    for (int l = 0; l < desc->nb_layers; l++)
        for (int i = 0; i < desc->layers[l].nb_planes && p.planes < PLANES; i++) {
            const AVDRMPlaneDescriptor *plane = &desc->layers[l].planes[i];
            p.file[p.planes] = plane->object_index;
            p.offset[p.planes] = plane->offset;
            p.pitch[p.planes] = plane->pitch;
            p.planes++;
        }
    int fds[AV_DRM_MAX_PLANES];
    p.files = desc->nb_objects;
    for (int i = 0; i < desc->nb_objects; i++) fds[i] = desc->objects[i].fd;

    struct iovec part = { .iov_base = &p, .iov_len = sizeof p };
    char control[CMSG_SPACE(sizeof fds)] = { 0 };
    struct msghdr message = {
        .msg_iov = &part, .msg_iovlen = 1,
        .msg_control = control, .msg_controllen = CMSG_SPACE(p.files * sizeof(int)),
    };
    struct cmsghdr *head = CMSG_FIRSTHDR(&message);
    head->cmsg_level = SOL_SOCKET;
    head->cmsg_type = SCM_RIGHTS;
    head->cmsg_len = CMSG_LEN(p.files * sizeof(int));
    memcpy(CMSG_DATA(head), fds, p.files * sizeof(int));
    while (sendmsg(sock, &message, MSG_NOSIGNAL) < 0)
        if (errno != EINTR) exit(0);
    av_frame_free(&drm);
    held[place] = av_frame_clone(frame);
    if (!held[place]) die(GAVE_UP, "memory", 0);
    holding++;
}

static enum AVPixelFormat on_the_card(AVCodecContext *codec, const enum AVPixelFormat *formats) {
    for (; *formats != AV_PIX_FMT_NONE; formats++)
        if (*formats == AV_PIX_FMT_VAAPI) return *formats;
    return AV_PIX_FMT_NONE;
}

// What the card decodes.
static int list(const char *node) {
    static const struct { VAProfile profile; const char *codec; int bits; unsigned colours; } all[] = {
        { VAProfileH264High, "h264", 8, VA_RT_FORMAT_YUV420 },
        { VAProfileHEVCMain, "hevc", 8, VA_RT_FORMAT_YUV420 },
        { VAProfileHEVCMain10, "hevc", 10, VA_RT_FORMAT_YUV420_10 },
        { VAProfileVP8Version0_3, "vp8", 8, VA_RT_FORMAT_YUV420 },
        { VAProfileVP9Profile0, "vp9", 8, VA_RT_FORMAT_YUV420 },
        { VAProfileVP9Profile2, "vp9", 10, VA_RT_FORMAT_YUV420_10 },
        { VAProfileAV1Profile0, "av1", 8, VA_RT_FORMAT_YUV420 },
        { VAProfileAV1Profile0, "av1", 10, VA_RT_FORMAT_YUV420_10 },
    };
    int file = open(node, O_RDWR | O_CLOEXEC), major, minor;
    if (file < 0) return NOT_HERE;
    VADisplay card = vaGetDisplayDRM(file);
    if (!card) return NOT_HERE;
    vaSetInfoCallback(card, NULL, NULL);
    vaSetErrorCallback(card, NULL, NULL);
    if (vaInitialize(card, &major, &minor) != VA_STATUS_SUCCESS) return NOT_HERE;
    for (size_t i = 0; i < sizeof all / sizeof *all; i++) {
        VAConfigAttrib colours = { .type = VAConfigAttribRTFormat };
        VAConfigID config;
        if (vaGetConfigAttributes(card, all[i].profile, VAEntrypointVLD, &colours, 1) != VA_STATUS_SUCCESS ||
            colours.value == VA_ATTRIB_NOT_SUPPORTED || !(colours.value & all[i].colours)) continue;
        colours.value = all[i].colours;
        if (vaCreateConfig(card, all[i].profile, VAEntrypointVLD, &colours, 1, &config) != VA_STATUS_SUCCESS) continue;
        VASurfaceAttrib about[64];
        unsigned count = sizeof about / sizeof *about, width = 0, height = 0;
        if (vaQuerySurfaceAttributes(card, config, about, &count) == VA_STATUS_SUCCESS)
            for (unsigned n = 0; n < count; n++) {
                if (about[n].type == VASurfaceAttribMaxWidth) width = about[n].value.value.i;
                if (about[n].type == VASurfaceAttribMaxHeight) height = about[n].value.value.i;
            }
        if (width && height) printf("%s %d %u %u\n", all[i].codec, all[i].bits, width, height);
        vaDestroyConfig(card, config);
    }
    return 0;
}

int main(int argc, char **argv) {
    // Whatever else the app had open is not for here.
    syscall(SYS_close_range, 3, ~0U, 0);
    if (argc == 2) return list(argv[1]);
    if (argc != 5) return NOT_HERE;
    double from = atof(argv[2]);
    // Only why it ends is written: nobody reads that before.
    av_log_set_level(AV_LOG_QUIET);

    AVBufferRef *card = NULL;
    int err = av_hwdevice_ctx_create(&card, AV_HWDEVICE_TYPE_VAAPI, argv[1], NULL, 0);
    if (err < 0) die(NOT_HERE, "driver:", err);

    AVFormatContext *input = NULL;
    AVDictionary *options = NULL;
    const AVInputFormat *format = strcmp(argv[3], "-") ? av_find_input_format(argv[3]) : NULL;
    const char *source = argv[4];
    if (format) { // Fed as it goes: nothing is to be looked at ahead.
        av_dict_set(&options, "probesize", "32", 0);
        av_dict_set(&options, "analyzeduration", "0", 0);
    } else {
        int file = open(source, O_RDONLY | O_CLOEXEC);
        if (file < 0) die(NOT_HERE, "open:", AVERROR(errno));
        av_dict_set_int(&options, "fd", file, 0);
        source = "fd:";
    }
    if ((err = lock_in()) != 0) die(NOT_HERE, "cannot be locked in:", AVERROR(err));
    err = avformat_open_input(&input, source, format, &options);
    if (err < 0) die(NOT_HERE, "open:", err);
    if (!format && (err = avformat_find_stream_info(input, NULL)) < 0) die(NOT_HERE, "streams:", err);

    const AVCodec *decoder = NULL;
    int track = av_find_best_stream(input, AVMEDIA_TYPE_VIDEO, -1, -1, &decoder, 0);
    if (track < 0) die(NOT_HERE, "no pictures", 0);
    AVStream *stream = input->streams[track];
    // FFmpeg's own decoders are those the card is behind: not libdav1d or libvpx.
    void *next = NULL;
    const AVCodec *each, *ours = NULL;
    while (!ours && (each = av_codec_iterate(&next))) {
        if (each->id != stream->codecpar->codec_id || !av_codec_is_decoder(each)) continue;
        const AVCodecHWConfig *way;
        for (int i = 0; (way = avcodec_get_hw_config(each, i)); i++)
            if (way->device_type == AV_HWDEVICE_TYPE_VAAPI &&
                way->methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX) ours = each;
    }
    if (!ours) die(NOT_HERE, "no decoder on the card", 0);

    AVCodecContext *codec = avcodec_alloc_context3(ours);
    if (avcodec_parameters_to_context(codec, stream->codecpar) < 0) die(NOT_HERE, "parameters", 0);
    codec->hw_device_ctx = card;
    codec->max_pixels = 8192 * 4352;
    codec->get_format = on_the_card;
    codec->pkt_timebase = stream->time_base;
    codec->thread_count = 1;
    codec->extra_hw_frames = HELD + 2;
    codec->flags |= AV_CODEC_FLAG_UNALIGNED;
    codec->apply_cropping = 0;
    if ((err = avcodec_open2(codec, ours, NULL)) < 0) die(NOT_HERE, "decoder:", err);

    double base = av_q2d(stream->time_base);
    // A file's times are from its start, a pipe's as they are.
    double start = format || input->start_time == AV_NOPTS_VALUE ? 0 : input->start_time / (double)AV_TIME_BASE;
    if (!format && from > 0) av_seek_frame(input, track, (int64_t)((from + start) / base), AVSEEK_FLAG_BACKWARD);

    AVPacket *packet = av_packet_alloc();
    AVFrame *frame = av_frame_alloc(), *before = av_frame_alloc();
    double step = stream->avg_frame_rate.num ? av_q2d(av_inv_q(stream->avg_frame_rate)) : 1 / 30.0;
    double at = from, before_at = 0;
    int sent = 0, over = 0, wrong = 0;
    while (!over) {
        err = av_read_frame(input, packet);
        if (err < 0) over = 1;
        else if (packet->stream_index != track) {
            av_packet_unref(packet);
            continue;
        }
        err = avcodec_send_packet(codec, over ? NULL : packet);
        av_packet_unref(packet);
        if (err < 0 && err != AVERROR_EOF && ++wrong > 30) die(sent ? GAVE_UP : NOT_HERE, "decode:", err);
        while ((err = avcodec_receive_frame(codec, frame)) >= 0) {
            if (frame->format != AV_PIX_FMT_VAAPI) die(sent ? GAVE_UP : NOT_HERE, "not on the card", 0);
            wrong = 0;
            int64_t pts = frame->best_effort_timestamp;
            at = pts == AV_NOPTS_VALUE ? at + step : pts * base - start;
            if (at < from - 0.002) {
                // The picture that is up at `from` may have begun before.
                av_frame_unref(before);
                av_frame_move_ref(before, frame);
                before_at = at;
                continue;
            }
            if (!sent && before->buf[0] && at > from + 0.002) {
                take_back();
                send_picture(before, format ? before_at : from);
                sent = 1;
            }
            av_frame_unref(before);
            take_back();
            send_picture(frame, at);
            sent = 1;
            av_frame_unref(frame);
        }
        if (err != AVERROR(EAGAIN) && err != AVERROR_EOF) die(sent ? GAVE_UP : NOT_HERE, "decode:", err);
    }
    if (!sent && before->buf[0]) {
        send_picture(before, format ? before_at : from);
        sent = 1;
    }
    // After its first error the decoder may leave out what it is given without another word.
    if (!sent) die(NOT_HERE, "no picture came", 0);
    // Said, and not left to the socket's end: a program that dies ends it too. The pictures the
    // app still has stay good, each holds its memory.
    take_back();
    while (send(sock, "", 1, MSG_NOSIGNAL) < 0 && errno == EINTR) {}
    return 0;
}
