#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "multiplexer.h"

enum {
    BUFFER_CAP = 4096,
    STEPS_MAX = 64,
    EVENTS_MAX = 16,
    FIRST_PID = 1000
};

typedef struct resize_event {
    uint32_t pane_id;
    uint32_t width;
    uint32_t height;
} resize_event;

typedef struct host_log {
    resize_event resizes[EVENTS_MAX];
    size_t resize_count;
    uint32_t closes[EVENTS_MAX];
    size_t close_count;
} host_log;

static uint32_t read_u32_le(const uint8_t *bytes)
{
    return (uint32_t)bytes[0]
        | ((uint32_t)bytes[1] << 8)
        | ((uint32_t)bytes[2] << 16)
        | ((uint32_t)bytes[3] << 24);
}

static int verify_records(const uint8_t *buf, size_t len, uint32_t count)
{
    size_t offset = 0;
    for (uint32_t index = 0; index < count; index++) {
        if (len - offset < 4) {
            return -1;
        }
        uint32_t rec_len = read_u32_le(buf + offset);
        offset += 4;
        if (len - offset < rec_len) {
            return -1;
        }
        offset += rec_len;
    }
    return offset == len ? 0 : -1;
}

static int print_reply_lines(const uint8_t *buf, size_t len, uint32_t line_count)
{
    size_t offset = 0;
    for (uint32_t index = 0; index < line_count; index++) {
        if (len - offset < 4) {
            fprintf(stderr, "truncated reply line header\n");
            return -1;
        }
        uint32_t line_len = read_u32_le(buf + offset);
        offset += 4;
        if (len - offset < line_len) {
            fprintf(stderr, "truncated reply line body\n");
            return -1;
        }
        if (line_len > 0 && fwrite(buf + offset, 1, line_len, stdout) != line_len) {
            fprintf(stderr, "failed writing reply line\n");
            return -1;
        }
        if (putchar('\n') == EOF) {
            fprintf(stderr, "failed writing newline\n");
            return -1;
        }
        offset += line_len;
    }
    if (offset != len) {
        fprintf(stderr, "trailing bytes in reply buffer\n");
        return -1;
    }
    return 0;
}

static int handle_request(mux_engine *engine, host_log *log, uint64_t *now_ms,
                          uint32_t *next_pid, const mux_request *request,
                          const uint8_t *req_buf, size_t req_len)
{
    if (request->kind == MUX_REQUEST_START_PANE) {
        if (verify_records(req_buf, req_len, request->argument_count) != 0) {
            fprintf(stderr, "invalid request argument records\n");
            return -1;
        }
        int32_t status = mux_complete_started(engine, *now_ms, request->id, *next_pid);
        (*now_ms)++;
        (*next_pid)++;
        if (status != MUX_OK) {
            fprintf(stderr, "mux_complete_started failed: %d\n", (int)status);
            return -1;
        }
        return 0;
    }
    if (request->kind == MUX_REQUEST_RESIZE_PANE) {
        if (request->argument_count != 0 || req_len != 0) {
            fprintf(stderr, "resize request carried arguments\n");
            return -1;
        }
        if (mux_complete_started(engine, *now_ms, request->id, *next_pid) != MUX_ABSENT) {
            fprintf(stderr, "completing resize request did not answer MUX_ABSENT\n");
            return -1;
        }
        if (log->resize_count >= EVENTS_MAX) {
            fprintf(stderr, "too many resize events\n");
            return -1;
        }
        log->resizes[log->resize_count].pane_id = request->pane_id;
        log->resizes[log->resize_count].width = request->width;
        log->resizes[log->resize_count].height = request->height;
        log->resize_count++;
        return 0;
    }
    if (request->kind == MUX_REQUEST_CLOSE_PANE) {
        if (request->width != 0 || request->height != 0 || request->argument_count != 0
            || req_len != 0) {
            fprintf(stderr, "close request carried unexpected fields\n");
            return -1;
        }
        if (mux_complete_started(engine, *now_ms, request->id, *next_pid) != MUX_ABSENT) {
            fprintf(stderr, "completing close request did not answer MUX_ABSENT\n");
            return -1;
        }
        if (log->close_count >= EVENTS_MAX) {
            fprintf(stderr, "too many close events\n");
            return -1;
        }
        log->closes[log->close_count] = request->pane_id;
        log->close_count++;
        return 0;
    }
    fprintf(stderr, "unexpected request kind: %u\n", request->kind);
    return -1;
}

