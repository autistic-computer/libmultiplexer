#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "multiplexer.h"

enum {
    BUFFER_CAP = 8192,
    STEPS_MAX = 128,
    IDS_CAP = 64,
    FIRST_PID = 1000
};

typedef struct host_state {
    mux_engine *engine;
    uint64_t now_ms;
    uint32_t next_pid;
    int refuse_next_start;
} host_state;

static uint32_t read_u32_le(const uint8_t *bytes)
{
    return (uint32_t)bytes[0]
        | ((uint32_t)bytes[1] << 8)
        | ((uint32_t)bytes[2] << 16)
        | ((uint32_t)bytes[3] << 24);
}

static int next_record(const uint8_t *buf, size_t len, size_t *offset,
                       const uint8_t **out_data, size_t *out_len)
{
    if (len - *offset < 4) {
        fprintf(stderr, "truncated record header\n");
        return -1;
    }
    uint32_t rec_len = read_u32_le(buf + *offset);
    *offset += 4;
    if (len - *offset < (size_t)rec_len) {
        fprintf(stderr, "truncated record body\n");
        return -1;
    }
    *out_data = buf + *offset;
    *out_len = (size_t)rec_len;
    *offset += (size_t)rec_len;
    return 0;
}

static void print_escaped(const uint8_t *bytes, size_t len)
{
    for (size_t index = 0; index < len; index++) {
        uint8_t byte = bytes[index];
        if (byte == '\\') {
            fputs("\\\\", stdout);
        } else if (byte == '\n') {
            fputs("\\n", stdout);
        } else if (byte == '\r') {
            fputs("\\r", stdout);
        } else if (byte == '\t') {
            fputs("\\t", stdout);
        } else if (byte >= 0x20 && byte <= 0x7e) {
            putchar((int)byte);
        } else {
            printf("\\x%02x", (unsigned int)byte);
        }
    }
}

static mux_bytes bytes_of(const char *text)
{
    mux_bytes out;
    out.data = (const uint8_t *)text;
    out.len = strlen(text);
    return out;
}

static int bytes_equal(const uint8_t *bytes, size_t len, const char *expected)
{
    size_t expected_len = strlen(expected);
    return len == expected_len && (len == 0 || memcmp(bytes, expected, len) == 0);
}