static int run_command(mux_engine *engine, host_log *log, uint64_t *now_ms, uint32_t *next_pid,
                       uint32_t expected_command_id, const char *const *args, size_t arg_count)
{
    mux_bytes argv[16];
    if (arg_count > sizeof argv / sizeof argv[0]) {
        fprintf(stderr, "too many arguments in test command\n");
        return -1;
    }
    for (size_t index = 0; index < arg_count; index++) {
        argv[index].data = (const uint8_t *)args[index];
        argv[index].len = strlen(args[index]);
    }

    int32_t status = mux_submit_command(engine, *now_ms, argv, arg_count);
    (*now_ms)++;
    if (status != MUX_OK) {
        fprintf(stderr, "mux_submit_command failed: %d\n", (int)status);
        return -1;
    }

    for (int step = 0; step < STEPS_MAX; step++) {
        mux_request request;
        uint8_t req_buf[BUFFER_CAP];
        size_t req_len = 0;
        memset(&request, 0, sizeof request);
        status = mux_next_request(engine, &request, req_buf, sizeof req_buf, &req_len);
        if (status == MUX_ABSENT) {
            break;
        }
        if (status != MUX_OK) {
            fprintf(stderr, "mux_next_request failed: %d\n", (int)status);
            return -1;
        }
        if (handle_request(engine, log, now_ms, next_pid, &request, req_buf, req_len) != 0) {
            return -1;
        }
    }

    mux_reply reply;
    uint8_t reply_buf[BUFFER_CAP];
    size_t reply_len = 0;
    memset(&reply, 0, sizeof reply);
    status = mux_next_reply(engine, &reply, reply_buf, sizeof reply_buf, &reply_len);
    if (status != MUX_OK) {
        fprintf(stderr, "mux_next_reply failed: %d\n", (int)status);
        return -1;
    }
    if (reply.has_command_id != 1 || reply.command_id != expected_command_id) {
        fprintf(stderr, "unexpected command id (%u, has=%u), want %u\n",
                reply.command_id, reply.has_command_id, expected_command_id);
        return -1;
    }
    if (reply.status != MUX_REPLY_OK) {
        fprintf(stderr, "command %u returned status %u: %.*s\n", reply.command_id, reply.status,
                (int)reply_len, (const char *)reply_buf);
        return -1;
    }
    if (print_reply_lines(reply_buf, reply_len, reply.line_count) != 0) {
        return -1;
    }
    status = mux_next_reply(engine, &reply, reply_buf, sizeof reply_buf, &reply_len);
    if (status != MUX_ABSENT) {
        fprintf(stderr, "expected no extra reply, got %d\n", (int)status);
        return -1;
    }
    return 0;
}

int main(void)
{
    static const char *const cmd0[] = {
        "new-session", "-d", "-s", "w", "-n", "main", "-x", "80", "-y", "24", "cat", "-"
    };
    static const char *const cmd1[] = {"new-session", "-d", "-s", "b", "cat", "-"};
    static const char *const cmd2[] = {"new-window", "-d", "-t", "w:1", "cat", "-"};
    static const char *const cmd3[] = {"link-window", "-d", "-s", "w:1", "-t", "b:1"};
    static const char *const cmd4[] = {"split-window", "-d", "-t", "w:1"};
    static const char *const cmd5[] = {"list-windows", "-t", "w", "-F", "#{window_id}"};
    static const char *const cmd6[] = {"list-windows", "-t", "b", "-F", "#{window_id}"};
    static const char *const cmd7[] = {
        "list-panes", "-t", "w:1", "-F",
        "#{pane_id} #{pane_width}x#{pane_height} #{pane_left},#{pane_top}"
    };
    static const char *const cmd8[] = {"kill-window", "-t", "w:1"};

    const struct {
        const char *const *args;
        size_t count;
    } commands[] = {
        {cmd0, sizeof cmd0 / sizeof cmd0[0]},
        {cmd1, sizeof cmd1 / sizeof cmd1[0]},
        {cmd2, sizeof cmd2 / sizeof cmd2[0]},
        {cmd3, sizeof cmd3 / sizeof cmd3[0]},
        {cmd4, sizeof cmd4 / sizeof cmd4[0]},
        {cmd5, sizeof cmd5 / sizeof cmd5[0]},
        {cmd6, sizeof cmd6 / sizeof cmd6[0]},
        {cmd7, sizeof cmd7 / sizeof cmd7[0]}
    };

    mux_limits limits = {16, 32, 64, 64, 16, 64};
    mux_engine *engine = NULL;
    int32_t status = mux_engine_create(&limits, &engine);
    if (status != MUX_OK || engine == NULL) {
        fprintf(stderr, "mux_engine_create failed: %d\n", (int)status);
        return 1;
    }

    uint64_t deadline = 0;
    if (mux_deadline(engine, &deadline) != MUX_ABSENT) {
        fprintf(stderr, "expected absent deadline\n");
        mux_engine_free(engine);
        return 1;
    }

    host_log log;
    memset(&log, 0, sizeof log);
    uint64_t now_ms = 0;
    uint32_t next_pid = FIRST_PID;
    for (size_t index = 0; index < sizeof commands / sizeof commands[0]; index++) {
        if (run_command(engine, &log, &now_ms, &next_pid, (uint32_t)index, commands[index].args,
                        commands[index].count) != 0) {
            mux_engine_free(engine);
            return 1;
        }
    }

    if (log.resize_count != 1 || log.resizes[0].pane_id != 2
        || log.resizes[0].width != 80 || log.resizes[0].height != 12) {
        fprintf(stderr, "unexpected resize events: count=%zu pane=%u size=%ux%u\n",
                log.resize_count, log.resizes[0].pane_id,
                log.resizes[0].width, log.resizes[0].height);
        mux_engine_free(engine);
        return 1;
    }
    if (log.close_count != 0) {
        fprintf(stderr, "unexpected close events before kill-window: %zu\n", log.close_count);
        mux_engine_free(engine);
        return 1;
    }

    if (run_command(engine, &log, &now_ms, &next_pid, 8, cmd8,
                    sizeof cmd8 / sizeof cmd8[0]) != 0) {
        mux_engine_free(engine);
        return 1;
    }
    if (log.close_count != 2 || log.closes[0] != 2 || log.closes[1] != 3) {
        fprintf(stderr, "unexpected close events: count=%zu panes=[%u,%u]\n",
                log.close_count, log.closes[0], log.closes[1]);
        mux_engine_free(engine);
        return 1;
    }

    mux_engine_free(engine);
    mux_engine_free(NULL);
    return 0;
}