static int print_and_handle_request(host_state *host, const mux_request *req,
                                    const uint8_t *buf, size_t len)
{
    size_t offset = 0;
    const uint8_t *rec = NULL;
    size_t rec_len = 0;

    if (req->kind == MUX_REQUEST_START_PANE) {
        const uint8_t *args_start = buf;
        for (uint32_t i = 0; i < req->argument_count; i++) {
            if (next_record(buf, len, &offset, &rec, &rec_len) != 0) {
                return -1;
            }
        }
        size_t args_end = offset;
        const uint8_t *shell = NULL;
        size_t shell_len = 0;
        if (next_record(buf, len, &offset, &shell, &shell_len) != 0) {
            return -1;
        }
        const uint8_t *dir = NULL;
        size_t dir_len = 0;
        int has_dir = (req->flags & MUX_REQ_FLAG_HAS_DIRECTORY) != 0;
        if (has_dir && next_record(buf, len, &offset, &dir, &dir_len) != 0) {
            return -1;
        }
        size_t env_start = offset;
        for (uint32_t i = 0; i < req->env_count * 2u; i++) {
            if (next_record(buf, len, &offset, &rec, &rec_len) != 0) {
                return -1;
            }
        }
        size_t env_end = offset;
        if (offset != len) {
            fprintf(stderr, "trailing bytes in start_pane payload\n");
            return -1;
        }
        const char *mode_name = NULL;
        if (req->mode == MUX_PANE_START_LOGIN_SHELL) {
            mode_name = "login";
        } else if (req->mode == MUX_PANE_START_SHELL_COMMAND) {
            mode_name = "shell";
        } else if (req->mode == MUX_PANE_START_DIRECT) {
            mode_name = "direct";
        } else {
            fprintf(stderr, "unexpected start_pane mode: %u\n", (unsigned int)req->mode);
            return -1;
        }
        printf("REQ id=%llu start_pane pane=%%%u size=%ux%u mode=%s shell=",
               (unsigned long long)req->id, (unsigned int)req->pane_id,
               (unsigned int)req->width, (unsigned int)req->height, mode_name);
        print_escaped(shell, shell_len);
        fputs(" dir=", stdout);
        if (has_dir) {
            print_escaped(dir, dir_len);
        } else {
            putchar('-');
        }
        fputs(" args=[", stdout);
        size_t arg_off = 0;
        for (uint32_t i = 0; i < req->argument_count; i++) {
            if (i > 0) {
                putchar(',');
            }
            if (next_record(args_start, args_end, &arg_off, &rec, &rec_len) != 0) {
                return -1;
            }
            print_escaped(rec, rec_len);
        }
        fputs("] env=[", stdout);
        size_t env_off = env_start;
        for (uint32_t i = 0; i < req->env_count; i++) {
            const uint8_t *k = NULL;
            size_t k_len = 0;
            const uint8_t *v = NULL;
            size_t v_len = 0;
            if (i > 0) {
                putchar(',');
            }
            if (next_record(buf, env_end, &env_off, &k, &k_len) != 0
                || next_record(buf, env_end, &env_off, &v, &v_len) != 0) {
                return -1;
            }
            print_escaped(k, k_len);
            putchar('=');
            print_escaped(v, v_len);
        }
        puts("]");

        int32_t status = MUX_OK;
        if (host->refuse_next_start) {
            host->refuse_next_start = 0;
            const char *reason = "spawn refused";
            status = mux_complete_failed(host->engine, host->now_ms, req->id,
                                         (const uint8_t *)reason, strlen(reason));
        } else {
            uint32_t pid = host->next_pid;
            host->next_pid += 1;
            status = mux_complete_started(host->engine, host->now_ms, req->id, pid);
        }
        host->now_ms += 10;
        if (status != MUX_OK) {
            fprintf(stderr, "start_pane completion failed: %d\n", (int)status);
            return -1;
        }
        return 0;
    }

    if (req->kind == MUX_REQUEST_RESIZE_PANE) {
        if (req->needs_completion != 0 || len != 0) {
            fprintf(stderr, "unexpected fields on resize_pane\n");
            return -1;
        }
        if (mux_complete_started(host->engine, host->now_ms, req->id, host->next_pid)
            != MUX_ABSENT) {
            fprintf(stderr, "completing resize_pane did not answer MUX_ABSENT\n");
            return -1;
        }
        printf("REQ id=%llu resize_pane pane=%%%u size=%ux%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id,
               (unsigned int)req->width, (unsigned int)req->height);
        return 0;
    }

    if (req->kind == MUX_REQUEST_WRITE_PANE) {
        printf("REQ id=%llu write_pane pane=%%%u data=",
               (unsigned long long)req->id, (unsigned int)req->pane_id);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    }

    if (req->kind == MUX_REQUEST_CLOSE_PANE) {
        if (req->needs_completion != 0 || len != 0) {
            fprintf(stderr, "unexpected fields on close_pane\n");
            return -1;
        }
        if (mux_complete_started(host->engine, host->now_ms, req->id, host->next_pid)
            != MUX_ABSENT) {
            fprintf(stderr, "completing close_pane did not answer MUX_ABSENT\n");
            return -1;
        }
        printf("REQ id=%llu close_pane pane=%%%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id);
        return 0;
    }

    if (req->kind == MUX_REQUEST_GLOB_PATHS) {
        printf("REQ id=%llu glob_paths pattern=", (unsigned long long)req->id);
        print_escaped(buf, len);
        putchar('\n');
        mux_bytes matched;
        matched.data = buf;
        matched.len = len;
        int32_t status = mux_complete_glob(host->engine, host->now_ms, req->id, &matched, 1);
        host->now_ms += 10;
        if (status != MUX_OK) {
            fprintf(stderr, "mux_complete_glob failed: %d\n", (int)status);
            return -1;
        }
        return 0;
    }

    if (req->kind == MUX_REQUEST_READ_FILE) {
        printf("REQ id=%llu read_file path=", (unsigned long long)req->id);
        print_escaped(buf, len);
        putchar('\n');
        if (!bytes_equal(buf, len, "/etc/mux.conf")) {
            fprintf(stderr, "unexpected read_file path\n");
            return -1;
        }
        const char *contents =
            "set-option -g @from_file loaded\n"
            "set-hook -g pane-exited 'set-option -g -F @exited \"#{hook_pane}:#{pane_dead_status}\"'\n";
        int32_t status = mux_complete_file_read(host->engine, host->now_ms, req->id,
                                                (const uint8_t *)contents, strlen(contents));
        host->now_ms += 10;
        if (status != MUX_OK) {
            fprintf(stderr, "mux_complete_file_read failed: %d\n", (int)status);
            return -1;
        }
        return 0;
    }

    if (req->kind == MUX_REQUEST_RUN_JOB) {
        const uint8_t *cmd = NULL;
        size_t cmd_len = 0;
        const uint8_t *dir = NULL;
        size_t dir_len = 0;
        int has_dir = (req->flags & MUX_REQ_FLAG_HAS_DIRECTORY) != 0;
        if (next_record(buf, len, &offset, &cmd, &cmd_len) != 0) {
            return -1;
        }
        if (has_dir && next_record(buf, len, &offset, &dir, &dir_len) != 0) {
            return -1;
        }
        for (uint32_t i = 0; i < req->env_count * 2u; i++) {
            if (next_record(buf, len, &offset, &rec, &rec_len) != 0) {
                return -1;
            }
        }
        if (offset != len) {
            fprintf(stderr, "trailing bytes in run_job payload\n");
            return -1;
        }
        const char *stderr_name = NULL;
        if (req->mode == MUX_JOB_STDERR_DISCARD) {
            stderr_name = "discard";
        } else if (req->mode == MUX_JOB_STDERR_CAPTURE) {
            stderr_name = "capture";
        } else {
            fprintf(stderr, "unexpected run_job stderr mode: %u\n", (unsigned int)req->mode);
            return -1;
        }
        const char *out_mode_name = NULL;
        if (req->job_output_mode == MUX_JOB_OUTPUT_ON_EXIT) {
            out_mode_name = "on_exit";
        } else if (req->job_output_mode == MUX_JOB_OUTPUT_STREAM) {
            out_mode_name = "stream";
        } else {
            fprintf(stderr, "unexpected run_job output mode: %u\n",
                    (unsigned int)req->job_output_mode);
            return -1;
        }
        printf("REQ id=%llu run_job cmd=", (unsigned long long)req->id);
        print_escaped(cmd, cmd_len);
        fputs(" dir=", stdout);
        if (has_dir) {
            print_escaped(dir, dir_len);
        } else {
            putchar('-');
        }
        printf(" env=%u stderr=%s out=%s\n", (unsigned int)req->env_count,
               stderr_name, out_mode_name);

        if (req->job_output_mode == MUX_JOB_OUTPUT_STREAM) {
            if (bytes_equal(cmd, cmd_len, "echo stream")) {
                const char *chunk = "live-line\n";
                int32_t out_rc = mux_submit_job_output(
                    host->engine, host->now_ms, req->id,
                    (const uint8_t *)chunk, strlen(chunk));
                host->now_ms += 10;
                if (out_rc != MUX_OK) {
                    fprintf(stderr, "mux_submit_job_output failed: %d\n", (int)out_rc);
                    return -1;
                }
                return 0;
            }
            fprintf(stderr, "unexpected streaming run_job command\n");
            return -1;
        }

        const char *job_out = NULL;
        if (bytes_equal(cmd, cmd_len, "echo hi")) {
            job_out = "job-hi\n";
        } else if (bytes_equal(cmd, cmd_len, "echo later")) {
            job_out = "delayed-ok\n";
        } else {
            fprintf(stderr, "unexpected run_job command\n");
            return -1;
        }
        int32_t status = mux_complete_job(host->engine, host->now_ms, req->id, 0,
                                          (const uint8_t *)job_out, strlen(job_out));
        host->now_ms += 10;
        if (status != MUX_OK) {
            fprintf(stderr, "mux_complete_job failed: %d\n", (int)status);
            return -1;
        }
        return 0;
    }

    if (req->kind == MUX_REQUEST_CANCEL_JOB) {
        printf("REQ id=%llu cancel_job target=%llu\n",
               (unsigned long long)req->id, (unsigned long long)req->target_request_id);
        return 0;
    }

    if (req->kind == MUX_REQUEST_CLEAR_PANE_HISTORY) {
        printf("REQ id=%llu clear_pane_history pane=%%%u mode=%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id,
               (unsigned int)req->mode);
        int32_t status = mux_complete_clear_pane_history(host->engine, host->now_ms, req->id);
        host->now_ms += 10;
        if (status != MUX_OK) {
            fprintf(stderr, "mux_complete_clear_pane_history failed: %d\n", (int)status);
            return -1;
        }
        return 0;
    }

    if (req->kind == MUX_REQUEST_TRIM_PANE_HISTORY) {
        printf("REQ id=%llu trim_pane_history pane=%%%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id);
        int32_t status = mux_complete_trim_pane_history(host->engine, host->now_ms, req->id);
        host->now_ms += 10;
        if (status != MUX_OK) {
            fprintf(stderr, "mux_complete_trim_pane_history failed: %d\n", (int)status);
            return -1;
        }
        return 0;
    }

    if (req->kind == MUX_REQUEST_CLIENT_BYTES) {
        const char *kind_name =
            req->mode == MUX_CLIENT_BYTES_CONTROL ? "control" : "reply";
        printf("REQ id=%llu client_bytes client=%u kind=%s data=",
               (unsigned long long)req->id, (unsigned int)req->client_id, kind_name);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    }

    if (req->kind == MUX_REQUEST_SET_CLIPBOARD) {
        printf("REQ id=%llu set_clipboard ", (unsigned long long)req->id);
        if ((req->flags & MUX_REQ_FLAG_HAS_CLIENT) != 0) {
            printf("client=%u data=", (unsigned int)req->client_id);
        } else {
            fputs("client=- data=", stdout);
        }
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    }

    if (req->kind == MUX_REQUEST_REDRAW_CLIENT) {
        printf("REQ id=%llu redraw_client client=%u scope=%u\n",
               (unsigned long long)req->id, (unsigned int)req->client_id,
               (unsigned int)req->mode);
        return 0;
    }

    if (req->kind == MUX_REQUEST_QUERY_TERMINAL_COLOURS) {
        printf("REQ id=%llu query_terminal_colours client=%u\n",
               (unsigned long long)req->id, (unsigned int)req->client_id);
        return 0;
    }

    if (req->kind == MUX_REQUEST_CAPTURE_PANE) {
        printf("REQ id=%llu capture_pane pane=%%%u src=%u scr=%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id,
               (unsigned int)req->capture.source_kind,
               (unsigned int)req->capture.screen);
        const char *captured = "line1\nline2\n";
        int32_t status = mux_complete_pane_captured(
            host->engine, host->now_ms, req->id, MUX_CAPTURE_RESULT_BYTES,
            (const uint8_t *)captured, strlen(captured));
        host->now_ms += 10;
        if (status != MUX_OK) {
            fprintf(stderr, "mux_complete_pane_captured failed: %d\n", (int)status);
            return -1;
        }
        return 0;
    }

    if (req->kind == MUX_REQUEST_OPEN_POPUP) {
        printf("REQ id=%llu open_popup client=%u size=%ux%u mode=%u args=%u\n",
               (unsigned long long)req->id, (unsigned int)req->client_id,
               (unsigned int)req->width, (unsigned int)req->height,
               (unsigned int)req->mode, (unsigned int)req->argument_count);
        int32_t status = mux_complete_popup_opened(host->engine, host->now_ms, req->id);
        host->now_ms += 10;
        if (status != MUX_OK) {
            fprintf(stderr, "mux_complete_popup_opened failed: %d\n", (int)status);
            return -1;
        }
        return 0;
    }

    if (req->kind == MUX_REQUEST_WRITE_POPUP) {
        printf("REQ id=%llu write_popup client=%u data=",
               (unsigned long long)req->id, (unsigned int)req->client_id);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    }

    if (req->kind == MUX_REQUEST_CLOSE_POPUP) {
        printf("REQ id=%llu close_popup client=%u\n",
               (unsigned long long)req->id, (unsigned int)req->client_id);
        return 0;
    }

    if (req->kind == MUX_REQUEST_LOOKUP_ACCOUNT) {
        printf("REQ id=%llu lookup_account mode=%u name=",
               (unsigned long long)req->id, (unsigned int)req->mode);
        print_escaped(buf, len);
        putchar('\n');
        int32_t st;
        if (req->mode == MUX_ACCOUNT_USER && len == 5 && memcmp(buf, "alice", 5) == 0) {
            st = mux_complete_account_resolved(
                host->engine, host->now_ms, req->id, 1, 2000,
                (const uint8_t *)"alice", 5);
        } else {
            st = mux_complete_account_resolved(
                host->engine, host->now_ms, req->id, 0, 0, NULL, 0);
        }
        host->now_ms += 10;
        return st == MUX_OK ? 0 : -1;
    }

    if (req->kind == MUX_REQUEST_LOOKUP_ACCOUNT_NAMES) {
        printf("REQ id=%llu lookup_account_names count=%u",
               (unsigned long long)req->id, (unsigned int)req->argument_count);
        if (len != (size_t)req->argument_count * 8 || req->argument_count > 4) {
            fprintf(stderr, "invalid lookup_account_names payload\n");
            return -1;
        }
        mux_account_name_answer answers[4];
        memset(answers, 0, sizeof answers);
        for (uint32_t i = 0; i < req->argument_count; i++) {
            size_t off = (size_t)i * 8;
            uint32_t q_kind = (uint32_t)buf[off]
                | ((uint32_t)buf[off + 1] << 8)
                | ((uint32_t)buf[off + 2] << 16)
                | ((uint32_t)buf[off + 3] << 24);
            uint32_t q_id = (uint32_t)buf[off + 4]
                | ((uint32_t)buf[off + 5] << 8)
                | ((uint32_t)buf[off + 6] << 16)
                | ((uint32_t)buf[off + 7] << 24);
            printf(" (%u:%u)", (unsigned int)q_kind, (unsigned int)q_id);
            if (q_kind == MUX_ACCOUNT_USER && q_id == 1000) {
                answers[i].found = 1;
                answers[i].name = bytes_of("tester");
            } else if (q_kind == MUX_ACCOUNT_USER && q_id == 2000) {
                answers[i].found = 1;
                answers[i].name = bytes_of("alice");
            } else {
                answers[i].found = 0;
            }
        }
        putchar('\n');
        int32_t st = mux_complete_account_names_resolved(
            host->engine, host->now_ms, req->id, answers, req->argument_count);
        host->now_ms += 10;
        return st == MUX_OK ? 0 : -1;
    }

    fprintf(stderr, "unexpected request kind: %u\n", (unsigned int)req->kind);
    return -1;
}

static int print_reply(const mux_reply *reply, const uint8_t *buf, size_t len)
{
    if (reply->has_command_id) {
        printf("REPLY cmd=%u ", (unsigned int)reply->command_id);
    } else {
        fputs("REPLY cmd=- ", stdout);
    }
    if (reply->kind == MUX_REPLY_OK) {
        printf("kind=ok lines=%u\n", (unsigned int)reply->line_count);
        size_t offset = 0;
        for (uint32_t i = 0; i < reply->line_count; i++) {
            const uint8_t *line = NULL;
            size_t line_len = 0;
            if (next_record(buf, len, &offset, &line, &line_len) != 0) {
                return -1;
            }
            fputs("  LINE ", stdout);
            print_escaped(line, line_len);
            putchar('\n');
        }
        if (offset != len) {
            fprintf(stderr, "trailing bytes in reply\n");
            return -1;
        }
        return 0;
    }
    if (reply->kind == MUX_REPLY_EXIT_STATUS) {
        printf("kind=exit_status status=%u lines=%u\n",
               (unsigned int)reply->exit_status, (unsigned int)reply->line_count);
        size_t offset = 0;
        for (uint32_t i = 0; i < reply->line_count; i++) {
            const uint8_t *line = NULL;
            size_t line_len = 0;
            if (next_record(buf, len, &offset, &line, &line_len) != 0) {
                return -1;
            }
            fputs("  LINE ", stdout);
            print_escaped(line, line_len);
            putchar('\n');
        }
        if (offset != len) {
            fprintf(stderr, "trailing bytes in reply\n");
            return -1;
        }
        return 0;
    }
    if (reply->kind == MUX_REPLY_OK_RAW) {
        fputs("kind=ok_raw data=", stdout);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    }
    if (reply->kind == MUX_REPLY_ERROR) {
        fputs("kind=error msg=", stdout);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    }
    if (reply->kind == MUX_REPLY_NOT_BUILT) {
        fputs("kind=not_built msg=", stdout);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    }
    if (reply->kind == MUX_REPLY_CLIENT_CONNECTED) {
        printf("kind=client_connected client=%u\n", (unsigned int)reply->client_id);
        return 0;
    }
    fprintf(stderr, "unexpected reply kind: %u\n", (unsigned int)reply->kind);
    return -1;
}

static int drain(host_state *host)
{
    uint8_t buf[BUFFER_CAP];
    for (int step = 0; step < STEPS_MAX; step++) {
        mux_request req;
        size_t len = 0;
        memset(&req, 0, sizeof req);
        int32_t status = mux_next_request(host->engine, &req, buf, sizeof buf, &len);
        if (status == MUX_ABSENT) {
            break;
        }
        if (status != MUX_OK) {
            fprintf(stderr, "mux_next_request failed: %d\n", (int)status);
            return -1;
        }
        if (print_and_handle_request(host, &req, buf, len) != 0) {
            return -1;
        }
    }
    for (int step = 0; step < STEPS_MAX; step++) {
        mux_reply reply;
        size_t len = 0;
        memset(&reply, 0, sizeof reply);
        int32_t status = mux_next_reply(host->engine, &reply, buf, sizeof buf, &len);
        if (status == MUX_ABSENT) {
            return 0;
        }
        if (status != MUX_OK) {
            fprintf(stderr, "mux_next_reply failed: %d\n", (int)status);
            return -1;
        }
        if (print_reply(&reply, buf, len) != 0) {
            return -1;
        }
    }
    fprintf(stderr, "too many replies to drain\n");
    return -1;
}

static int submit_argv(host_state *host, const mux_caller *caller,
                       const char *const *args, size_t count)
{
    mux_bytes argv[32];
    if (count > sizeof argv / sizeof argv[0]) {
        fprintf(stderr, "too many command arguments\n");
        return -1;
    }
    for (size_t i = 0; i < count; i++) {
        argv[i] = bytes_of(args[i]);
    }
    int32_t status = mux_submit_command(host->engine, host->now_ms, caller, argv, count);
    host->now_ms += 10;
    if (status != MUX_OK) {
        fprintf(stderr, "mux_submit_command failed: %d\n", (int)status);
        return -1;
    }
    return drain(host);
}

static int print_deadline(const mux_engine *engine, int *out_has_deadline, uint64_t *out_at_ms)
{
    uint64_t at_ms = 0;
    int32_t status = mux_deadline(engine, &at_ms);
    if (status == MUX_ABSENT) {
        puts("DEADLINE none");
        *out_has_deadline = 0;
        *out_at_ms = 0;
        return 0;
    }
    if (status != MUX_OK) {
        fprintf(stderr, "mux_deadline failed: %d\n", (int)status);
        return -1;
    }
    printf("DEADLINE %llu\n", (unsigned long long)at_ms);
    *out_has_deadline = 1;
    *out_at_ms = at_ms;
    return 0;
}

static void print_id_list(const char *label, const uint32_t *ids, size_t count)
{
    printf("READ %s=[", label);
    for (size_t i = 0; i < count; i++) {
        if (i > 0) {
            putchar(',');
        }
        printf("%u", (unsigned int)ids[i]);
    }
    puts("]");
}

static int print_read_snapshot(const mux_engine *engine)
{
    uint32_t ids[IDS_CAP];
    size_t len = 0;

    if (mux_read_sessions(engine, ids, IDS_CAP, &len) != MUX_OK) {
        fprintf(stderr, "mux_read_sessions failed\n");
        return -1;
    }
    print_id_list("sessions", ids, len);

    if (mux_read_windows(engine, ids, IDS_CAP, &len) != MUX_OK) {
        fprintf(stderr, "mux_read_windows failed\n");
        return -1;
    }
    print_id_list("windows", ids, len);

    if (mux_read_panes(engine, ids, IDS_CAP, &len) != MUX_OK) {
        fprintf(stderr, "mux_read_panes failed\n");
        return -1;
    }
    print_id_list("panes", ids, len);

    if (mux_read_clients(engine, ids, IDS_CAP, &len) != MUX_OK) {
        fprintf(stderr, "mux_read_clients failed\n");
        return -1;
    }
    print_id_list("clients", ids, len);

    for (size_t i = 0; i < len; i++) {
        mux_client_info info;
        memset(&info, 0, sizeof info);
        if (mux_read_client_info(engine, ids[i], &info) != MUX_OK) {
            fprintf(stderr, "mux_read_client_info failed\n");
            return -1;
        }
        printf("READ client id=%u", (unsigned int)info.id);
        if (info.has_session) {
            printf(" session=%u", (unsigned int)info.session_id);
        } else {
            fputs(" session=-", stdout);
        }
        if (info.has_window) {
            printf(" window=%u idx=%u\n",
                   (unsigned int)info.current_window_id,
                   (unsigned int)info.current_window_index);
        } else {
            puts(" window=- idx=-");
        }
    }
    return 0;
}

static int print_window_snapshot(const mux_engine *engine, uint32_t window_id)
{
    mux_window_info info;
    memset(&info, 0, sizeof info);
    if (mux_read_window_info(engine, window_id, &info) != MUX_OK) {
        fprintf(stderr, "mux_read_window_info failed\n");
        return -1;
    }
    printf("READ window id=%u size=%ux%u active=%%%u count=%u\n",
           (unsigned int)info.id, (unsigned int)info.width,
           (unsigned int)info.height, (unsigned int)info.active_pane_id,
           (unsigned int)info.pane_count);

    mux_pane_rect rects[IDS_CAP];
    size_t len = 0;
    if (mux_read_window_panes(engine, window_id, rects, IDS_CAP, &len) != MUX_OK) {
        fprintf(stderr, "mux_read_window_panes failed\n");
        return -1;
    }
    for (size_t i = 0; i < len; i++) {
        printf("  PANE id=%%%u win=@%u idx=%u rect=%d,%d %ux%u pid=%u flags=%u\n",
               (unsigned int)rects[i].id, (unsigned int)rects[i].window_id,
               (unsigned int)rects[i].index, (int)rects[i].x, (int)rects[i].y,
               (unsigned int)rects[i].width, (unsigned int)rects[i].height,
               (unsigned int)rects[i].pid, (unsigned int)rects[i].flags);
    }
    return 0;
}

static int print_format(const host_state *host, uint32_t pane_id, const char *fmt)
{
    mux_format_target target;
    memset(&target, 0, sizeof target);
    target.has_session = 1;
    target.session_id = 0;
    target.has_window_index = 1;
    target.window_index = 0;
    target.has_pane = 1;
    target.pane_id = pane_id;
    target.has_client = 1;
    target.client_id = 0;

    uint8_t out[BUFFER_CAP];
    size_t len = 0;
    int32_t status = mux_expand_format(host->engine, host->now_ms, &target,
                                       (const uint8_t *)fmt, strlen(fmt),
                                       NULL, 0, out, sizeof out, &len);
    if (status != MUX_OK) {
        fprintf(stderr, "mux_expand_format failed: %d\n", (int)status);
        return -1;
    }
    fputs("EXPAND ", stdout);
    print_escaped(out, len);
    putchar('\n');
    return 0;
}

static int print_client_view(host_state *host, uint32_t client_id, const char *label)
{
    mux_client_view view;
    memset(&view, 0, sizeof view);
    if (mux_build_client_view(host->engine, host->now_ms, client_id, &view) != MUX_OK) {
        fprintf(stderr, "mux_build_client_view failed\n");
        return -1;
    }
    printf("VIEW %s client=%u size=%ux%u win=@%u idx=%u active=%%%u panes=%u runs=%u status=%u\n",
           label, (unsigned int)view.client_id, (unsigned int)view.client_width,
           (unsigned int)view.client_height, (unsigned int)view.window_id,
           (unsigned int)view.window_index, (unsigned int)view.active_pane_id,
           (unsigned int)view.pane_count, (unsigned int)view.run_count,
           (unsigned int)view.status_line_count);

    mux_view_pane panes[IDS_CAP];
    size_t pane_len = 0;
    if (mux_view_panes(host->engine, panes, IDS_CAP, &pane_len) != MUX_OK) {
        fprintf(stderr, "mux_view_panes failed\n");
        return -1;
    }
    for (size_t i = 0; i < pane_len; i++) {
        printf("  VIEW_PANE id=%%%u rect=%d,%d %ux%u active=%u\n",
               (unsigned int)panes[i].pane_id, (int)panes[i].x,
               (int)panes[i].y, (unsigned int)panes[i].width,
               (unsigned int)panes[i].height,
               (unsigned int)((panes[i].flags & MUX_VIEW_PANE_ACTIVE) != 0 ? 1u : 0u));
    }

    size_t runs_needed = 0;
    int32_t runs_rc = mux_view_runs(host->engine, NULL, 0, &runs_needed);
    if (runs_rc != MUX_TOO_SMALL || runs_needed != (size_t)view.run_count) {
        fprintf(stderr, "mux_view_runs size probe mismatch\n");
        return -1;
    }

    if (view.status_line_count > 0) {
        mux_view_status_line sl;
        memset(&sl, 0, sizeof sl);
        if (mux_view_status_line_info(host->engine, 0, &sl) != MUX_OK) {
            fprintf(stderr, "mux_view_status_line_info failed\n");
            return -1;
        }
        uint8_t text_buf[BUFFER_CAP];
        size_t text_len = 0;
        if (mux_view_status_line_text(host->engine, 0, text_buf, sizeof text_buf, &text_len)
            != MUX_OK) {
            fprintf(stderr, "mux_view_status_line_text failed\n");
            return -1;
        }
        mux_view_range ranges[IDS_CAP];
        size_t range_len = 0;
        if (mux_view_status_line_ranges(host->engine, 0, ranges, IDS_CAP, &range_len) != MUX_OK) {
            fprintf(stderr, "mux_view_status_line_ranges failed\n");
            return -1;
        }
        fputs("  VIEW_STATUS text=", stdout);
        print_escaped(text_buf, text_len < 16 ? text_len : 16);
        fputs(" ranges=[", stdout);
        for (size_t i = 0; i < range_len; i++) {
            if (i > 0) {
                putchar(',');
            }
            printf("%u:%u@%u..%u", (unsigned int)ranges[i].target_kind,
                   (unsigned int)ranges[i].target_id, (unsigned int)ranges[i].start,
                   (unsigned int)ranges[i].end);
        }
        puts("]");
    }
    if (view.has_popup_overlay) {
        mux_view_popup pop;
        memset(&pop, 0, sizeof pop);
        if (mux_view_popup_info(host->engine, &pop) != MUX_OK) {
            fprintf(stderr, "mux_view_popup_info failed\n");
            return -1;
        }
        mux_view_span pspans[IDS_CAP];
        size_t pspan_len = 0;
        if (mux_view_popup_title_spans(host->engine, pspans, IDS_CAP, &pspan_len) != MUX_OK) {
            fprintf(stderr, "mux_view_popup_title_spans failed\n");
            return -1;
        }
        uint8_t ptext[BUFFER_CAP];
        size_t ptext_len = 0;
        if (mux_view_popup_title_text(host->engine, ptext, sizeof ptext, &ptext_len) != MUX_OK) {
            fprintf(stderr, "mux_view_popup_title_text failed\n");
            return -1;
        }
        printf("  VIEW_POPUP rect=%u,%u %ux%u border=%u spans=%zu title=",
               (unsigned int)pop.x, (unsigned int)pop.y,
               (unsigned int)pop.width, (unsigned int)pop.height,
               (unsigned int)pop.border_lines, pspan_len);
        for (size_t i = 0; i < pspan_len; i++) {
            if (pspans[i].kind == MUX_SPAN_DRAWN) {
                print_escaped(ptext + pspans[i].text_offset, pspans[i].text_len);
            }
        }
        putchar('\n');
    }
    return 0;
}

static int click_mouse(host_state *host, uint32_t client_id, uint32_t x, uint32_t y)
{
    mux_mouse_event ev;
    memset(&ev, 0, sizeof ev);
    ev.x = x;
    ev.y = y;
    ev.kind = MUX_MOUSE_EVENT_DOWN;
    ev.has_button = 1;
    ev.button = MUX_MOUSE_BUTTON_1;
    ev.encoding = MUX_MOUSE_ENCODING_SGR;
    if (mux_submit_mouse(host->engine, host->now_ms, client_id, &ev) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    ev.kind = MUX_MOUSE_EVENT_UP;
    if (mux_submit_mouse(host->engine, host->now_ms, client_id, &ev) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    return drain(host);
}

static int run_scenario(host_state *host)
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
    static const char *const split_w0[] = {"split-window", "-d", "-t", "w:0"};
    static const char *const source_cfg[] = {"source-file", "/etc/mux.conf"};
    static const char *const run_hi[] = {"run-shell", "echo hi"};
    static const char *const run_later[] = {"run-shell", "-d", "0.1", "echo later"};

    puts("== init");
    int has_deadline = 0;
    uint64_t due_ms = 0;
    if (print_deadline(host->engine, &has_deadline, &due_ms) != 0 || has_deadline != 0) {
        return -1;
    }

    puts("== startup_config");
    if (mux_begin_startup_config(host->engine) != MUX_OK) {
        return -1;
    }
    static const char *const boot_opt[] = {"set-option", "-g", "@boot_cfg", "ok"};
    if (submit_argv(host, NULL, boot_opt, sizeof boot_opt / sizeof boot_opt[0]) != 0) {
        return -1;
    }
    if (mux_finish_startup_config(host->engine) != MUX_OK) {
        return -1;
    }
    if (drain(host) != 0) {
        return -1;
    }

    puts("== spine_topology");
    if (submit_argv(host, NULL, cmd0, sizeof cmd0 / sizeof cmd0[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, cmd1, sizeof cmd1 / sizeof cmd1[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, cmd2, sizeof cmd2 / sizeof cmd2[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, cmd3, sizeof cmd3 / sizeof cmd3[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, cmd4, sizeof cmd4 / sizeof cmd4[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, cmd5, sizeof cmd5 / sizeof cmd5[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, cmd6, sizeof cmd6 / sizeof cmd6[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, cmd7, sizeof cmd7 / sizeof cmd7[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, cmd8, sizeof cmd8 / sizeof cmd8[0]) != 0) {
        return -1;
    }

    puts("== clients");
    mux_client_connect term_spec;
    memset(&term_spec, 0, sizeof term_spec);
    term_spec.name = bytes_of("term0");
    term_spec.tty = bytes_of("/dev/pts/0");
    term_spec.kind = MUX_CLIENT_TERMINAL;
    term_spec.width = 80;
    term_spec.height = 24;
    term_spec.features = MUX_TERM_FEATURE_UTF8 | MUX_TERM_FEATURE_CLIPBOARD;
    term_spec.peer_kind = MUX_CLIENT_PEER_SERVER_OWNER;
    if (mux_submit_client_connect(host->engine, host->now_ms, &term_spec) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }

    if (mux_submit_client_attach(host->engine, host->now_ms, 0, 0) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }

    mux_client_connect ctrl_spec;
    memset(&ctrl_spec, 0, sizeof ctrl_spec);
    ctrl_spec.name = bytes_of("ctrl0");
    ctrl_spec.tty = bytes_of("/dev/pts/1");
    ctrl_spec.kind = MUX_CLIENT_CONTROL;
    ctrl_spec.has_session = 1;
    ctrl_spec.session_id = 0;
    ctrl_spec.width = 80;
    ctrl_spec.height = 24;
    ctrl_spec.peer_kind = MUX_CLIENT_PEER_SERVER_OWNER;
    if (mux_submit_client_connect(host->engine, host->now_ms, &ctrl_spec) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }

    if (mux_submit_client_resize(host->engine, host->now_ms, 0, 100, 30) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }

    puts("== command_text");
    mux_env_pair env_pair;
    env_pair.name = bytes_of("FOO");
    env_pair.value = bytes_of("bar");
    mux_caller text_caller;
    memset(&text_caller, 0, sizeof text_caller);
    text_caller.directory = bytes_of("/work");
    text_caller.home = bytes_of("/home/u");
    text_caller.environment = &env_pair;
    text_caller.environment_count = 1;
    text_caller.client_id = 1;
    text_caller.has_client = 1;
    text_caller.has_directory = 1;
    text_caller.has_home = 1;
    const char *text =
        "bind-key -n F5 rename-window -t w:0 keyed ; "
        "set-option -g @tag from-text ; "
        "display-message -p \"text:#{session_name}:#{@tag}\"";
    if (mux_submit_command_text(host->engine, host->now_ms, &text_caller,
                                (const uint8_t *)text, strlen(text)) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }

    puts("== pane_start_refused");
    mux_caller dir_caller;
    memset(&dir_caller, 0, sizeof dir_caller);
    dir_caller.directory = bytes_of("/work");
    dir_caller.has_directory = 1;
    host->refuse_next_start = 1;
    if (submit_argv(host, &dir_caller, split_w0, sizeof split_w0 / sizeof split_w0[0]) != 0) {
        return -1;
    }

    puts("== file_read");
    if (submit_argv(host, NULL, source_cfg, sizeof source_cfg / sizeof source_cfg[0]) != 0) {
        return -1;
    }

    puts("== job");
    if (submit_argv(host, &dir_caller, run_hi, sizeof run_hi / sizeof run_hi[0]) != 0) {
        return -1;
    }

    puts("== keys");
    uint64_t f5 = 0;
    if (mux_parse_key((const uint8_t *)"F5", 2, &f5) != MUX_OK) {
        return -1;
    }
    if (mux_submit_key(host->engine, host->now_ms, 0, f5) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    uint64_t key_a = 0;
    if (mux_parse_key((const uint8_t *)"a", 1, &key_a) != MUX_OK) {
        return -1;
    }
    if (mux_submit_key(host->engine, host->now_ms, 0, key_a) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }

    puts("== deadline");
    if (submit_argv(host, NULL, run_later, sizeof run_later / sizeof run_later[0]) != 0) {
        return -1;
    }
    if (print_deadline(host->engine, &has_deadline, &due_ms) != 0 || has_deadline != 1) {
        return -1;
    }
    host->now_ms = due_ms;
    if (mux_submit_deadline(host->engine, host->now_ms) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    if (print_deadline(host->engine, &has_deadline, &due_ms) != 0 || has_deadline != 1) {
        return -1;
    }

    puts("== split_read_format_exit");
    if (submit_argv(host, NULL, split_w0, sizeof split_w0 / sizeof split_w0[0]) != 0) {
        return -1;
    }
    if (print_read_snapshot(host->engine) != 0) {
        return -1;
    }
    if (print_window_snapshot(host->engine, 0) != 0) {
        return -1;
    }
    if (print_format(host, 0,
                     "#{session_name}|#{window_name}|#{@tag}|#{@from_file}|#{pane_id}|#{pane_width}x#{pane_height}") != 0) {
        return -1;
    }
    if (mux_submit_pane_exited(host->engine, host->now_ms, 5, MUX_PANE_EXIT_EXITED, 0) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    if (print_format(host, 5,
                     "#{pane_id}|dead=#{pane_dead}|code=#{pane_dead_status}|hook=#{@exited}") != 0) {
        return -1;
    }

    puts("== view_mouse_events");
    static const char *const mouse_on[] = {"set-option", "-g", "mouse", "on"};
    static const char *const status_fmt[] = {
        "set-option", "-g", "status-format[0]",
        "#[range=window|0]W0#[norange] #[range=window|1]W1#[norange]"
    };
    static const char *const new_alt[] = {"new-window", "-d", "-t", "w:1", "-n", "alt"};
    static const char *const hook_theme[] = {
        "set-hook", "-g", "client-dark-theme", "set-option -g @theme_hook dark"
    };
    static const char *const hook_mark[] = {
        "set-hook", "-g", "pane-command-finished", "set-option -g @mark_hook done"
    };
    static const char *const hook_clip[] = {
        "set-hook", "-g", "pane-set-clipboard", "set-option -g @clip_hook set"
    };
    if (submit_argv(host, NULL, mouse_on, sizeof mouse_on / sizeof mouse_on[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, status_fmt, sizeof status_fmt / sizeof status_fmt[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, new_alt, sizeof new_alt / sizeof new_alt[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, split_w0, sizeof split_w0 / sizeof split_w0[0]) != 0) {
        return -1;
    }
    if (print_client_view(host, 0, "before") != 0) {
        return -1;
    }
    if (click_mouse(host, 0, 5, 20) != 0) {
        return -1;
    }
    if (print_client_view(host, 0, "after_pane_click") != 0) {
        return -1;
    }
    if (click_mouse(host, 0, 4, 29) != 0) {
        return -1;
    }
    if (print_client_view(host, 0, "after_status_click") != 0) {
        return -1;
    }
    static const char *const clip_on[] = {"set-option", "-s", "set-clipboard", "on"};
    if (submit_argv(host, NULL, hook_theme, sizeof hook_theme / sizeof hook_theme[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, hook_mark, sizeof hook_mark / sizeof hook_mark[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, hook_clip, sizeof hook_clip / sizeof hook_clip[0]) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, clip_on, sizeof clip_on / sizeof clip_on[0]) != 0) {
        return -1;
    }
    if (mux_submit_client_focus(host->engine, host->now_ms, 0, 0) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    if (mux_submit_client_focus(host->engine, host->now_ms, 0, 1) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    if (mux_submit_client_theme(host->engine, host->now_ms, 0, MUX_CLIENT_THEME_DARK) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    mux_pane_shell_mark mark;
    memset(&mark, 0, sizeof mark);
    mark.kind = MUX_SHELL_MARK_COMMAND_FINISHED;
    mark.has_exit_status = 1;
    mark.exit_status = 7;
    if (mux_submit_pane_shell_mark(host->engine, host->now_ms, 6, &mark) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    const char *clip = "osc52-clip";
    if (mux_submit_pane_set_clipboard(host->engine, host->now_ms, 6,
                                      (const uint8_t *)clip, strlen(clip)) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    if (print_format(host, 6,
                     "#{host}|#{user}|#{socket_path}|#{pid}|#{client_theme}|#{@boot_cfg}|#{@theme_hook}|#{@mark_hook}|#{@clip_hook}") != 0) {
        return -1;
    }

    puts("== content_requests");
    static const char *const capture_cmd[] = {"capture-pane", "-p", "-t", "%6"};
    if (submit_argv(host, NULL, capture_cmd, sizeof capture_cmd / sizeof capture_cmd[0]) != 0) {
        return -1;
    }
    static const char *const clear_hist_cmd[] = {"clear-history", "-t", "%6"};
    if (submit_argv(host, NULL, clear_hist_cmd,
                    sizeof clear_hist_cmd / sizeof clear_hist_cmd[0]) != 0) {
        return -1;
    }
    static const char *const trim_hist_cmd[] = {"resize-pane", "-T", "-t", "%6"};
    if (submit_argv(host, NULL, trim_hist_cmd,
                    sizeof trim_hist_cmd / sizeof trim_hist_cmd[0]) != 0) {
        return -1;
    }
    mux_pane_fact ch_fact;
    memset(&ch_fact, 0, sizeof ch_fact);
    ch_fact.kind = MUX_PANE_FACT_CURSOR_CHARACTER;
    ch_fact.value = 1;
    ch_fact.bytes = bytes_of("A");
    if (mux_submit_pane_fact(host->engine, host->now_ms, 6, &ch_fact) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    mux_pane_fact colours_fact;
    memset(&colours_fact, 0, sizeof colours_fact);
    colours_fact.kind = MUX_PANE_FACT_COLOURS;
    colours_fact.colours.fg = 1;
    colours_fact.colours.bg = 4;
    if (mux_submit_pane_fact(host->engine, host->now_ms, 6, &colours_fact) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    uint32_t tab_stops[2] = {8u, 16u};
    mux_pane_fact tabs_fact;
    memset(&tabs_fact, 0, sizeof tabs_fact);
    tabs_fact.kind = MUX_PANE_FACT_TABS;
    tabs_fact.tabs = tab_stops;
    tabs_fact.tabs_count = 2;
    if (mux_submit_pane_fact(host->engine, host->now_ms, 6, &tabs_fact) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    mux_format_target fact_target;
    memset(&fact_target, 0, sizeof fact_target);
    fact_target.has_session = 1;
    fact_target.session_id = 0;
    fact_target.has_window_index = 1;
    fact_target.window_index = 0;
    fact_target.has_pane = 1;
    fact_target.pane_id = 6;
    fact_target.has_client = 1;
    fact_target.client_id = 0;
    const char *fact_fmt = "#{cursor_character}|#{pane_fg}|#{pane_tabs}|#{history_all_bytes}|#{C:foo}";
    uint8_t fact_out[BUFFER_CAP];
    size_t fact_len = 0;
    int32_t need_rc = mux_expand_format(host->engine, host->now_ms, &fact_target,
                                        (const uint8_t *)fact_fmt, strlen(fact_fmt),
                                        NULL, 0, fact_out, sizeof fact_out, &fact_len);
    if (need_rc != MUX_NEED_FACTS || fact_len < 4) {
        fprintf(stderr, "expected MUX_NEED_FACTS, got %d\n", (int)need_rc);
        return -1;
    }
    uint32_t query_count = read_u32_le(fact_out);
    printf("NEED_FACTS count=%u\n", (unsigned int)query_count);
    mux_pane_fact_answer answers[2];
    memset(answers, 0, sizeof answers);
    answers[0].query.kind = MUX_FACT_QUERY_HISTORY_ALL_BYTES;
    answers[0].query.pane_id = 6;
    answers[0].value_kind = MUX_FACT_ANSWER_BYTES;
    answers[0].bytes = bytes_of("512");
    answers[1].query.kind = MUX_FACT_QUERY_PANE_SEARCH;
    answers[1].query.pane_id = 6;
    answers[1].query.param0 = MUX_SEARCH_MATCH_GLOB;
    answers[1].query.param1 = MUX_SEARCH_CASE_SENSITIVE;
    answers[1].query.pattern = bytes_of("foo");
    answers[1].value_kind = MUX_FACT_ANSWER_SEARCH;
    answers[1].has_matched_row = 1;
    answers[1].matched_row = 2;
    int32_t fact_rc = mux_expand_format(host->engine, host->now_ms, &fact_target,
                                        (const uint8_t *)fact_fmt, strlen(fact_fmt),
                                        answers, 2, fact_out, sizeof fact_out, &fact_len);
    if (fact_rc != MUX_OK) {
        fprintf(stderr, "mux_expand_format with facts failed: %d\n", (int)fact_rc);
        return -1;
    }
    fputs("EXPAND ", stdout);
    print_escaped(fact_out, fact_len);
    putchar('\n');

    static const char *const sf_search[] = {
        "set-option", "-g", "status-format[0]", "F=#{C:foo} #(echo stream)"
    };
    if (submit_argv(host, NULL, sf_search, sizeof sf_search / sizeof sf_search[0]) != 0) {
        return -1;
    }
    mux_client_view fview;
    memset(&fview, 0, sizeof fview);
    uint8_t view_missing[BUFFER_CAP];
    size_t view_missing_len = 0;
    int32_t vneed = mux_build_client_view_with_facts(
        host->engine, host->now_ms, 0, NULL, 0,
        &fview, view_missing, sizeof view_missing, &view_missing_len);
    if (vneed != MUX_NEED_FACTS || view_missing_len < 4) {
        fprintf(stderr, "expected view MUX_NEED_FACTS, got %d\n", (int)vneed);
        return -1;
    }
    printf("VIEW_NEED_FACTS count=%u\n", (unsigned int)read_u32_le(view_missing));
    mux_pane_fact_answer view_ans;
    memset(&view_ans, 0, sizeof view_ans);
    view_ans.query.kind = MUX_FACT_QUERY_PANE_SEARCH;
    view_ans.query.pane_id = 6;
    view_ans.query.param0 = MUX_SEARCH_MATCH_GLOB;
    view_ans.query.param1 = MUX_SEARCH_CASE_SENSITIVE;
    view_ans.query.pattern = bytes_of("foo");
    view_ans.value_kind = MUX_FACT_ANSWER_SEARCH;
    view_ans.has_matched_row = 1;
    view_ans.matched_row = 0;
    int32_t vok = mux_build_client_view_with_facts(
        host->engine, host->now_ms, 0, &view_ans, 1,
        &fview, view_missing, sizeof view_missing, &view_missing_len);
    if (vok != MUX_OK || view_missing_len != 0) {
        fprintf(stderr, "mux_build_client_view_with_facts failed: %d\n", (int)vok);
        return -1;
    }
    if (drain(host) != 0) {
        return -1;
    }
    static const char *const refresh_force[] = {"refresh-client", "-S", "-t", "term0"};
    if (submit_argv(host, NULL, refresh_force,
                    sizeof refresh_force / sizeof refresh_force[0]) != 0) {
        return -1;
    }
    vok = mux_build_client_view_with_facts(
        host->engine, host->now_ms, 0, &view_ans, 1,
        &fview, view_missing, sizeof view_missing, &view_missing_len);
    if (vok != MUX_OK || view_missing_len != 0) {
        fprintf(stderr, "mux_build_client_view_with_facts force failed: %d\n", (int)vok);
        return -1;
    }
    if (drain(host) != 0) {
        return -1;
    }
    if (submit_argv(host, NULL, status_fmt, sizeof status_fmt / sizeof status_fmt[0]) != 0) {
        return -1;
    }

    puts("== popup");
    static const char *const open_popup[] = {
        "display-popup", "-c", "term0", "-w", "40", "-h", "10",
        "-x", "5", "-y", "15", "-b", "double", "-T", "Pop #{session_name}", "-E", "cat"
    };
    if (submit_argv(host, NULL, open_popup, sizeof open_popup / sizeof open_popup[0]) != 0) {
        return -1;
    }
    if (print_client_view(host, 0, "popup_open") != 0) {
        return -1;
    }
    uint64_t pop_x = 0;
    if (mux_parse_key((const uint8_t *)"x", 1, &pop_x) != MUX_OK) {
        return -1;
    }
    if (mux_submit_key(host->engine, host->now_ms, 0, pop_x) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    mux_popup_fact pop_mouse_fact;
    memset(&pop_mouse_fact, 0, sizeof pop_mouse_fact);
    pop_mouse_fact.kind = MUX_POPUP_FACT_MOUSE_MODES;
    pop_mouse_fact.mouse_modes = MUX_MOUSE_MODE_STANDARD | MUX_MOUSE_MODE_SGR;
    if (mux_submit_popup_fact(host->engine, host->now_ms, 0, &pop_mouse_fact) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    mux_mouse_event pop_legacy;
    memset(&pop_legacy, 0, sizeof pop_legacy);
    pop_legacy.x = 7;
    pop_legacy.y = 7;
    pop_legacy.kind = MUX_MOUSE_EVENT_DOWN;
    pop_legacy.has_button = 1;
    pop_legacy.button = MUX_MOUSE_BUTTON_1;
    pop_legacy.encoding = MUX_MOUSE_ENCODING_LEGACY;
    if (mux_submit_mouse(host->engine, host->now_ms, 0, &pop_legacy) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    if (mux_submit_popup_exited(host->engine, host->now_ms, 0, MUX_PANE_EXIT_EXITED, 0) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    if (print_client_view(host, 0, "popup_closed") != 0) {
        return -1;
    }

    puts("== floating_offscreen");
    mux_caller float_caller;
    memset(&float_caller, 0, sizeof float_caller);
    float_caller.has_client = 1;
    float_caller.client_id = 0;
    static const char *const float_off[] = {
        "new-pane", "-d", "-X", "-3", "-Y", "-2", "-x", "16", "-y", "6"
    };
    if (submit_argv(host, &float_caller, float_off,
                    sizeof float_off / sizeof float_off[0]) != 0) {
        return -1;
    }
    if (print_client_view(host, 0, "floating_offscreen") != 0) {
        return -1;
    }

    puts("== access_list_and_peer");
    static const char *const acl_add[] = {"server-access", "-ar", "alice"};
    if (submit_argv(host, NULL, acl_add, sizeof acl_add / sizeof acl_add[0]) != 0) {
        return -1;
    }
    static const char *const acl_list[] = {"server-access", "-l"};
    if (submit_argv(host, NULL, acl_list, sizeof acl_list / sizeof acl_list[0]) != 0) {
        return -1;
    }
    mux_client_connect unknown_spec;
    memset(&unknown_spec, 0, sizeof unknown_spec);
    unknown_spec.name = bytes_of("unk0");
    unknown_spec.tty = bytes_of("/dev/pts/8");
    unknown_spec.kind = MUX_CLIENT_TERMINAL;
    unknown_spec.has_session = 1;
    unknown_spec.session_id = 0;
    unknown_spec.width = 80;
    unknown_spec.height = 24;
    unknown_spec.peer_kind = MUX_CLIENT_PEER_UNKNOWN;
    if (mux_submit_client_connect(host->engine, host->now_ms, &unknown_spec) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    mux_client_connect alice_spec;
    memset(&alice_spec, 0, sizeof alice_spec);
    alice_spec.name = bytes_of("alice0");
    alice_spec.tty = bytes_of("/dev/pts/9");
    alice_spec.peer_user = bytes_of("alice");
    alice_spec.kind = MUX_CLIENT_TERMINAL;
    alice_spec.has_session = 1;
    alice_spec.session_id = 0;
    alice_spec.width = 80;
    alice_spec.height = 24;
    alice_spec.peer_kind = MUX_CLIENT_PEER_CREDENTIALS;
    alice_spec.peer_uid = 2000;
    alice_spec.has_peer_user = 1;
    if (mux_submit_client_connect(host->engine, host->now_ms, &alice_spec) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    if (mux_submit_client_disconnect(host->engine, host->now_ms, 2) != MUX_OK) {
        return -1;
    }
    host->now_ms += 10;
    if (drain(host) != 0) {
        return -1;
    }
    return 0;
}

int main(void)
{
    mux_limits limits = {16, 32, 64, 64, 16, 64};
    host_state host;
    memset(&host, 0, sizeof host);
    host.next_pid = FIRST_PID;

    mux_env_pair boot_env;
    boot_env.name = bytes_of("MUX_BOOT");
    boot_env.value = bytes_of("yes");
    mux_startup startup;
    memset(&startup, 0, sizeof startup);
    startup.has_shell = 1;
    startup.shell = bytes_of("/bin/sh");
    startup.has_editor = 1;
    startup.editor = bytes_of("vi");
    startup.global_environment = &boot_env;
    startup.global_environment_count = 1;

    mux_host_info host_info;
    memset(&host_info, 0, sizeof host_info);
    host_info.host = bytes_of("box.local");
    host_info.socket_path = bytes_of("/tmp/mux.sock");
    host_info.user = bytes_of("tester");
    host_info.has_pid = 1;
    host_info.pid = 4321;
    host_info.has_uid = 1;
    host_info.uid = 1000;
    host_info.has_start_time = 1;
    host_info.start_time_sec = 1700000000;

    int32_t status = mux_engine_create_with_startup(&limits, &startup, &host_info, &host.engine);
    if (status != MUX_OK || host.engine == NULL) {
        fprintf(stderr, "mux_engine_create_with_startup failed: %d\n", (int)status);
        return 1;
    }

    int rc = run_scenario(&host);
    mux_engine_free(host.engine);
    mux_engine_free(NULL);
    return rc == 0 ? 0 : 1;
}
