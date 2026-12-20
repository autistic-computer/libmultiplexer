#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "multiplexer.h"

enum {
    BUFFER_CAP = 16384,
    STEPS_MAX = 256,
    IDS_CAP = 64,
    FIRST_PID = 1000,
    REQUEST_KIND_MAX = MUX_REQUEST_LOOKUP_ACCOUNT_NAMES,
    PANE_FACT_MAX = MUX_PANE_FACT_TABS,
    POPUP_FACT_MAX = MUX_POPUP_FACT_MOUSE_MODES
};

enum host_completion_kind {
    COMP_STARTED = 0,
    COMP_JOB = 1,
    COMP_FILE_READ = 2,
    COMP_FILE_WRITTEN = 3,
    COMP_GLOB = 4,
    COMP_COPY_MODE = 5,
    COMP_PANE_CAPTURED = 6,
    COMP_CLEAR_HISTORY = 7,
    COMP_TRIM_HISTORY = 8,
    COMP_PIPE_OPENED = 9,
    COMP_PANE_INPUT_FINISHED = 10,
    COMP_PANE_FACTS = 11,
    COMP_POPUP_OPENED = 12,
    COMP_TEMP_FILE_CREATED = 13,
    COMP_ACCOUNT_RESOLVED = 14,
    COMP_ACCOUNT_NAMES_RESOLVED = 15,
    COMP_TERMINALS_REPORT = 16,
    COMP_JOBS_REPORT = 17,
    COMP_EXECUTABLE_CHECKED = 18,
    COMP_FAILED = 19,
    COMP_COUNT = 20
};

enum host_input_kind {
    IN_COMMAND = 0,
    IN_COMMAND_TEXT = 1,
    IN_COMPLETION = 2,
    IN_CLIENT_CONNECT = 3,
    IN_CLIENT_ATTACH = 4,
    IN_CLIENT_RESIZE = 5,
    IN_CLIENT_DISCONNECT = 6,
    IN_KEY = 7,
    IN_MOUSE = 8,
    IN_CLIENT_FOCUS = 9,
    IN_CLIENT_THEME = 10,
    IN_PANE_EXITED = 11,
    IN_PANE_ACTIVITY = 12,
    IN_PANE_BELL = 13,
    IN_PANE_FACT = 14,
    IN_PANE_SET_CLIPBOARD = 15,
    IN_PANE_SHELL_MARK = 16,
    IN_PANE_PIPE_CLOSED = 17,
    IN_POPUP_EXITED = 18,
    IN_POPUP_FACT = 19,
    IN_EVENT = 20,
    IN_JOB_OUTPUT = 21,
    IN_DEADLINE = 22,
    IN_CLIENT_RESUME = 23,
    IN_COUNT = 24
};

MUX_STATIC_ASSERT(host_request_kind_count, REQUEST_KIND_MAX == 45);
MUX_STATIC_ASSERT(host_pane_fact_count, PANE_FACT_MAX == 19);
MUX_STATIC_ASSERT(host_popup_fact_count, POPUP_FACT_MAX == 2);

typedef struct host_state {
    mux_engine *engine;
    uint64_t now_ms;
    uint32_t next_pid;
    uint32_t next_temp_id;
    int refuse_next_start;
    int hold_next_pane_input;
    int hold_next_open_popup;
    uint64_t held_open_popup_id;
    int exit_next_copy_action;
    int fail_next_alt_capture;
    uint8_t client_live[IDS_CAP];
    uint32_t req_counts[REQUEST_KIND_MAX + 1];
    uint32_t comp_counts[COMP_COUNT];
    uint32_t input_counts[IN_COUNT];
    uint32_t pane_fact_counts[PANE_FACT_MAX + 1];
    uint32_t popup_fact_counts[POPUP_FACT_MAX + 1];
    uint32_t client_kind_counts[3];
    uint32_t peer_kind_counts[4];
    uint32_t pane_exit_counts[3];
    uint32_t alt_screen_counts[2];
    uint32_t cursor_shape_counts[4];
    uint32_t account_kind_counts[3];
    uint32_t executable_counts[3];
    uint32_t progress_bar_counts[5];
    uint32_t capture_source_counts[4];
    uint32_t capture_screen_counts[4];
    uint32_t capture_content_counts[3];
    uint32_t capture_bound_counts[5];
    uint32_t capture_seq_counts[3];
    uint32_t capture_escape_counts[3];
    uint32_t capture_lnum_counts[3];
    uint32_t capture_lflags_counts[3];
    uint32_t capture_ltime_counts[3];
    uint32_t capture_wrap_counts[3];
    uint32_t capture_empty_counts[3];
    uint32_t capture_trail_counts[3];
    uint32_t capture_result_counts[3];
    uint32_t clear_hl_counts[3];
    uint32_t pipe_dir_counts[4];
    uint32_t search_match_counts[3];
    uint32_t search_case_counts[3];
    uint32_t mouse_screen_counts[3];
    uint32_t fact_query_counts[6];
    uint32_t fact_answer_counts[4];
    uint32_t mouse_event_counts[7];
    uint32_t mouse_button_counts[12];
    uint32_t mouse_encoding_counts[3];
    uint32_t client_theme_counts[3];
    uint32_t shell_mark_counts[4];
    uint32_t cursor_keys_counts[2];
    uint32_t keypad_counts[2];
    uint32_t bpaste_counts[2];
    uint32_t ext_keys_counts[3];
    uint32_t ext_fmt_counts[3];
    uint32_t pane_start_counts[4];
    uint32_t job_stderr_counts[3];
    uint32_t job_output_counts[3];
    uint32_t file_write_counts[3];
    uint32_t client_bytes_counts[3];
    uint32_t redraw_counts[3];
    uint32_t prompt_freeze_counts[3];
    uint32_t client_exit_counts[9];
    uint32_t copy_source_counts[4];
    uint32_t mode_keys_counts[3];
    uint32_t sel_mode_counts[4];
    uint32_t line_numbers_counts[3];
    uint32_t line_num_mode_counts[5];
    uint32_t search_dir_counts[3];
    uint32_t search_kind_counts[3];
    uint32_t jump_kind_counts[5];
    uint32_t copy_prompt_target_counts[3];
    uint32_t copy_format_counts[3];
    uint32_t copy_incr_counts[5];
    uint32_t clip_selection_count;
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

static void print_escaped(const uint8_t *bytes, size_t len)
{
    for (size_t i = 0; i < len; i++) {
        uint8_t b = bytes[i];
        if (b == '\\') {
            fputs("\\\\", stdout);
        } else if (b == '\n') {
            fputs("\\n", stdout);
        } else if (b == '\r') {
            fputs("\\r", stdout);
        } else if (b == '\t') {
            fputs("\\t", stdout);
        } else if (b >= 0x20 && b <= 0x7e) {
            putchar((int)b);
        } else {
            printf("\\x%02x", (unsigned int)b);
        }
    }
}

static void section(const char *title)
{
    printf("== %s\n", title);
}

static int record_comp(host_state *host, int kind, int32_t status, const char *name)
{
    host->comp_counts[kind] += 1;
    host->input_counts[IN_COMPLETION] += 1;
    host->now_ms += 10;
    if (status != MUX_OK) {
        fprintf(stderr, "%s failed: %d\n", name, (int)status);
        return -1;
    }
    return 0;
}

static int handle_query_pane_facts(host_state *host, const mux_request *req,
                                   const uint8_t *buf, size_t len)
{
    mux_pane_fact_answer answers[8];
    if (req->argument_count == 0 || req->argument_count > 8) {
        fprintf(stderr, "unexpected query_pane_facts count: %u\n",
                (unsigned int)req->argument_count);
        return -1;
    }
    memset(answers, 0, sizeof answers);
    size_t offset = 0;
    printf("REQ id=%llu query_pane_facts count=%u",
           (unsigned long long)req->id, (unsigned int)req->argument_count);
    for (uint32_t i = 0; i < req->argument_count; i++) {
        if (len - offset < 24) {
            fprintf(stderr, "truncated pane_fact_query\n");
            return -1;
        }
        uint32_t q_kind = read_u32_le(buf + offset);
        uint32_t q_pane = read_u32_le(buf + offset + 4);
        uint32_t q_p0 = read_u32_le(buf + offset + 8);
        uint32_t q_p1 = read_u32_le(buf + offset + 12);
        uint32_t q_p2 = read_u32_le(buf + offset + 16);
        uint32_t pat_len = read_u32_le(buf + offset + 20);
        offset += 24;
        if (len - offset < (size_t)pat_len) {
            fprintf(stderr, "truncated pane_fact_query pattern\n");
            return -1;
        }
        const uint8_t *pat = buf + offset;
        offset += (size_t)pat_len;
        printf(" (%u:%%%u)", (unsigned int)q_kind, (unsigned int)q_pane);
        answers[i].query.kind = q_kind;
        answers[i].query.pane_id = q_pane;
        answers[i].query.param0 = q_p0;
        answers[i].query.param1 = q_p1;
        answers[i].query.param2 = q_p2;
        answers[i].query.pattern.data = pat_len > 0 ? pat : NULL;
        answers[i].query.pattern.len = (size_t)pat_len;
        if (q_kind >= 1 && q_kind <= 5) {
            host->fact_query_counts[q_kind] += 1;
        }
        if (q_kind == MUX_FACT_QUERY_HISTORY_ALL_BYTES) {
            answers[i].value_kind = MUX_FACT_ANSWER_BYTES;
            answers[i].bytes = bytes_of("4096");
        } else if (q_kind == MUX_FACT_QUERY_MOUSE_WORD) {
            if (q_p0 >= 1 && q_p0 <= 2) {
                host->mouse_screen_counts[q_p0] += 1;
            }
            answers[i].value_kind = MUX_FACT_ANSWER_BYTES;
            answers[i].bytes = bytes_of("word");
        } else if (q_kind == MUX_FACT_QUERY_MOUSE_LINE) {
            if (q_p0 >= 1 && q_p0 <= 2) {
                host->mouse_screen_counts[q_p0] += 1;
            }
            answers[i].value_kind = MUX_FACT_ANSWER_BYTES;
            answers[i].bytes = bytes_of("line");
        } else if (q_kind == MUX_FACT_QUERY_MOUSE_HYPERLINK) {
            if (q_p0 >= 1 && q_p0 <= 2) {
                host->mouse_screen_counts[q_p0] += 1;
            }
            answers[i].value_kind = MUX_FACT_ANSWER_MISSING;
        } else if (q_kind == MUX_FACT_QUERY_PANE_SEARCH) {
            if (q_p0 >= 1 && q_p0 <= 2) {
                host->search_match_counts[q_p0] += 1;
            }
            if (q_p1 >= 1 && q_p1 <= 2) {
                host->search_case_counts[q_p1] += 1;
            }
            answers[i].value_kind = MUX_FACT_ANSWER_SEARCH;
            answers[i].has_matched_row = 1;
            answers[i].matched_row = 7;
        } else {
            answers[i].value_kind = MUX_FACT_ANSWER_MISSING;
        }
        if (answers[i].value_kind >= 1 && answers[i].value_kind <= 3) {
            host->fact_answer_counts[answers[i].value_kind] += 1;
        }
    }
    putchar('\n');
    int32_t st = mux_complete_pane_facts(host->engine, host->now_ms, req->id,
                                         answers, req->argument_count);
    return record_comp(host, COMP_PANE_FACTS, st, "mux_complete_pane_facts");
}

static int handle_account_names(host_state *host, const mux_request *req,
                                const uint8_t *buf, size_t len)
{
    if (len != (size_t)req->argument_count * 8 || req->argument_count > 8) {
        fprintf(stderr, "invalid lookup_account_names payload\n");
        return -1;
    }
    mux_account_name_answer answers[8];
    memset(answers, 0, sizeof answers);
    printf("REQ id=%llu lookup_account_names count=%u",
           (unsigned long long)req->id, (unsigned int)req->argument_count);
    for (uint32_t i = 0; i < req->argument_count; i++) {
        size_t off = (size_t)i * 8;
        uint32_t q_kind = read_u32_le(buf + off);
        uint32_t q_id = read_u32_le(buf + off + 4);
        if (q_kind >= 1 && q_kind <= 2) {
            host->account_kind_counts[q_kind] += 1;
        }
        printf(" (%u:%u)", (unsigned int)q_kind, (unsigned int)q_id);
        if (q_kind == MUX_ACCOUNT_USER && q_id == 1000) {
            answers[i].found = 1;
            answers[i].name = bytes_of("tester");
        } else if (q_kind == MUX_ACCOUNT_USER && q_id == 2000) {
            answers[i].found = 1;
            answers[i].name = bytes_of("alice");
        } else if (q_kind == MUX_ACCOUNT_USER && q_id == 2001) {
            answers[i].found = 1;
            answers[i].name = bytes_of("bob");
        } else if (q_kind == MUX_ACCOUNT_GROUP && q_id == 3000) {
            answers[i].found = 1;
            answers[i].name = bytes_of("devs");
        } else {
            answers[i].found = 0;
        }
    }
    putchar('\n');
    int32_t st = mux_complete_account_names_resolved(
        host->engine, host->now_ms, req->id, answers, req->argument_count);
    return record_comp(host, COMP_ACCOUNT_NAMES_RESOLVED, st,
                       "mux_complete_account_names_resolved");
}

static int handle_request(host_state *host, const mux_request *req,
                          const uint8_t *buf, size_t len)
{
    size_t offset = 0;
    const uint8_t *rec = NULL;
    size_t rec_len = 0;

    if (req->kind == 0 || req->kind > REQUEST_KIND_MAX) {
        fprintf(stderr, "out-of-range request kind: %u\n", (unsigned int)req->kind);
        return -1;
    }
    host->req_counts[req->kind] += 1;

    switch (req->kind) {
    case MUX_REQUEST_START_PANE: {
        if (req->mode >= 1 && req->mode <= 3) {
            host->pane_start_counts[req->mode] += 1;
        }
        printf("REQ id=%llu start_pane pane=%%%u size=%ux%u mode=%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id,
               (unsigned int)req->width, (unsigned int)req->height,
               (unsigned int)req->mode);
        if (host->refuse_next_start) {
            host->refuse_next_start = 0;
            const char *reason = "spawn refused";
            int32_t st = mux_complete_failed(host->engine, host->now_ms, req->id,
                                             (const uint8_t *)reason, strlen(reason));
            return record_comp(host, COMP_FAILED, st, "mux_complete_failed");
        }
        uint32_t pid = host->next_pid;
        host->next_pid += 1;
        int32_t st = mux_complete_started(host->engine, host->now_ms, req->id, pid);
        return record_comp(host, COMP_STARTED, st, "mux_complete_started");
    }
    case MUX_REQUEST_RESIZE_PANE:
        printf("REQ id=%llu resize_pane pane=%%%u size=%ux%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id,
               (unsigned int)req->width, (unsigned int)req->height);
        return 0;
    case MUX_REQUEST_WRITE_PANE:
        printf("REQ id=%llu write_pane pane=%%%u data=",
               (unsigned long long)req->id, (unsigned int)req->pane_id);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    case MUX_REQUEST_RESET_PANE:
        printf("REQ id=%llu reset_pane pane=%%%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id);
        return 0;
    case MUX_REQUEST_CLOSE_PANE:
        printf("REQ id=%llu close_pane pane=%%%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id);
        return 0;
    case MUX_REQUEST_RUN_JOB: {
        const uint8_t *cmd = NULL;
        size_t cmd_len = 0;
        if (next_record(buf, len, &offset, &cmd, &cmd_len) != 0) {
            return -1;
        }
        if (req->mode >= 1 && req->mode <= 2) {
            host->job_stderr_counts[req->mode] += 1;
        }
        if (req->job_output_mode >= 1 && req->job_output_mode <= 2) {
            host->job_output_counts[req->job_output_mode] += 1;
        }
        printf("REQ id=%llu run_job out=%u cmd=",
               (unsigned long long)req->id, (unsigned int)req->job_output_mode);
        print_escaped(cmd, cmd_len);
        putchar('\n');
        if (req->job_output_mode == MUX_JOB_OUTPUT_STREAM) {
            const char *chunk = "stream-ok\n";
            int32_t st = mux_submit_job_output(
                host->engine, host->now_ms, req->id,
                (const uint8_t *)chunk, strlen(chunk));
            host->input_counts[IN_JOB_OUTPUT] += 1;
            host->now_ms += 10;
            if (st != MUX_OK) {
                fprintf(stderr, "mux_submit_job_output failed: %d\n", (int)st);
                return -1;
            }
            return 0;
        }
        const char *job_out = "job-ok\n";
        if (bytes_equal(cmd, cmd_len, "echo hi")) {
            job_out = "hi-out\n";
        } else if (bytes_equal(cmd, cmd_len, "echo later")) {
            job_out = "later-out\n";
        }
        int32_t st = mux_complete_job(host->engine, host->now_ms, req->id, 0,
                                      (const uint8_t *)job_out, strlen(job_out));
        return record_comp(host, COMP_JOB, st, "mux_complete_job");
    }
    case MUX_REQUEST_READ_FILE: {
        printf("REQ id=%llu read_file path=", (unsigned long long)req->id);
        print_escaped(buf, len);
        putchar('\n');
        const char *contents = "edited-buffer\n";
        if (bytes_equal(buf, len, "/etc/host.conf")) {
            contents =
                "set-option -g @from_conf ok\n"
                "set-hook -g pane-exited 'set-option -g @dead_hook yes'\n"
                "set-hook -g pane-focus-in 'set-option -g @ev_hook yes'\n";
        }
        int32_t st = mux_complete_file_read(host->engine, host->now_ms, req->id,
                                            (const uint8_t *)contents, strlen(contents));
        return record_comp(host, COMP_FILE_READ, st, "mux_complete_file_read");
    }
    case MUX_REQUEST_WRITE_FILE: {
        const uint8_t *path = NULL;
        size_t path_len = 0;
        const uint8_t *data = NULL;
        size_t data_len = 0;
        if (next_record(buf, len, &offset, &path, &path_len) != 0
            || next_record(buf, len, &offset, &data, &data_len) != 0) {
            return -1;
        }
        if (req->mode >= 1 && req->mode <= 2) {
            host->file_write_counts[req->mode] += 1;
        }
        printf("REQ id=%llu write_file mode=%u path=",
               (unsigned long long)req->id, (unsigned int)req->mode);
        print_escaped(path, path_len);
        printf(" bytes=%u\n", (unsigned int)data_len);
        int32_t st = mux_complete_file_written(host->engine, host->now_ms, req->id);
        return record_comp(host, COMP_FILE_WRITTEN, st, "mux_complete_file_written");
    }
    case MUX_REQUEST_GLOB_PATHS: {
        printf("REQ id=%llu glob_paths pattern=", (unsigned long long)req->id);
        print_escaped(buf, len);
        putchar('\n');
        mux_bytes matched;
        matched.data = buf;
        matched.len = len;
        int32_t st = mux_complete_glob(host->engine, host->now_ms, req->id, &matched, 1);
        return record_comp(host, COMP_GLOB, st, "mux_complete_glob");
    }
    case MUX_REQUEST_PANE_VIEW_LINE:
        if (host->req_counts[MUX_REQUEST_PANE_VIEW_LINE] <= 2) {
            printf("REQ id=%llu pane_view_line pane=%%%u line=",
                   (unsigned long long)req->id, (unsigned int)req->pane_id);
            print_escaped(buf, len);
            putchar('\n');
        }
        return 0;
    case MUX_REQUEST_CLIENT_BYTES:
        if (req->mode >= 1 && req->mode <= 2) {
            host->client_bytes_counts[req->mode] += 1;
        }
        if (host->req_counts[MUX_REQUEST_CLIENT_BYTES] <= 4) {
            printf("REQ id=%llu client_bytes client=%u mode=%u bytes=%u\n",
                   (unsigned long long)req->id, (unsigned int)req->client_id,
                   (unsigned int)req->mode, (unsigned int)len);
        }
        return 0;
    case MUX_REQUEST_DETACH_CLIENT:
        if (req->mode <= 8) {
            host->client_exit_counts[req->mode] += 1;
        }
        if (req->client_id >= IDS_CAP || !host->client_live[req->client_id]) {
            fprintf(stderr, "detach_client for non-live client %u\n",
                    (unsigned int)req->client_id);
            return -1;
        }
        host->client_live[req->client_id] = 0;
        printf("REQ id=%llu detach_client client=%u reason=%u\n",
               (unsigned long long)req->id, (unsigned int)req->client_id,
               (unsigned int)req->mode);
        return 0;
    case MUX_REQUEST_SUSPEND_CLIENT:
        printf("REQ id=%llu suspend_client client=%u\n",
               (unsigned long long)req->id, (unsigned int)req->client_id);
        return 0;
    case MUX_REQUEST_LOCK_CLIENT:
        printf("REQ id=%llu lock_client client=%u cmd=",
               (unsigned long long)req->id, (unsigned int)req->client_id);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    case MUX_REQUEST_END_CLIENT:
        if (req->mode <= 8) {
            host->client_exit_counts[req->mode] += 1;
        }
        if (req->client_id >= IDS_CAP || !host->client_live[req->client_id]) {
            fprintf(stderr, "end_client for non-live client %u\n",
                    (unsigned int)req->client_id);
            return -1;
        }
        host->client_live[req->client_id] = 0;
        printf("REQ id=%llu end_client client=%u reason=%u\n",
               (unsigned long long)req->id, (unsigned int)req->client_id,
               (unsigned int)req->mode);
        return 0;
    case MUX_REQUEST_SET_CLIPBOARD:
        printf("REQ id=%llu set_clipboard flags=%u bytes=%u\n",
               (unsigned long long)req->id, (unsigned int)req->flags, (unsigned int)len);
        return 0;
    case MUX_REQUEST_COPY_MODE_ACTION: {
        const mux_copy_mode_request *cm = &req->copy_mode;
        if (cm->settings_source >= 1 && cm->settings_source <= 3) {
            host->copy_source_counts[cm->settings_source] += 1;
        }
        if (cm->settings_mode_keys >= 1 && cm->settings_mode_keys <= 2) {
            host->mode_keys_counts[cm->settings_mode_keys] += 1;
        }
        if (cm->settings_selection_mode >= 1 && cm->settings_selection_mode <= 3) {
            host->sel_mode_counts[cm->settings_selection_mode] += 1;
        }
        if (cm->settings_line_numbers <= 2) {
            host->line_numbers_counts[cm->settings_line_numbers] += 1;
        }
        if (cm->settings_line_numbers_option <= 4) {
            host->line_num_mode_counts[cm->settings_line_numbers_option] += 1;
        }
        if (cm->search_direction >= 1 && cm->search_direction <= 2) {
            host->search_dir_counts[cm->search_direction] += 1;
        }
        if (cm->search_kind >= 1 && cm->search_kind <= 2) {
            host->search_kind_counts[cm->search_kind] += 1;
        }
        if (cm->jump_kind >= 1 && cm->jump_kind <= 4) {
            host->jump_kind_counts[cm->jump_kind] += 1;
        }
        if (cm->command == MUX_COPY_CMD_NEXT_PROMPT
            || cm->command == MUX_COPY_CMD_PREVIOUS_PROMPT) {
            if (cm->action_param >= 1 && cm->action_param <= 2) {
                host->copy_prompt_target_counts[cm->action_param] += 1;
            }
        } else if ((cm->command == MUX_COPY_CMD_SEARCH_FORWARD
                    || cm->command == MUX_COPY_CMD_SEARCH_BACKWARD
                    || cm->command == MUX_COPY_CMD_SEARCH_FORWARD_TEXT
                    || cm->command == MUX_COPY_CMD_SEARCH_BACKWARD_TEXT)
                   && (cm->action_flags & MUX_COPY_ACTION_HAS_TEXT) != 0) {
            if (cm->action_param >= 1 && cm->action_param <= 2) {
                host->copy_format_counts[cm->action_param] += 1;
            }
        } else if (cm->command == MUX_COPY_CMD_SEARCH_FORWARD_INCREMENTAL
                   || cm->command == MUX_COPY_CMD_SEARCH_BACKWARD_INCREMENTAL) {
            if (cm->action_param >= 1 && cm->action_param <= 4) {
                host->copy_incr_counts[cm->action_param] += 1;
            }
        } else if (cm->command == MUX_COPY_CMD_SELECTION_MODE
                   && (cm->action_flags & MUX_COPY_ACTION_HAS_SELECTION_MODE) != 0) {
            if (cm->action_param >= 1 && cm->action_param <= 3) {
                host->sel_mode_counts[cm->action_param] += 1;
            }
        }
        printf("REQ id=%llu copy_mode_action pane=%%%u cmd=%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id,
               (unsigned int)req->copy_mode.command);
        mux_copy_done done;
        memset(&done, 0, sizeof done);
        if (host->exit_next_copy_action) {
            host->exit_next_copy_action = 0;
            done.exited = 1;
        }
        int32_t st = mux_complete_copy_mode(host->engine, host->now_ms, req->id, &done);
        return record_comp(host, COMP_COPY_MODE, st, "mux_complete_copy_mode");
    }
    case MUX_REQUEST_STOP_SERVER:
        printf("REQ id=%llu stop_server\n", (unsigned long long)req->id);
        return 0;
    case MUX_REQUEST_EXEC_CLIENT: {
        const uint8_t *cmd = NULL;
        size_t cmd_len = 0;
        if (next_record(buf, len, &offset, &cmd, &cmd_len) != 0
            || next_record(buf, len, &offset, &rec, &rec_len) != 0) {
            return -1;
        }
        printf("REQ id=%llu exec_client client=%u cmd=",
               (unsigned long long)req->id, (unsigned int)req->client_id);
        print_escaped(cmd, cmd_len);
        putchar('\n');
        return 0;
    }
    case MUX_REQUEST_REDRAW_CLIENT:
        if (req->mode >= 1 && req->mode <= 2) {
            host->redraw_counts[req->mode] += 1;
        }
        return 0;
    case MUX_REQUEST_QUERY_CLIPBOARD:
        printf("REQ id=%llu query_clipboard client=%u\n",
               (unsigned long long)req->id, (unsigned int)req->client_id);
        return 0;
    case MUX_REQUEST_REPORT_PANE_COLOURS:
        printf("REQ id=%llu report_pane_colours client=%u pane=%%%u data=",
               (unsigned long long)req->id, (unsigned int)req->client_id,
               (unsigned int)req->pane_id);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    case MUX_REQUEST_CLIENT_MESSAGE:
        printf("REQ id=%llu client_message client=%u msg=",
               (unsigned long long)req->id, (unsigned int)req->client_id);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    case MUX_REQUEST_PROMPT_OPENED:
        if (req->mode >= 1 && req->mode <= 2) {
            host->prompt_freeze_counts[req->mode] += 1;
        }
        printf("REQ id=%llu prompt_opened flags=%u mode=%u\n",
               (unsigned long long)req->id, (unsigned int)req->flags,
               (unsigned int)req->mode);
        return 0;
    case MUX_REQUEST_QUERY_TERMINAL_COLOURS:
        printf("REQ id=%llu query_terminal_colours client=%u\n",
               (unsigned long long)req->id, (unsigned int)req->client_id);
        return 0;
    case MUX_REQUEST_CAPTURE_PANE: {
        const mux_capture_pane_request *cap_req = &req->capture;
        if (cap_req->source_kind >= 1 && cap_req->source_kind <= 3) {
            host->capture_source_counts[cap_req->source_kind] += 1;
        }
        if (cap_req->source_kind == MUX_CAPTURE_SOURCE_PENDING) {
            if (cap_req->escape >= 1 && cap_req->escape <= 2) {
                host->capture_escape_counts[cap_req->escape] += 1;
            }
        } else if (cap_req->source_kind == MUX_CAPTURE_SOURCE_HISTORY) {
            if (cap_req->screen >= 1 && cap_req->screen <= 3) {
                host->capture_screen_counts[cap_req->screen] += 1;
            }
            if (cap_req->content >= 1 && cap_req->content <= 2) {
                host->capture_content_counts[cap_req->content] += 1;
            }
            if (cap_req->start_kind >= 1 && cap_req->start_kind <= 4) {
                host->capture_bound_counts[cap_req->start_kind] += 1;
            }
            if (cap_req->end_kind >= 1 && cap_req->end_kind <= 4) {
                host->capture_bound_counts[cap_req->end_kind] += 1;
            }
            if (cap_req->sequences >= 1 && cap_req->sequences <= 2) {
                host->capture_seq_counts[cap_req->sequences] += 1;
            }
            if (cap_req->escape >= 1 && cap_req->escape <= 2) {
                host->capture_escape_counts[cap_req->escape] += 1;
            }
            if (cap_req->line_numbers >= 1 && cap_req->line_numbers <= 2) {
                host->capture_lnum_counts[cap_req->line_numbers] += 1;
            }
            if (cap_req->line_flags >= 1 && cap_req->line_flags <= 2) {
                host->capture_lflags_counts[cap_req->line_flags] += 1;
            }
            if (cap_req->line_time >= 1 && cap_req->line_time <= 2) {
                host->capture_ltime_counts[cap_req->line_time] += 1;
            }
            if (cap_req->wrapped_lines >= 1 && cap_req->wrapped_lines <= 2) {
                host->capture_wrap_counts[cap_req->wrapped_lines] += 1;
            }
            if (cap_req->empty_cells >= 1 && cap_req->empty_cells <= 2) {
                host->capture_empty_counts[cap_req->empty_cells] += 1;
            }
            if (cap_req->trailing_spaces >= 1 && cap_req->trailing_spaces <= 2) {
                host->capture_trail_counts[cap_req->trailing_spaces] += 1;
            }
        }
        printf("REQ id=%llu capture_pane pane=%%%u src=%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id,
               (unsigned int)req->capture.source_kind);
        if (host->fail_next_alt_capture
            && cap_req->source_kind == MUX_CAPTURE_SOURCE_HISTORY
            && cap_req->screen == MUX_CAPTURE_SCREEN_ALTERNATE) {
            host->fail_next_alt_capture = 0;
            host->capture_result_counts[MUX_CAPTURE_RESULT_NO_ALTERNATE_SCREEN] += 1;
            int32_t st = mux_complete_pane_captured(
                host->engine, host->now_ms, req->id,
                MUX_CAPTURE_RESULT_NO_ALTERNATE_SCREEN, NULL, 0);
            return record_comp(host, COMP_PANE_CAPTURED, st, "mux_complete_pane_captured");
        }
        host->capture_result_counts[MUX_CAPTURE_RESULT_BYTES] += 1;
        const char *cap = "cap-line\n";
        int32_t st = mux_complete_pane_captured(
            host->engine, host->now_ms, req->id, MUX_CAPTURE_RESULT_BYTES,
            (const uint8_t *)cap, strlen(cap));
        return record_comp(host, COMP_PANE_CAPTURED, st, "mux_complete_pane_captured");
    }
    case MUX_REQUEST_CLEAR_PANE_HISTORY: {
        if (req->mode >= 1 && req->mode <= 2) {
            host->clear_hl_counts[req->mode] += 1;
        }
        printf("REQ id=%llu clear_pane_history pane=%%%u mode=%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id,
               (unsigned int)req->mode);
        int32_t st = mux_complete_clear_pane_history(host->engine, host->now_ms, req->id);
        return record_comp(host, COMP_CLEAR_HISTORY, st, "mux_complete_clear_pane_history");
    }
    case MUX_REQUEST_OPEN_PANE_PIPE: {
        if (req->mode >= 1 && req->mode <= 3) {
            host->pipe_dir_counts[req->mode] += 1;
        }
        printf("REQ id=%llu open_pane_pipe pane=%%%u mode=%u cmd=",
               (unsigned long long)req->id, (unsigned int)req->pane_id,
               (unsigned int)req->mode);
        print_escaped(buf, len);
        putchar('\n');
        int32_t st = mux_complete_pipe_opened(host->engine, host->now_ms, req->id, 6666);
        return record_comp(host, COMP_PIPE_OPENED, st, "mux_complete_pipe_opened");
    }
    case MUX_REQUEST_CLOSE_PANE_PIPE:
        printf("REQ id=%llu close_pane_pipe pane=%%%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id);
        return 0;
    case MUX_REQUEST_TRIM_PANE_HISTORY: {
        printf("REQ id=%llu trim_pane_history pane=%%%u\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id);
        int32_t st = mux_complete_trim_pane_history(host->engine, host->now_ms, req->id);
        return record_comp(host, COMP_TRIM_HISTORY, st, "mux_complete_trim_pane_history");
    }
    case MUX_REQUEST_FEED_PANE_INPUT: {
        printf("REQ id=%llu feed_pane_input pane=%%%u hold=%d\n",
               (unsigned long long)req->id, (unsigned int)req->pane_id,
               host->hold_next_pane_input);
        if (host->hold_next_pane_input) {
            host->hold_next_pane_input = 0;
            return 0;
        }
        int32_t st = mux_complete_pane_input_finished(host->engine, host->now_ms, req->id);
        return record_comp(host, COMP_PANE_INPUT_FINISHED, st,
                           "mux_complete_pane_input_finished");
    }
    case MUX_REQUEST_QUERY_PANE_FACTS:
        return handle_query_pane_facts(host, req, buf, len);
    case MUX_REQUEST_OPEN_POPUP: {
        if (req->mode >= 1 && req->mode <= 3) {
            host->pane_start_counts[req->mode] += 1;
        }
        printf("REQ id=%llu open_popup client=%u size=%ux%u\n",
               (unsigned long long)req->id, (unsigned int)req->client_id,
               (unsigned int)req->width, (unsigned int)req->height);
        if (host->hold_next_open_popup) {
            host->hold_next_open_popup = 0;
            host->held_open_popup_id = req->id;
            return 0;
        }
        int32_t st = mux_complete_popup_opened(host->engine, host->now_ms, req->id);
        return record_comp(host, COMP_POPUP_OPENED, st, "mux_complete_popup_opened");
    }
    case MUX_REQUEST_RESIZE_POPUP:
        printf("REQ id=%llu resize_popup client=%u size=%ux%u\n",
               (unsigned long long)req->id, (unsigned int)req->client_id,
               (unsigned int)req->width, (unsigned int)req->height);
        return 0;
    case MUX_REQUEST_WRITE_POPUP:
        printf("REQ id=%llu write_popup client=%u data=",
               (unsigned long long)req->id, (unsigned int)req->client_id);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    case MUX_REQUEST_CLOSE_POPUP:
        printf("REQ id=%llu close_popup client=%u\n",
               (unsigned long long)req->id, (unsigned int)req->client_id);
        return 0;
    case MUX_REQUEST_CREATE_TEMP_FILE: {
        char path[64];
        host->next_temp_id += 1;
        snprintf(path, sizeof path, "/tmp/mux-host-%u", (unsigned int)host->next_temp_id);
        printf("REQ id=%llu create_temp_file bytes=%u path=%s\n",
               (unsigned long long)req->id, (unsigned int)len, path);
        int32_t st = mux_complete_temp_file_created(
            host->engine, host->now_ms, req->id, (const uint8_t *)path, strlen(path));
        return record_comp(host, COMP_TEMP_FILE_CREATED, st,
                           "mux_complete_temp_file_created");
    }
    case MUX_REQUEST_REMOVE_FILE:
        printf("REQ id=%llu remove_file path=", (unsigned long long)req->id);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    case MUX_REQUEST_LOOKUP_ACCOUNT: {
        if (req->mode >= 1 && req->mode <= 2) {
            host->account_kind_counts[req->mode] += 1;
        }
        printf("REQ id=%llu lookup_account mode=%u name=",
               (unsigned long long)req->id, (unsigned int)req->mode);
        print_escaped(buf, len);
        putchar('\n');
        int32_t st;
        if (req->mode == MUX_ACCOUNT_USER && bytes_equal(buf, len, "alice")) {
            st = mux_complete_account_resolved(
                host->engine, host->now_ms, req->id, 1, 2000,
                (const uint8_t *)"alice", 5);
        } else if (req->mode == MUX_ACCOUNT_USER && bytes_equal(buf, len, "bob")) {
            st = mux_complete_account_resolved(
                host->engine, host->now_ms, req->id, 1, 2001,
                (const uint8_t *)"bob", 3);
        } else if (req->mode == MUX_ACCOUNT_GROUP && bytes_equal(buf, len, "devs")) {
            st = mux_complete_account_resolved(
                host->engine, host->now_ms, req->id, 1, 3000,
                (const uint8_t *)"devs", 4);
        } else {
            st = mux_complete_account_resolved(
                host->engine, host->now_ms, req->id, 0, 0, NULL, 0);
        }
        return record_comp(host, COMP_ACCOUNT_RESOLVED, st,
                           "mux_complete_account_resolved");
    }
    case MUX_REQUEST_LOOKUP_ACCOUNT_NAMES:
        return handle_account_names(host, req, buf, len);
    case MUX_REQUEST_QUERY_TERMINALS: {
        printf("REQ id=%llu query_terminals\n", (unsigned long long)req->id);
        const char *rep = "xterm-256color: RGB\n";
        int32_t st = mux_complete_terminals_report(
            host->engine, host->now_ms, req->id, (const uint8_t *)rep, strlen(rep));
        return record_comp(host, COMP_TERMINALS_REPORT, st,
                           "mux_complete_terminals_report");
    }
    case MUX_REQUEST_QUERY_JOBS: {
        printf("REQ id=%llu query_jobs\n", (unsigned long long)req->id);
        const char *rep = "job 1: running\n";
        int32_t st = mux_complete_jobs_report(
            host->engine, host->now_ms, req->id, (const uint8_t *)rep, strlen(rep));
        return record_comp(host, COMP_JOBS_REPORT, st, "mux_complete_jobs_report");
    }
    case MUX_REQUEST_CHECK_EXECUTABLE: {
        printf("REQ id=%llu check_executable path=", (unsigned long long)req->id);
        print_escaped(buf, len);
        putchar('\n');
        uint32_t result = bytes_equal(buf, len, "/bin/zsh")
            ? MUX_EXECUTABLE_YES
            : MUX_EXECUTABLE_NO;
        host->executable_counts[result] += 1;
        int32_t st = mux_complete_executable_checked(
            host->engine, host->now_ms, req->id, result);
        return record_comp(host, COMP_EXECUTABLE_CHECKED, st,
                           "mux_complete_executable_checked");
    }
    case MUX_REQUEST_CANCEL_JOB:
        printf("REQ id=%llu cancel_job target=%llu\n",
               (unsigned long long)req->id, (unsigned long long)req->target_request_id);
        return 0;
    case MUX_REQUEST_CANCEL_PANE_INPUT:
        printf("REQ id=%llu cancel_pane_input target=%llu\n",
               (unsigned long long)req->id, (unsigned long long)req->target_request_id);
        return 0;
    default:
        fprintf(stderr, "unhandled request kind: %u\n", (unsigned int)req->kind);
        return -1;
    }
}

static int print_reply(host_state *host, const mux_reply *reply, const uint8_t *buf, size_t len)
{
    if (reply->kind == MUX_REPLY_CLIENT_CONNECTED) {
        if (reply->client_id < IDS_CAP) {
            host->client_live[reply->client_id] = 1;
        }
        printf("REPLY client_connected=%u\n", (unsigned int)reply->client_id);
        return 0;
    }
    if (reply->kind == MUX_REPLY_ERROR) {
        fputs("REPLY error=", stdout);
        print_escaped(buf, len);
        putchar('\n');
        return 0;
    }
    if (reply->kind == MUX_REPLY_OK && reply->line_count > 0) {
        size_t off = 0;
        const uint8_t *line = NULL;
        size_t line_len = 0;
        printf("REPLY ok lines=%u", (unsigned int)reply->line_count);
        for (uint32_t i = 0; i < reply->line_count && i < 2; i++) {
            if (next_record(buf, len, &off, &line, &line_len) != 0) {
                return -1;
            }
            fputs(" | ", stdout);
            print_escaped(line, line_len);
        }
        putchar('\n');
        return 0;
    }
    if (reply->kind == MUX_REPLY_EXIT_STATUS) {
        printf("REPLY exit_status=%u lines=%u\n",
               (unsigned int)reply->exit_status, (unsigned int)reply->line_count);
        return 0;
    }
    return 0;
}

static int drain(host_state *host)
{
    uint8_t buf[BUFFER_CAP];
    for (int step = 0; step < STEPS_MAX; step++) {
        mux_request req;
        size_t len = 0;
        memset(&req, 0, sizeof req);
        int32_t rc = mux_next_request(host->engine, &req, buf, sizeof buf, &len);
        if (rc == MUX_ABSENT) {
            break;
        }
        if (rc != MUX_OK) {
            fprintf(stderr, "mux_next_request failed: %d\n", (int)rc);
            return -1;
        }
        if (handle_request(host, &req, buf, len) != 0) {
            return -1;
        }
    }
    for (int step = 0; step < STEPS_MAX; step++) {
        mux_reply reply;
        size_t len = 0;
        memset(&reply, 0, sizeof reply);
        int32_t rc = mux_next_reply(host->engine, &reply, buf, sizeof buf, &len);
        if (rc == MUX_ABSENT) {
            return 0;
        }
        if (rc != MUX_OK) {
            fprintf(stderr, "mux_next_reply failed: %d\n", (int)rc);
            return -1;
        }
        if (print_reply(host, &reply, buf, len) != 0) {
            return -1;
        }
    }
    fprintf(stderr, "too many replies to drain\n");
    return -1;
}

static int submit_cmd(host_state *host, int has_client, uint32_t client_id,
                      const char *const *args, size_t count)
{
    mux_bytes argv[24];
    mux_caller caller;
    if (count > 24) {
        return -1;
    }
    for (size_t i = 0; i < count; i++) {
        argv[i] = bytes_of(args[i]);
    }
    memset(&caller, 0, sizeof caller);
    caller.has_client = has_client ? 1u : 0u;
    caller.client_id = client_id;
    int32_t rc = mux_submit_command(host->engine, host->now_ms,
                                    has_client ? &caller : NULL, argv, count);
    host->input_counts[IN_COMMAND] += 1;
    host->now_ms += 10;
    if (rc != MUX_OK) {
        fprintf(stderr, "mux_submit_command failed: %d\n", (int)rc);
        return -1;
    }
    return drain(host);
}

static int submit_text(host_state *host, const char *text)
{
    int32_t rc = mux_submit_command_text(host->engine, host->now_ms, NULL,
                                         (const uint8_t *)text, strlen(text));
    host->input_counts[IN_COMMAND_TEXT] += 1;
    host->now_ms += 10;
    if (rc != MUX_OK) {
        fprintf(stderr, "mux_submit_command_text failed: %d\n", (int)rc);
        return -1;
    }
    return drain(host);
}

static int connect_client(host_state *host, const char *name, const char *tty,
                          uint32_t kind, int has_session, uint32_t session_id,
                          uint32_t w, uint32_t h, uint32_t peer_kind,
                          uint32_t peer_uid, const char *peer_user)
{
    mux_client_connect spec;
    memset(&spec, 0, sizeof spec);
    spec.name = bytes_of(name);
    spec.tty = bytes_of(tty);
    spec.kind = kind;
    spec.has_session = has_session ? 1u : 0u;
    spec.session_id = session_id;
    spec.width = w;
    spec.height = h;
    spec.features = MUX_TERM_FEATURE_UTF8
        | MUX_TERM_FEATURE_CLIPBOARD
        | MUX_TERM_FEATURE_EXTENDED_KEYS
        | MUX_TERM_FEATURE_FOCUS_EVENTS
        | MUX_TERM_FEATURE_RGB
        | MUX_TERM_FEATURE_HYPERLINKS
        | MUX_TERM_FEATURE_SYNC_OUTPUT;
    spec.peer_kind = peer_kind;
    spec.peer_uid = peer_uid;
    if (peer_user != NULL) {
        spec.has_peer_user = 1;
        spec.peer_user = bytes_of(peer_user);
    }
    int32_t rc = mux_submit_client_connect(host->engine, host->now_ms, &spec);
    host->input_counts[IN_CLIENT_CONNECT] += 1;
    if (kind >= 1 && kind <= 2) {
        host->client_kind_counts[kind] += 1;
    }
    if (peer_kind >= 1 && peer_kind <= 3) {
        host->peer_kind_counts[peer_kind] += 1;
    }
    host->now_ms += 10;
    if (rc != MUX_OK) {
        fprintf(stderr, "mux_submit_client_connect failed: %d\n", (int)rc);
        return -1;
    }
    return drain(host);
}

static int send_key_name(host_state *host, uint32_t client_id, const char *name)
{
    uint64_t key = 0;
    int32_t rc = mux_parse_key((const uint8_t *)name, strlen(name), &key);
    if (rc != MUX_OK) {
        fprintf(stderr, "mux_parse_key(%s) failed: %d\n", name, (int)rc);
        return -1;
    }
    rc = mux_submit_key(host->engine, host->now_ms, client_id, key);
    host->input_counts[IN_KEY] += 1;
    host->now_ms += 10;
    if (rc != MUX_OK) {
        fprintf(stderr, "mux_submit_key(%s) failed: %d\n", name, (int)rc);
        return -1;
    }
    return drain(host);
}

static int type_ascii(host_state *host, uint32_t client_id, const char *text)
{
    size_t n = strlen(text);
    for (size_t i = 0; i < n; i++) {
        int32_t rc = mux_submit_key(host->engine, host->now_ms, client_id,
                                    (uint64_t)(uint8_t)text[i]);
        host->input_counts[IN_KEY] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK) {
            fprintf(stderr, "mux_submit_key ascii failed: %d\n", (int)rc);
            return -1;
        }
        if (drain(host) != 0) {
            return -1;
        }
    }
    return 0;
}

static int send_mouse(host_state *host, uint32_t client_id, uint32_t x, uint32_t y,
                      uint32_t kind, uint32_t button, uint32_t encoding)
{
    mux_mouse_event ev;
    memset(&ev, 0, sizeof ev);
    ev.x = x;
    ev.y = y;
    ev.kind = kind;
    ev.button = button;
    ev.has_button = (button != 0) ? 1u : 0u;
    ev.encoding = encoding;
    int32_t rc = mux_submit_mouse(host->engine, host->now_ms, client_id, &ev);
    host->input_counts[IN_MOUSE] += 1;
    if (kind >= 1 && kind <= 6) {
        host->mouse_event_counts[kind] += 1;
    }
    if (button < 12) {
        host->mouse_button_counts[button] += 1;
    }
    if (encoding >= 1 && encoding <= 2) {
        host->mouse_encoding_counts[encoding] += 1;
    }
    host->now_ms += 10;
    if (rc != MUX_OK) {
        fprintf(stderr, "mux_submit_mouse failed: %d\n", (int)rc);
        return -1;
    }
    return drain(host);
}

static int push_pane_fact(host_state *host, uint32_t pane_id, const mux_pane_fact *fact)
{
    int32_t rc = mux_submit_pane_fact(host->engine, host->now_ms, pane_id, fact);
    host->input_counts[IN_PANE_FACT] += 1;
    if (fact->kind > 0 && fact->kind <= PANE_FACT_MAX) {
        host->pane_fact_counts[fact->kind] += 1;
    }
    if (fact->kind == MUX_PANE_FACT_ALTERNATE_SCREEN && fact->value <= 1) {
        host->alt_screen_counts[fact->value] += 1;
    } else if (fact->kind == MUX_PANE_FACT_CURSOR && fact->cursor.shape <= 3) {
        host->cursor_shape_counts[fact->cursor.shape] += 1;
    } else if (fact->kind == MUX_PANE_FACT_PROGRESS_BAR && fact->progress_bar.state <= 4) {
        host->progress_bar_counts[fact->progress_bar.state] += 1;
    } else if (fact->kind == MUX_PANE_FACT_KEY_MODES) {
        if (fact->key_modes.cursor_keys <= 1) {
            host->cursor_keys_counts[fact->key_modes.cursor_keys] += 1;
        }
        if (fact->key_modes.keypad <= 1) {
            host->keypad_counts[fact->key_modes.keypad] += 1;
        }
        if (fact->key_modes.bracketed_paste <= 1) {
            host->bpaste_counts[fact->key_modes.bracketed_paste] += 1;
        }
        if (fact->key_modes.extended_keys <= 2) {
            host->ext_keys_counts[fact->key_modes.extended_keys] += 1;
        }
        if (fact->key_modes.extended_keys_format >= 1
            && fact->key_modes.extended_keys_format <= 2) {
            host->ext_fmt_counts[fact->key_modes.extended_keys_format] += 1;
        }
    }
    host->now_ms += 10;
    if (rc != MUX_OK) {
        fprintf(stderr, "mux_submit_pane_fact(%u) failed: %d\n",
                (unsigned int)fact->kind, (int)rc);
        return -1;
    }
    return drain(host);
}

static int push_all_pane_facts(host_state *host, uint32_t pane_id)
{
    mux_pane_fact fact;
    const uint32_t tabs[3] = { 8u, 16u, 24u };

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_TITLE;
    fact.bytes = bytes_of("shell-title");
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_WORKING_DIRECTORY;
    fact.bytes = bytes_of("/work/dir");
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_CURRENT_COMMAND;
    fact.bytes = bytes_of("zsh");
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_CURRENT_PID;
    fact.value = 5555;
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_ALTERNATE_SCREEN;
    fact.value = MUX_ALT_SCREEN_NORMAL;
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_KEY_MODES;
    fact.key_modes.cursor_keys = MUX_CURSOR_KEYS_APPLICATION;
    fact.key_modes.keypad = MUX_KEYPAD_NORMAL;
    fact.key_modes.bracketed_paste = MUX_BRACKETED_PASTE_ENABLED;
    fact.key_modes.extended_keys = MUX_EXTENDED_KEYS_MODE1;
    fact.key_modes.extended_keys_format = MUX_EXTENDED_KEYS_FORMAT_CSI_U;
    fact.key_modes.backspace = 0x7f;
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_MOUSE_MODES;
    fact.value = MUX_MOUSE_MODE_STANDARD | MUX_MOUSE_MODE_BUTTON | MUX_MOUSE_MODE_SGR;
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_CURSOR;
    fact.cursor.x = 4;
    fact.cursor.y = 2;
    fact.cursor.saved_x = 1;
    fact.cursor.saved_y = 0;
    fact.cursor.visible = 1;
    fact.cursor.shape = MUX_CURSOR_SHAPE_BLOCK;
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_HISTORY;
    fact.history.size = 120;
    fact.history.copy_offset = 10;
    fact.history.copy_size = 50;
    fact.history.bytes = 9000;
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_TERMINAL_MODES;
    fact.value = MUX_TERM_MODE_FOCUS_EVENTS | MUX_TERM_MODE_WRAP;
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_PATH;
    fact.bytes = bytes_of("/tmp/pane0");
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_PROGRESS_BAR;
    fact.progress_bar.state = MUX_PROGRESS_BAR_NORMAL;
    fact.progress_bar.progress = 42;
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_TTY;
    fact.bytes = bytes_of("/dev/pts/10");
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_CURSOR_CHARACTER;
    fact.value = 1;
    fact.bytes = bytes_of("X");
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_COLOURS;
    fact.colours.fg = 2;
    fact.colours.bg = 0;
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_SCROLL_REGION;
    fact.scroll_region.upper = 1;
    fact.scroll_region.lower = 20;
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_OUTPUT;
    fact.output.generation = 3;
    fact.output.unseen_changes = 1;
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_SEARCH_STRING;
    fact.bytes = bytes_of("needle");
    if (push_pane_fact(host, pane_id, &fact) != 0) { return -1; }

    memset(&fact, 0, sizeof fact);
    fact.kind = MUX_PANE_FACT_TABS;
    fact.tabs = tabs;
    fact.tabs_count = 3;
    return push_pane_fact(host, pane_id, &fact);
}

static int read_direct_state(const host_state *host, uint32_t session_id,
                             uint32_t window_id, uint32_t client_id)
{
    uint32_t ids[IDS_CAP];
    size_t len = 0;
    uint8_t buf[BUFFER_CAP];

    if (mux_read_sessions(host->engine, ids, IDS_CAP, &len) != MUX_OK || len == 0) {
        return -1;
    }
    printf("READ sessions=%u", (unsigned int)len);
    if (mux_read_windows(host->engine, ids, IDS_CAP, &len) != MUX_OK || len == 0) {
        return -1;
    }
    printf(" windows=%u", (unsigned int)len);
    if (mux_read_panes(host->engine, ids, IDS_CAP, &len) != MUX_OK || len == 0) {
        return -1;
    }
    printf(" panes=%u", (unsigned int)len);
    if (mux_read_clients(host->engine, ids, IDS_CAP, &len) != MUX_OK || len == 0) {
        return -1;
    }
    printf(" clients=%u\n", (unsigned int)len);

    mux_session_info sinfo;
    memset(&sinfo, 0, sizeof sinfo);
    if (mux_read_session_info(host->engine, session_id, &sinfo) != MUX_OK) { return -1; }
    if (mux_read_session_name(host->engine, session_id, buf, sizeof buf, &len) != MUX_OK
        || len == 0) {
        return -1;
    }
    printf("READ session id=%u name=", (unsigned int)sinfo.id);
    print_escaped(buf, len);
    if (mux_read_session_group(host->engine, session_id, buf, sizeof buf, &len) != MUX_OK
        || len == 0) {
        return -1;
    }
    fputs(" group=", stdout);
    print_escaped(buf, len);
    printf(" wins=%u attached=%u\n",
           (unsigned int)sinfo.window_count, (unsigned int)sinfo.attached_count);

    mux_window_info winfo;
    mux_pane_rect prects[IDS_CAP];
    memset(&winfo, 0, sizeof winfo);
    if (mux_read_window_info(host->engine, window_id, &winfo) != MUX_OK) { return -1; }
    size_t wname_len = 0;
    if (mux_read_window_name(host->engine, window_id, buf, sizeof buf, &wname_len) != MUX_OK
        || wname_len == 0) {
        return -1;
    }
    if (mux_read_window_panes(host->engine, window_id, prects, IDS_CAP, &len) != MUX_OK
        || len == 0) {
        return -1;
    }
    printf("READ window id=%u name=", (unsigned int)winfo.id);
    print_escaped(buf, wname_len);
    printf(" size=%ux%u panes=%u\n",
           (unsigned int)winfo.width, (unsigned int)winfo.height, (unsigned int)len);

    mux_client_info cinfo;
    mux_client_details cdet;
    memset(&cinfo, 0, sizeof cinfo);
    memset(&cdet, 0, sizeof cdet);
    if (mux_read_client_info(host->engine, client_id, &cinfo) != MUX_OK) { return -1; }
    if (mux_read_client_details(host->engine, client_id, &cdet) != MUX_OK) { return -1; }
    printf("READ client id=%u kind=%u size=%ux%u theme=%u",
           (unsigned int)cinfo.id, (unsigned int)cdet.kind,
           (unsigned int)cdet.width, (unsigned int)cdet.height,
           (unsigned int)cdet.theme);
    if (mux_read_client_name(host->engine, client_id, buf, sizeof buf, &len) != MUX_OK
        || len == 0) {
        return -1;
    }
    fputs(" name=", stdout);
    print_escaped(buf, len);
    if (mux_read_client_tty(host->engine, client_id, buf, sizeof buf, &len) != MUX_OK
        || len == 0) {
        return -1;
    }
    fputs(" tty=", stdout);
    print_escaped(buf, len);
    if (mux_read_client_key_table(host->engine, client_id, buf, sizeof buf, &len) != MUX_OK
        || len == 0) {
        return -1;
    }
    fputs(" table=", stdout);
    print_escaped(buf, len);
    if (mux_read_client_message(host->engine, client_id, buf, sizeof buf, &len) != MUX_OK
        || len == 0) {
        return -1;
    }
    fputs(" msg=", stdout);
    print_escaped(buf, len);
    putchar('\n');
    return 0;
}

static int read_pane_facts_snapshot(const host_state *host, uint32_t pane_id)
{
    mux_pane_facts pf;
    uint8_t buf[BUFFER_CAP];
    uint32_t tabs[16];
    size_t len = 0;

    memset(&pf, 0, sizeof pf);
    if (mux_read_pane_facts(host->engine, pane_id, &pf) != MUX_OK) { return -1; }
    if (mux_read_pane_tabs(host->engine, pane_id, tabs, 16, &len) != MUX_OK || len != 3) {
        return -1;
    }
    printf("READ pane_facts pane=%%%u pid=%u cur=%u,%u hist=%u/%llu tabs=%u,%u,%u",
           (unsigned int)pf.pane_id, (unsigned int)pf.current_pid,
           (unsigned int)pf.cursor.x, (unsigned int)pf.cursor.y,
           (unsigned int)pf.history.size, (unsigned long long)pf.history.bytes,
           (unsigned int)tabs[0], (unsigned int)tabs[1], (unsigned int)tabs[2]);
    for (uint32_t kind = MUX_PANE_BYTES_TITLE; kind <= MUX_PANE_BYTES_SHELL; kind++) {
        if (mux_read_pane_fact_bytes(host->engine, pane_id, kind, buf, sizeof buf, &len)
            != MUX_OK) {
            fprintf(stderr, "mux_read_pane_fact_bytes(%u) failed\n", (unsigned int)kind);
            return -1;
        }
        printf(" b%u=", (unsigned int)kind);
        print_escaped(buf, len);
    }
    putchar('\n');
    return 0;
}

static int read_base_client_view(host_state *host, uint32_t client_id)
{
    mux_client_view cv;
    mux_view_pane panes[16];
    mux_view_run runs[2048];
    mux_view_status_line sl;
    mux_view_span spans[256];
    mux_view_range ranges[64];
    mux_view_pane_status psl[16];
    uint8_t text[BUFFER_CAP];
    uint8_t links[BUFFER_CAP];
    size_t n = 0;

    memset(&cv, 0, sizeof cv);
    if (mux_build_client_view(host->engine, host->now_ms, client_id, &cv) != MUX_OK) {
        fprintf(stderr, "mux_build_client_view failed\n");
        return -1;
    }
    if (mux_view_panes(host->engine, panes, 16, &n) != MUX_OK || n == 0) { return -1; }
    size_t run_count = 0;
    if (mux_view_runs(host->engine, runs, 2048, &run_count) != MUX_OK || run_count == 0) {
        return -1;
    }
    printf("VIEW base client=%u size=%ux%u panes=%u runs=%u status=%u psl=%u over=%u\n",
           (unsigned int)cv.client_id, (unsigned int)cv.client_width,
           (unsigned int)cv.client_height, (unsigned int)n, (unsigned int)run_count,
           (unsigned int)cv.status_line_count, (unsigned int)cv.pane_status_count,
           (unsigned int)cv.status_override_kind);

    memset(&sl, 0, sizeof sl);
    if (mux_view_status_line_info(host->engine, 0, &sl) != MUX_OK) { return -1; }
    size_t sp_n = 0, rg_n = 0, tx_n = 0, lk_n = 0;
    if (mux_view_status_line_spans(host->engine, 0, spans, 256, &sp_n) != MUX_OK || sp_n == 0) {
        return -1;
    }
    if (mux_view_status_line_ranges(host->engine, 0, ranges, 64, &rg_n) != MUX_OK || rg_n == 0) {
        return -1;
    }
    if (mux_view_status_line_text(host->engine, 0, text, sizeof text, &tx_n) != MUX_OK
        || tx_n == 0) {
        return -1;
    }
    if (mux_view_status_line_links(host->engine, 0, links, sizeof links, &lk_n) != MUX_OK
        || lk_n == 0) {
        return -1;
    }
    printf("VIEW status0 spans=%u ranges=%u text_len=%u links=",
           (unsigned int)sp_n, (unsigned int)rg_n, (unsigned int)tx_n);
    print_escaped(links, lk_n);
    putchar('\n');

    size_t psl_n = 0;
    if (mux_view_pane_status_lines(host->engine, psl, 16, &psl_n) != MUX_OK || psl_n == 0) {
        return -1;
    }
    if (mux_view_pane_status_spans(host->engine, 0, spans, 256, &sp_n) != MUX_OK || sp_n == 0) {
        return -1;
    }
    if (mux_view_pane_status_ranges(host->engine, 0, ranges, 64, &rg_n) != MUX_OK || rg_n == 0) {
        return -1;
    }
    if (mux_view_pane_status_text(host->engine, 0, text, sizeof text, &tx_n) != MUX_OK
        || tx_n == 0) {
        return -1;
    }
    if (mux_view_pane_status_links(host->engine, 0, links, sizeof links, &lk_n) != MUX_OK
        || lk_n == 0) {
        return -1;
    }
    printf("VIEW pane_status0 pane=%%%u spans=%u ranges=%u links=",
           (unsigned int)psl[0].pane_id, (unsigned int)sp_n, (unsigned int)rg_n);
    print_escaped(links, lk_n);
    putchar('\n');

    if (mux_view_override_spans(host->engine, spans, 256, &sp_n) != MUX_OK || sp_n == 0) {
        return -1;
    }
    if (mux_view_override_text(host->engine, text, sizeof text, &tx_n) != MUX_OK || tx_n == 0) {
        return -1;
    }
    if (mux_view_override_links(host->engine, links, sizeof links, &lk_n) != MUX_OK || lk_n == 0) {
        return -1;
    }
    uint8_t raw[BUFFER_CAP];
    size_t raw_n = 0;
    if (mux_view_override_raw_text(host->engine, raw, sizeof raw, &raw_n) != MUX_OK
        || raw_n == 0) {
        return -1;
    }
    printf("VIEW override spans=%u links=", (unsigned int)sp_n);
    print_escaped(links, lk_n);
    fputs(" raw=", stdout);
    print_escaped(raw, raw_n);
    putchar('\n');
    return 0;
}

static int read_prompt_view_snapshot(const host_state *host, const char *tag,
                                     const mux_prompt_view *pv, int require_links)
{
    uint8_t buf[BUFFER_CAP];
    mux_view_span spans[256];
    size_t n = 0;

    printf("PROMPT %s type=%u cur=%u", tag, (unsigned int)pv->prompt_type,
           (unsigned int)pv->cursor);
    if (mux_prompt_view_label(host->engine, buf, sizeof buf, &n) != MUX_OK) { return -1; }
    fputs(" label=", stdout);
    print_escaped(buf, n);
    if (mux_prompt_view_text(host->engine, buf, sizeof buf, &n) != MUX_OK || n == 0) {
        return -1;
    }
    fputs(" text=", stdout);
    print_escaped(buf, n);
    if (mux_prompt_view_rendered(host->engine, buf, sizeof buf, &n) != MUX_OK || n == 0) {
        return -1;
    }
    fputs(" rendered=", stdout);
    print_escaped(buf, n);
    if (mux_prompt_view_spans(host->engine, spans, 256, &n) != MUX_OK || n == 0) {
        return -1;
    }
    printf(" spans=%u", (unsigned int)n);
    if (mux_prompt_view_span_text(host->engine, buf, sizeof buf, &n) != MUX_OK || n == 0) {
        return -1;
    }
    if (mux_prompt_view_span_links(host->engine, buf, sizeof buf, &n) != MUX_OK) {
        return -1;
    }
    if (require_links && n == 0) {
        return -1;
    }
    fputs(" links=", stdout);
    print_escaped(buf, n);
    putchar('\n');
    return 0;
}

static int read_menu_view(host_state *host, uint32_t client_id)
{
    mux_client_view cv;
    mux_view_menu menu;
    mux_view_menu_row rows[16];
    mux_view_span spans[256];
    uint8_t text[BUFFER_CAP];
    uint8_t links[BUFFER_CAP];
    size_t n = 0, tx_n = 0, lk_n = 0;

    memset(&cv, 0, sizeof cv);
    memset(&menu, 0, sizeof menu);
    if (mux_build_client_view(host->engine, host->now_ms, client_id, &cv) != MUX_OK) {
        return -1;
    }
    if (mux_view_menu_info(host->engine, &menu) != MUX_OK) { return -1; }
    if (mux_view_menu_title_spans(host->engine, spans, 256, &n) != MUX_OK || n == 0) {
        return -1;
    }
    if (mux_view_menu_title_text(host->engine, text, sizeof text, &tx_n) != MUX_OK || tx_n == 0) {
        return -1;
    }
    if (mux_view_menu_title_links(host->engine, links, sizeof links, &lk_n) != MUX_OK
        || lk_n == 0) {
        return -1;
    }
    size_t rn = 0;
    if (mux_view_menu_rows(host->engine, rows, 16, &rn) != MUX_OK || rn == 0) { return -1; }
    printf("VIEW menu size=%ux%u rows=%u title_links=",
           (unsigned int)menu.width, (unsigned int)menu.height, (unsigned int)rn);
    print_escaped(links, lk_n);
    if (mux_view_menu_row_spans(host->engine, 0, spans, 256, &n) != MUX_OK || n == 0) {
        return -1;
    }
    if (mux_view_menu_row_text(host->engine, 0, text, sizeof text, &tx_n) != MUX_OK || tx_n == 0) {
        return -1;
    }
    if (mux_view_menu_row_links(host->engine, 0, links, sizeof links, &lk_n) != MUX_OK
        || lk_n == 0) {
        return -1;
    }
    printf(" row0_spans=%u row0_links=", (unsigned int)n);
    print_escaped(links, lk_n);
    putchar('\n');
    return 0;
}

static int read_display_panes_view(host_state *host, uint32_t client_id)
{
    mux_client_view cv;
    mux_view_display_panes dp;
    mux_view_display_pane_entry entries[16];
    mux_view_span spans[256];
    uint8_t text[BUFFER_CAP];
    uint8_t links[BUFFER_CAP];
    size_t n = 0, sp_n = 0, tx_n = 0, lk_n = 0;

    memset(&cv, 0, sizeof cv);
    memset(&dp, 0, sizeof dp);
    if (mux_build_client_view(host->engine, host->now_ms, client_id, &cv) != MUX_OK) {
        return -1;
    }
    if (mux_view_display_panes_info(host->engine, &dp) != MUX_OK) { return -1; }
    if (mux_view_display_panes_entries(host->engine, entries, 16, &n) != MUX_OK || n == 0) {
        return -1;
    }
    if (mux_view_display_panes_entry_format_spans(host->engine, 0, spans, 256, &sp_n) != MUX_OK
        || sp_n == 0) {
        return -1;
    }
    if (mux_view_display_panes_entry_format_text(host->engine, 0, text, sizeof text, &tx_n)
        != MUX_OK || tx_n == 0) {
        return -1;
    }
    if (mux_view_display_panes_entry_format_links(host->engine, 0, links, sizeof links, &lk_n)
        != MUX_OK || lk_n == 0) {
        return -1;
    }
    printf("VIEW display_panes pane=%%%u entries=%u e0=%%%u:%u fmt_links=",
           (unsigned int)dp.pane_id, (unsigned int)n,
           (unsigned int)entries[0].pane_id, (unsigned int)entries[0].number);
    print_escaped(links, lk_n);
    putchar('\n');
    return 0;
}

static int read_popup_view(host_state *host, uint32_t client_id)
{
    mux_client_view cv;
    mux_view_popup pop;
    mux_view_span spans[256];
    uint8_t text[BUFFER_CAP];
    uint8_t links[BUFFER_CAP];
    size_t sp_n = 0, tx_n = 0, lk_n = 0;

    memset(&cv, 0, sizeof cv);
    memset(&pop, 0, sizeof pop);
    if (mux_build_client_view(host->engine, host->now_ms, client_id, &cv) != MUX_OK) {
        return -1;
    }
    if (mux_view_popup_info(host->engine, &pop) != MUX_OK) { return -1; }
    if (mux_view_popup_title_spans(host->engine, spans, 256, &sp_n) != MUX_OK || sp_n == 0) {
        return -1;
    }
    if (mux_view_popup_title_text(host->engine, text, sizeof text, &tx_n) != MUX_OK || tx_n == 0) {
        return -1;
    }
    if (mux_view_popup_title_links(host->engine, links, sizeof links, &lk_n) != MUX_OK
        || lk_n == 0) {
        return -1;
    }
    printf("VIEW popup size=%ux%u title_spans=%u title_links=",
           (unsigned int)pop.width, (unsigned int)pop.height, (unsigned int)sp_n);
    print_escaped(links, lk_n);
    putchar('\n');
    return 0;
}

static int read_tree_view_slots_and_help(host_state *host, uint32_t pane_id)
{
    mux_tree_view tv;
    mux_tree_view_row rows[64];
    mux_tree_preview_slot slots[16];
    mux_view_status_line lines[64];
    mux_view_span spans[256];
    uint8_t text[BUFFER_CAP];
    uint8_t links[BUFFER_CAP];
    size_t n = 0, sp_n = 0, tx_n = 0, lk_n = 0;

    memset(&tv, 0, sizeof tv);
    if (mux_build_pane_tree_view(host->engine, host->now_ms, pane_id, 100, 45, &tv) != MUX_OK) {
        return -1;
    }
    if (mux_tree_view_rows(host->engine, rows, 64, &n) != MUX_OK || n == 0) { return -1; }
    if (mux_tree_view_row_spans(host->engine, 0, spans, 256, &sp_n) != MUX_OK || sp_n == 0) {
        return -1;
    }
    if (mux_tree_view_row_text(host->engine, 0, text, sizeof text, &tx_n) != MUX_OK || tx_n == 0) {
        return -1;
    }
    if (mux_tree_view_row_links(host->engine, 0, links, sizeof links, &lk_n) != MUX_OK
        || lk_n == 0) {
        return -1;
    }
    printf("TREE slots mode=%u rows=%u tagged=%u row0_links=",
           (unsigned int)tv.mode_kind, (unsigned int)n, (unsigned int)tv.tagged_count);
    print_escaped(links, lk_n);
    if (mux_tree_view_filter(host->engine, text, sizeof text, &tx_n) != MUX_OK || tx_n == 0) {
        return -1;
    }
    fputs(" filter=", stdout);
    print_escaped(text, tx_n);
    if (mux_tree_view_search(host->engine, text, sizeof text, &tx_n) != MUX_OK || tx_n == 0) {
        return -1;
    }
    fputs(" search=", stdout);
    print_escaped(text, tx_n);
    if (mux_tree_view_preview_title(host->engine, text, sizeof text, &tx_n) != MUX_OK
        || tx_n == 0) {
        return -1;
    }
    fputs(" title=", stdout);
    print_escaped(text, tx_n);

    size_t sn = 0;
    if (mux_tree_view_preview_slots(host->engine, slots, 16, &sn) != MUX_OK || sn == 0) {
        return -1;
    }
    if (mux_tree_view_preview_slot_label_spans(host->engine, 0, spans, 256, &sp_n) != MUX_OK
        || sp_n == 0) {
        return -1;
    }
    if (mux_tree_view_preview_slot_label_text(host->engine, 0, text, sizeof text, &tx_n) != MUX_OK
        || tx_n == 0) {
        return -1;
    }
    if (mux_tree_view_preview_slot_label_links(host->engine, 0, links, sizeof links, &lk_n)
        != MUX_OK || lk_n == 0) {
        return -1;
    }
    printf(" slots=%u slot0_links=", (unsigned int)sn);
    print_escaped(links, lk_n);

    size_t hn = 0;
    if (mux_tree_view_help_lines(host->engine, lines, 64, &hn) != MUX_OK || hn == 0) {
        return -1;
    }
    if (mux_tree_view_help_line_spans(host->engine, 0, spans, 256, &sp_n) != MUX_OK || sp_n == 0) {
        return -1;
    }
    if (mux_tree_view_help_line_text(host->engine, 0, text, sizeof text, &tx_n) != MUX_OK
        || tx_n == 0) {
        return -1;
    }
    if (mux_tree_view_help_line_links(host->engine, 0, links, sizeof links, &lk_n) != MUX_OK) {
        return -1;
    }
    printf(" help=%u\n", (unsigned int)hn);
    return 0;
}

static int read_tree_view_preview_lines(host_state *host, uint32_t pane_id, const char *tag)
{
    mux_tree_view tv;
    mux_view_status_line lines[64];
    mux_view_span spans[256];
    uint8_t text[BUFFER_CAP];
    uint8_t links[BUFFER_CAP];
    size_t ln = 0, sp_n = 0, tx_n = 0, lk_n = 0;

    memset(&tv, 0, sizeof tv);
    if (mux_build_pane_tree_view(host->engine, host->now_ms, pane_id, 100, 45, &tv) != MUX_OK) {
        return -1;
    }
    if (mux_tree_view_preview_lines(host->engine, lines, 64, &ln) != MUX_OK || ln == 0) {
        return -1;
    }
    if (mux_tree_view_preview_line_spans(host->engine, 0, spans, 256, &sp_n) != MUX_OK
        || sp_n == 0) {
        return -1;
    }
    if (mux_tree_view_preview_line_text(host->engine, 0, text, sizeof text, &tx_n) != MUX_OK
        || tx_n == 0) {
        return -1;
    }
    if (mux_tree_view_preview_line_links(host->engine, 0, links, sizeof links, &lk_n) != MUX_OK) {
        return -1;
    }
    printf("TREE %s mode=%u lines=%u line0_spans=%u\n",
           tag, (unsigned int)tv.mode_kind, (unsigned int)ln, (unsigned int)sp_n);
    return 0;
}

static int read_tree_view_waiting(host_state *host, uint32_t pane_id,
                                  const char *tag, int expect_visible,
                                  const char *expect_text)
{
    mux_tree_view tv;
    uint8_t text[128];
    size_t tx_n = 0;

    memset(&tv, 0, sizeof tv);
    if (mux_build_pane_tree_view(host->engine, host->now_ms, pane_id, 100, 45, &tv) != MUX_OK) {
        return -1;
    }
    int visible = (tv.flags & MUX_TREE_FLAG_WAITING_VISIBLE) != 0;
    if (visible != expect_visible) {
        fprintf(stderr, "tree waiting %s visible=%d expected=%d\n", tag, visible, expect_visible);
        return -1;
    }
    if (!visible) {
        if (tv.waiting_box_x != 0 || tv.waiting_box_y != 0 || tv.waiting_box_width != 0
            || tv.waiting_box_height != 0 || tv.waiting_text_x != 0 || tv.waiting_text_y != 0
            || tv.waiting_text_len != 0
            || tv.waiting_style.fg != MUX_COLOUR_DEFAULT
            || tv.waiting_style.bg != MUX_COLOUR_DEFAULT
            || tv.waiting_style.us != MUX_COLOUR_DEFAULT
            || tv.waiting_style.attrs != 0) {
            fprintf(stderr, "tree waiting %s non-zero absent fields\n", tag);
            return -1;
        }
        if (mux_tree_view_waiting_text(host->engine, text, sizeof text, &tx_n) != MUX_ABSENT) {
            fprintf(stderr, "tree waiting %s expected MUX_ABSENT\n", tag);
            return -1;
        }
        printf("TREE waiting %s visible=0\n", tag);
        return 0;
    }
    size_t probe_len = 0;
    if (mux_tree_view_waiting_text(host->engine, NULL, 0, &probe_len) != MUX_TOO_SMALL
        || probe_len != (size_t)tv.waiting_text_len) {
        fprintf(stderr, "tree waiting %s probe failed\n", tag);
        return -1;
    }
    if (mux_tree_view_waiting_text(host->engine, text, sizeof text, &tx_n) != MUX_OK
        || tx_n != (size_t)tv.waiting_text_len) {
        fprintf(stderr, "tree waiting %s text read failed\n", tag);
        return -1;
    }
    if (expect_text != NULL && !bytes_equal(text, tx_n, expect_text)) {
        fprintf(stderr, "tree waiting %s unexpected text\n", tag);
        return -1;
    }
    printf("TREE waiting %s box=%u,%u,%ux%u text=%u,%u style=%d,%d,%d,%u value=",
           tag, (unsigned int)tv.waiting_box_x, (unsigned int)tv.waiting_box_y,
           (unsigned int)tv.waiting_box_width, (unsigned int)tv.waiting_box_height,
           (unsigned int)tv.waiting_text_x, (unsigned int)tv.waiting_text_y,
           (int)tv.waiting_style.fg, (int)tv.waiting_style.bg,
           (int)tv.waiting_style.us, (unsigned int)tv.waiting_style.attrs);
    print_escaped(text, tx_n);
    putchar('\n');
    return 0;
}

static int read_tree_view_with_facts_and_job(host_state *host, uint32_t pane_id)
{
    mux_tree_view tv;
    uint8_t missing[256];
    uint8_t saved[256];
    size_t mlen = 0, slen = 0;

    memset(&tv, 0, sizeof tv);
    int32_t rc = mux_build_pane_tree_view_with_facts(
        host->engine, host->now_ms, pane_id, 100, 45,
        NULL, 0, &tv, missing, sizeof missing, &mlen);
    if (rc != MUX_NEED_FACTS || mlen != 28) {
        fprintf(stderr, "expected MUX_NEED_FACTS from tree_view_with_facts, got %d (%u)\n",
                (int)rc, (unsigned int)mlen);
        return -1;
    }
    if (mux_tree_view_missing_facts(host->engine, saved, sizeof saved, &slen) != MUX_OK
        || slen != mlen || memcmp(saved, missing, mlen) != 0) {
        fprintf(stderr, "mux_tree_view_missing_facts mismatch\n");
        return -1;
    }
    uint32_t q_kind = read_u32_le(missing + 4);
    uint32_t q_pane = read_u32_le(missing + 8);
    if (q_kind != MUX_FACT_QUERY_HISTORY_ALL_BYTES || q_pane != pane_id) {
        fprintf(stderr, "unexpected tree missing query kind=%u pane=%u\n",
                (unsigned int)q_kind, (unsigned int)q_pane);
        return -1;
    }
    mux_pane_fact_answer ans;
    memset(&ans, 0, sizeof ans);
    ans.query.kind = q_kind;
    ans.query.pane_id = q_pane;
    ans.value_kind = MUX_FACT_ANSWER_BYTES;
    ans.bytes = bytes_of("0,0,1,2,3,4");
    rc = mux_build_pane_tree_view_with_facts(
        host->engine, host->now_ms, pane_id, 100, 45,
        &ans, 1, &tv, missing, sizeof missing, &mlen);
    if (rc != MUX_OK || mlen != 0) {
        fprintf(stderr, "answered tree_view_with_facts failed: %d\n", (int)rc);
        return -1;
    }
    if (drain(host) != 0) { return -1; }
    rc = mux_build_pane_tree_view_with_facts(
        host->engine, host->now_ms, pane_id, 100, 45,
        &ans, 1, &tv, missing, sizeof missing, &mlen);
    if (rc != MUX_OK || mlen != 0) {
        fprintf(stderr, "rebuild tree_view_with_facts failed: %d\n", (int)rc);
        return -1;
    }
    if (drain(host) != 0) { return -1; }
    uint8_t text[BUFFER_CAP];
    size_t tx_n = 0;
    const char *prefix = "This expands to: ";
    size_t prefix_len = strlen(prefix);
    for (uint32_t i = 0; i < tv.preview_line_count; ++i) {
        if (mux_tree_view_preview_line_text(host->engine, i, text, sizeof text, &tx_n) != MUX_OK) {
            return -1;
        }
        while (tx_n > 0 && text[tx_n - 1] == ' ') {
            tx_n -= 1;
        }
        if (tx_n >= prefix_len && memcmp(text, prefix, prefix_len) == 0) {
            printf("TREE facts mode=%u line=", (unsigned int)tv.mode_kind);
            print_escaped(text, tx_n);
            putchar('\n');
            return 0;
        }
    }
    fprintf(stderr, "missing expanded tree preview line\n");
    return -1;
}

static int read_switch_view(host_state *host, uint32_t pane_id)
{
    mux_switch_view sv;
    mux_switch_view_row rows[32];
    mux_view_span spans[256];
    uint8_t text[BUFFER_CAP];
    uint8_t links[BUFFER_CAP];
    size_t n = 0, sp_n = 0, tx_n = 0, lk_n = 0;

    memset(&sv, 0, sizeof sv);
    if (mux_build_pane_switch_view(host->engine, host->now_ms, pane_id, 100, 45, &sv) != MUX_OK) {
        return -1;
    }
    if (mux_switch_view_filter(host->engine, text, sizeof text, &tx_n) != MUX_OK || tx_n == 0) {
        return -1;
    }
    if (mux_switch_view_rows(host->engine, rows, 32, &n) != MUX_OK || n == 0) { return -1; }
    if (mux_switch_view_row_spans(host->engine, 0, spans, 256, &sp_n) != MUX_OK || sp_n == 0) {
        return -1;
    }
    if (mux_switch_view_row_text(host->engine, 0, text, sizeof text, &tx_n) != MUX_OK || tx_n == 0) {
        return -1;
    }
    if (mux_switch_view_row_links(host->engine, 0, links, sizeof links, &lk_n) != MUX_OK) {
        return -1;
    }
    printf("SWITCH total=%u rows=%u row0_spans=%u\n",
           (unsigned int)sv.total_matches, (unsigned int)n, (unsigned int)sp_n);
    return 0;
}

static int check_enum_range(const char *label, const uint32_t *counts,
                            uint32_t first, uint32_t last, uint32_t *total_hit,
                            uint32_t *total_expected)
{
    int missing = 0;
    for (uint32_t k = first; k <= last; k++) {
        *total_expected += 1;
        if (counts[k] == 0) {
            fprintf(stderr, "missing %s value %u\n", label, (unsigned int)k);
            missing = 1;
        } else {
            *total_hit += 1;
        }
    }
    return missing;
}

static int verify_counts(const host_state *host)
{
    uint32_t req_hit = 0, comp_hit = 0, in_hit = 0, pf_hit = 0, pop_hit = 0;
    uint32_t enum_hit = 0, enum_total = 0;
    int missing = 0;

    for (uint32_t k = 1; k <= REQUEST_KIND_MAX; k++) {
        if (host->req_counts[k] == 0) {
            fprintf(stderr, "missing MUX_REQUEST kind %u\n", (unsigned int)k);
            missing = 1;
        } else {
            req_hit += 1;
        }
    }
    for (int k = 0; k < COMP_COUNT; k++) {
        if (host->comp_counts[k] == 0) {
            fprintf(stderr, "missing completion kind %d\n", k);
            missing = 1;
        } else {
            comp_hit += 1;
        }
    }
    for (int k = 0; k < IN_COUNT; k++) {
        if (host->input_counts[k] == 0) {
            fprintf(stderr, "missing input kind %d\n", k);
            missing = 1;
        } else {
            in_hit += 1;
        }
    }
    for (uint32_t k = 1; k <= PANE_FACT_MAX; k++) {
        if (host->pane_fact_counts[k] == 0) {
            fprintf(stderr, "missing pane fact kind %u\n", (unsigned int)k);
            missing = 1;
        } else {
            pf_hit += 1;
        }
    }
    for (uint32_t k = 1; k <= POPUP_FACT_MAX; k++) {
        if (host->popup_fact_counts[k] == 0) {
            fprintf(stderr, "missing popup fact kind %u\n", (unsigned int)k);
            missing = 1;
        } else {
            pop_hit += 1;
        }
    }
    missing |= check_enum_range("client_kind", host->client_kind_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("peer_kind", host->peer_kind_counts, 1, 3, &enum_hit, &enum_total);
    missing |= check_enum_range("pane_exit", host->pane_exit_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("alt_screen", host->alt_screen_counts, 0, 1, &enum_hit, &enum_total);
    missing |= check_enum_range("cursor_shape", host->cursor_shape_counts, 0, 3, &enum_hit, &enum_total);
    missing |= check_enum_range("account_kind", host->account_kind_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("executable", host->executable_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("progress_bar", host->progress_bar_counts, 0, 4, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_source", host->capture_source_counts, 1, 3, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_screen", host->capture_screen_counts, 1, 3, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_content", host->capture_content_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_bound", host->capture_bound_counts, 1, 4, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_seq", host->capture_seq_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_escape", host->capture_escape_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_lnum", host->capture_lnum_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_lflags", host->capture_lflags_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_ltime", host->capture_ltime_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_wrap", host->capture_wrap_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_empty", host->capture_empty_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_trail", host->capture_trail_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("capture_result", host->capture_result_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("clear_hl", host->clear_hl_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("pipe_dir", host->pipe_dir_counts, 1, 3, &enum_hit, &enum_total);
    missing |= check_enum_range("search_match", host->search_match_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("search_case", host->search_case_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("mouse_screen", host->mouse_screen_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("fact_query", host->fact_query_counts, 1, 5, &enum_hit, &enum_total);
    missing |= check_enum_range("fact_answer", host->fact_answer_counts, 1, 3, &enum_hit, &enum_total);
    missing |= check_enum_range("mouse_event", host->mouse_event_counts, 1, 6, &enum_hit, &enum_total);
    {
        static const uint32_t valid_buttons[9] = { 1, 2, 3, 6, 7, 8, 9, 10, 11 };
        for (size_t i = 0; i < 9; i++) {
            enum_total += 1;
            if (host->mouse_button_counts[valid_buttons[i]] == 0) {
                fprintf(stderr, "missing mouse_button value %u\n", (unsigned int)valid_buttons[i]);
                missing = 1;
            } else {
                enum_hit += 1;
            }
        }
    }
    missing |= check_enum_range("mouse_encoding", host->mouse_encoding_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("client_theme", host->client_theme_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("shell_mark", host->shell_mark_counts, 1, 3, &enum_hit, &enum_total);
    missing |= check_enum_range("cursor_keys", host->cursor_keys_counts, 0, 1, &enum_hit, &enum_total);
    missing |= check_enum_range("keypad", host->keypad_counts, 0, 1, &enum_hit, &enum_total);
    missing |= check_enum_range("bpaste", host->bpaste_counts, 0, 1, &enum_hit, &enum_total);
    missing |= check_enum_range("ext_keys", host->ext_keys_counts, 0, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("ext_fmt", host->ext_fmt_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("pane_start", host->pane_start_counts, 1, 3, &enum_hit, &enum_total);
    missing |= check_enum_range("job_stderr", host->job_stderr_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("job_output", host->job_output_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("file_write", host->file_write_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("client_bytes", host->client_bytes_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("redraw", host->redraw_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("prompt_freeze", host->prompt_freeze_counts, 1, 2, &enum_hit, &enum_total);
    {
        static const uint32_t exit_reasons[6] = {
            MUX_CLIENT_EXIT_DETACHED, MUX_CLIENT_EXIT_DETACHED_HUP,
            MUX_CLIENT_EXIT_LOST_SERVER, MUX_CLIENT_EXIT_EXITED,
            MUX_CLIENT_EXIT_SERVER_EXITED, MUX_CLIENT_EXIT_MESSAGE_PROVIDED
        };
        for (size_t i = 0; i < 6; i++) {
            enum_total += 1;
            if (host->client_exit_counts[exit_reasons[i]] == 0) {
                fprintf(stderr, "missing client_exit value %u\n", (unsigned int)exit_reasons[i]);
                missing = 1;
            } else {
                enum_hit += 1;
            }
        }
    }
    missing |= check_enum_range("copy_source", host->copy_source_counts, 1, 3, &enum_hit, &enum_total);
    missing |= check_enum_range("mode_keys", host->mode_keys_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("sel_mode", host->sel_mode_counts, 1, 3, &enum_hit, &enum_total);
    missing |= check_enum_range("line_numbers", host->line_numbers_counts, 0, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("line_num_mode", host->line_num_mode_counts, 0, 4, &enum_hit, &enum_total);
    missing |= check_enum_range("search_dir", host->search_dir_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("search_kind", host->search_kind_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("jump_kind", host->jump_kind_counts, 1, 4, &enum_hit, &enum_total);
    missing |= check_enum_range("copy_prompt_target", host->copy_prompt_target_counts, 1, 2, &enum_hit, &enum_total);
    missing |= check_enum_range("copy_format", host->copy_format_counts, 1, 1, &enum_hit, &enum_total);
    missing |= check_enum_range("copy_incr", host->copy_incr_counts, 1, 4, &enum_hit, &enum_total);
    if (host->clip_selection_count == 0) {
        fprintf(stderr, "missing clipboard selection coverage\n");
        missing = 1;
    }
    printf("COUNTS requests=%u/%u completions=%u/%u inputs=%u/%u pane_facts=%u/%u popup_facts=%u/%u enums=%u/%u\n",
           (unsigned int)req_hit, (unsigned int)REQUEST_KIND_MAX,
           (unsigned int)comp_hit, (unsigned int)COMP_COUNT,
           (unsigned int)in_hit, (unsigned int)IN_COUNT,
           (unsigned int)pf_hit, (unsigned int)PANE_FACT_MAX,
           (unsigned int)pop_hit, (unsigned int)POPUP_FACT_MAX,
           (unsigned int)enum_hit, (unsigned int)enum_total);
    return missing ? -1 : 0;
}

static int run_startup_section(host_state *host)
{
    section("startup");
    if (mux_begin_startup_config(host->engine) != MUX_OK) { return -1; }
    {
        const char *a[] = { "set-option", "-g", "@boot", "yes" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "set-option", "-s", "set-clipboard", "on" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "set-option", "-s", "get-clipboard", "request" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = {
            "set-option", "-g", "status-left",
            "#[range=window|0,link=https://st.example]S#[norange,nolink]"
        };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "set-option", "-gw", "pane-border-status", "top" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = {
            "set-option", "-gw", "pane-border-format",
            "#[range=pane|%0,link=https://pb.example]#{pane_index}:#{pane_title}#[norange,nolink]"
        };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = {
            "set-option", "-gw", "display-panes-format",
            "#[link=https://dp.example]#{pane_index}:#{pane_unzoomed_width}x#{pane_unzoomed_height}#[nolink]"
        };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = {
            "set-option", "-gw", "tree-mode-preview-format",
            "#[link=https://slot.example]#{window_name}#[nolink]"
        };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    if (mux_finish_startup_config(host->engine) != MUX_OK) { return -1; }
    if (submit_text(host, "source-file /etc/host.conf") != 0) { return -1; }
    {
        int32_t rc = mux_submit_event(host->engine, host->now_ms,
                                      (const uint8_t *)"pane-focus-in", 13);
        host->input_counts[IN_EVENT] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    return 0;
}

static int run_layout_and_clients_section(host_state *host)
{
    section("sessions_and_clients");
    {
        const char *a[] = { "new-session", "-d", "-s", "work", "-n", "main", "-c", "/start/dir" };
        if (submit_cmd(host, 0, 0, a, 8) != 0) { return -1; }
    }
    {
        const char *a[] = { "new-session", "-d", "-s", "grp", "-t", "work" };
        if (submit_cmd(host, 0, 0, a, 6) != 0) { return -1; }
    }
    {
        const char *a[] = { "new-window", "-t", "work", "-n", "second" };
        if (submit_cmd(host, 0, 0, a, 5) != 0) { return -1; }
    }
    {
        const char *a[] = { "select-window", "-t", "work:0" };
        if (submit_cmd(host, 0, 0, a, 3) != 0) { return -1; }
    }
    {
        const char *a[] = { "split-window", "-h", "-t", "work:0" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "new-pane", "-t", "work:0" };
        if (submit_cmd(host, 0, 0, a, 3) != 0) { return -1; }
    }
    host->refuse_next_start = 1;
    {
        const char *a[] = { "split-window", "-v", "-t", "work:0" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "resize-pane", "-Z", "-t", "%0" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "select-pane", "-t", "%0" };
        if (submit_cmd(host, 0, 0, a, 3) != 0) { return -1; }
    }
    {
        const char *a[] = { "server-access", "-ar", "alice" };
        if (submit_cmd(host, 0, 0, a, 3) != 0) { return -1; }
    }
    {
        const char *a[] = { "server-access", "-ar", "bob" };
        if (submit_cmd(host, 0, 0, a, 3) != 0) { return -1; }
    }
    {
        const char *a[] = { "server-access", "-arg", "devs" };
        if (submit_cmd(host, 0, 0, a, 3) != 0) { return -1; }
    }
    {
        const char *a[] = { "server-access", "-l" };
        if (submit_cmd(host, 0, 0, a, 2) != 0) { return -1; }
    }
    if (connect_client(host, "term0", "/dev/pts/0", MUX_CLIENT_TERMINAL, 1, 0,
                       100, 45, MUX_CLIENT_PEER_SERVER_OWNER, 0, NULL) != 0) {
        return -1;
    }
    if (connect_client(host, "ctrl1", "/dev/pts/1", MUX_CLIENT_CONTROL, 0, 0,
                       80, 24, MUX_CLIENT_PEER_CREDENTIALS, 2000, "alice") != 0) {
        return -1;
    }
    {
        int32_t rc = mux_submit_client_attach(host->engine, host->now_ms, 1, 0);
        host->input_counts[IN_CLIENT_ATTACH] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    if (connect_client(host, "denied", "/dev/pts/9", MUX_CLIENT_TERMINAL, 1, 0,
                       80, 24, MUX_CLIENT_PEER_UNKNOWN, 0, NULL) != 0) {
        return -1;
    }
    if (connect_client(host, "term2", "/dev/pts/2", MUX_CLIENT_TERMINAL, 1, 0,
                       80, 24, MUX_CLIENT_PEER_SERVER_OWNER, 0, NULL) != 0) {
        return -1;
    }
    if (connect_client(host, "term3", "/dev/pts/3", MUX_CLIENT_TERMINAL, 1, 0,
                       80, 24, MUX_CLIENT_PEER_SERVER_OWNER, 0, NULL) != 0) {
        return -1;
    }
    {
        const char *a[] = { "suspend-client", "-t", "term2" };
        if (submit_cmd(host, 1, 0, a, 3) != 0) { return -1; }
    }
    {
        const char *a[] = { "detach-client", "-t", "term2" };
        if (submit_cmd(host, 1, 0, a, 3) != 0) { return -1; }
    }
    {
        const char *a[] = { "lock-client", "-t", "term3" };
        if (submit_cmd(host, 1, 0, a, 3) != 0) { return -1; }
    }
    {
        const char *a[] = { "detach-client", "-E", "echo bye", "-t", "term3" };
        if (submit_cmd(host, 1, 0, a, 5) != 0) { return -1; }
    }
    {
        const char *a[] = { "refresh-client", "-l", "-t", "term0" };
        if (submit_cmd(host, 1, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "refresh-client", "-r", "%0:rgb:ffff/0000/0000", "-t", "term0" };
        if (submit_cmd(host, 1, 0, a, 5) != 0) { return -1; }
    }
    {
        int32_t rc = mux_submit_client_resize(host->engine, host->now_ms, 0, 104, 46);
        host->input_counts[IN_CLIENT_RESIZE] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    {
        int32_t rc = mux_submit_client_focus(host->engine, host->now_ms, 0, 1);
        host->input_counts[IN_CLIENT_FOCUS] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    {
        int32_t rc = mux_submit_client_theme(host->engine, host->now_ms, 0,
                                             MUX_CLIENT_THEME_LIGHT);
        host->input_counts[IN_CLIENT_THEME] += 1;
        host->client_theme_counts[MUX_CLIENT_THEME_LIGHT] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    {
        int32_t rc = mux_submit_client_theme(host->engine, host->now_ms, 0,
                                             MUX_CLIENT_THEME_DARK);
        host->input_counts[IN_CLIENT_THEME] += 1;
        host->client_theme_counts[MUX_CLIENT_THEME_DARK] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    {
        const char *a[] = {
            "display-message", "-c", "term0",
            "#[link=https://msg.example]hello-msg#[nolink]"
        };
        if (submit_cmd(host, 1, 0, a, 4) != 0) { return -1; }
    }
    return read_direct_state(host, 0, 0, 0);
}

static int run_pane_io_section(host_state *host)
{
    section("pane_facts_and_io");
    if (push_all_pane_facts(host, 0) != 0) { return -1; }
    if (read_pane_facts_snapshot(host, 0) != 0) { return -1; }
    {
        mux_pane_fact fact;
        static const uint32_t shapes[3] = {
            MUX_CURSOR_SHAPE_DEFAULT, MUX_CURSOR_SHAPE_UNDERLINE, MUX_CURSOR_SHAPE_BAR
        };
        for (size_t i = 0; i < 3; i++) {
            memset(&fact, 0, sizeof fact);
            fact.kind = MUX_PANE_FACT_CURSOR;
            fact.cursor.x = 4;
            fact.cursor.y = 2;
            fact.cursor.visible = 1;
            fact.cursor.shape = shapes[i];
            if (push_pane_fact(host, 0, &fact) != 0) { return -1; }
        }
        static const uint32_t pbars[4] = {
            MUX_PROGRESS_BAR_HIDDEN, MUX_PROGRESS_BAR_ERROR,
            MUX_PROGRESS_BAR_INDETERMINATE, MUX_PROGRESS_BAR_PAUSED
        };
        for (size_t i = 0; i < 4; i++) {
            memset(&fact, 0, sizeof fact);
            fact.kind = MUX_PANE_FACT_PROGRESS_BAR;
            fact.progress_bar.state = pbars[i];
            fact.progress_bar.progress = 50;
            if (push_pane_fact(host, 0, &fact) != 0) { return -1; }
        }
        memset(&fact, 0, sizeof fact);
        fact.kind = MUX_PANE_FACT_KEY_MODES;
        fact.key_modes.cursor_keys = MUX_CURSOR_KEYS_NORMAL;
        fact.key_modes.keypad = MUX_KEYPAD_APPLICATION;
        fact.key_modes.bracketed_paste = MUX_BRACKETED_PASTE_DISABLED;
        fact.key_modes.extended_keys = MUX_EXTENDED_KEYS_STANDARD;
        fact.key_modes.extended_keys_format = MUX_EXTENDED_KEYS_FORMAT_XTERM;
        fact.key_modes.backspace = 0x7f;
        if (push_pane_fact(host, 0, &fact) != 0) { return -1; }

        memset(&fact, 0, sizeof fact);
        fact.kind = MUX_PANE_FACT_KEY_MODES;
        fact.key_modes.cursor_keys = MUX_CURSOR_KEYS_APPLICATION;
        fact.key_modes.keypad = MUX_KEYPAD_NORMAL;
        fact.key_modes.bracketed_paste = MUX_BRACKETED_PASTE_ENABLED;
        fact.key_modes.extended_keys = MUX_EXTENDED_KEYS_MODE2;
        fact.key_modes.extended_keys_format = MUX_EXTENDED_KEYS_FORMAT_CSI_U;
        fact.key_modes.backspace = 0x7f;
        if (push_pane_fact(host, 0, &fact) != 0) { return -1; }
    }
    {
        int32_t rc = mux_submit_pane_activity(host->engine, host->now_ms, 0, host->now_ms);
        host->input_counts[IN_PANE_ACTIVITY] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    {
        int32_t rc = mux_submit_pane_bell(host->engine, host->now_ms, 0, host->now_ms);
        host->input_counts[IN_PANE_BELL] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    {
        static const uint32_t mark_kinds[3] = {
            MUX_SHELL_MARK_PROMPT, MUX_SHELL_MARK_COMMAND_STARTED,
            MUX_SHELL_MARK_COMMAND_FINISHED
        };
        for (size_t i = 0; i < 3; i++) {
            mux_pane_shell_mark mark;
            memset(&mark, 0, sizeof mark);
            mark.kind = mark_kinds[i];
            if (mark.kind == MUX_SHELL_MARK_COMMAND_FINISHED) {
                mark.has_exit_status = 1;
                mark.exit_status = 0;
            }
            int32_t rc = mux_submit_pane_shell_mark(host->engine, host->now_ms, 0, &mark);
            host->input_counts[IN_PANE_SHELL_MARK] += 1;
            host->shell_mark_counts[mark.kind] += 1;
            host->now_ms += 10;
            if (rc != MUX_OK || drain(host) != 0) { return -1; }
        }
    }
    {
        const char *a[] = { "send-keys", "-t", "%0", "hi" };
        if (submit_cmd(host, 1, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "send-keys", "-t", "%0", "-R" };
        if (submit_cmd(host, 1, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "capture-pane", "-p", "-t", "%0" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "capture-pane", "-p", "-R", "-t", "%0" };
        if (submit_cmd(host, 0, 0, a, 5) != 0) { return -1; }
    }
    {
        const char *a[] = { "capture-pane", "-p", "-P", "-t", "%0" };
        if (submit_cmd(host, 0, 0, a, 5) != 0) { return -1; }
    }
    {
        const char *a[] = { "capture-pane", "-p", "-P", "-C", "-t", "%0" };
        if (submit_cmd(host, 0, 0, a, 6) != 0) { return -1; }
    }
    {
        mux_pane_fact alt;
        memset(&alt, 0, sizeof alt);
        alt.kind = MUX_PANE_FACT_ALTERNATE_SCREEN;
        alt.value = MUX_ALT_SCREEN_ALTERNATE;
        if (push_pane_fact(host, 0, &alt) != 0) { return -1; }
        const char *a[] = {
            "capture-pane", "-p", "-a", "-e", "-C", "-H", "-J", "-L", "-F", "-I",
            "-S", "-", "-E", "1", "-t", "%0"
        };
        if (submit_cmd(host, 0, 0, a, 16) != 0) { return -1; }
        host->fail_next_alt_capture = 1;
        const char *aq[] = { "capture-pane", "-p", "-a", "-q", "-t", "%0" };
        if (submit_cmd(host, 0, 0, aq, 6) != 0) { return -1; }
        alt.value = MUX_ALT_SCREEN_NORMAL;
        if (push_pane_fact(host, 0, &alt) != 0) { return -1; }
    }
    {
        const char *a[] = { "clear-history", "-t", "%0" };
        if (submit_cmd(host, 0, 0, a, 3) != 0) { return -1; }
        const char *ah[] = { "clear-history", "-H", "-t", "%0" };
        if (submit_cmd(host, 0, 0, ah, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "resize-pane", "-T", "-t", "%0" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "pipe-pane", "-t", "%0", "cat" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        int32_t rc = mux_submit_pane_pipe_closed(host->engine, host->now_ms, 0);
        host->input_counts[IN_PANE_PIPE_CLOSED] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    {
        const char *open_i[] = { "pipe-pane", "-I", "-t", "%0", "cat" };
        const char *open_io[] = { "pipe-pane", "-IO", "-t", "%0", "cat" };
        const char *close_p[] = { "pipe-pane", "-t", "%0" };
        if (submit_cmd(host, 0, 0, open_i, 5) != 0) { return -1; }
        if (submit_cmd(host, 0, 0, close_p, 3) != 0) { return -1; }
        if (submit_cmd(host, 0, 0, open_io, 5) != 0) { return -1; }
        if (submit_cmd(host, 0, 0, close_p, 3) != 0) { return -1; }
    }
    {
        const char *sb[] = { "set-buffer", "-b", "b0", "buf-line1\nbuf-line2" };
        const char *sv[] = { "save-buffer", "-b", "b0", "/tmp/buf.out" };
        const char *sva[] = { "save-buffer", "-a", "-b", "b0", "/tmp/buf.out" };
        if (submit_cmd(host, 0, 0, sb, 4) != 0) { return -1; }
        if (submit_cmd(host, 0, 0, sv, 4) != 0) { return -1; }
        if (submit_cmd(host, 0, 0, sva, 5) != 0) { return -1; }
    }
    {
        const char *sp[] = { "split-window", "-d", "-t", "work:0", "/bin/echo", "direct" };
        if (submit_cmd(host, 0, 0, sp, 6) != 0) { return -1; }
        uint32_t panes[IDS_CAP];
        size_t n = 0;
        if (mux_read_panes(host->engine, panes, IDS_CAP, &n) != MUX_OK || n == 0) {
            return -1;
        }
        int32_t rc = mux_submit_pane_exited(host->engine, host->now_ms, panes[n - 1],
                                            MUX_PANE_EXIT_SIGNALED, 15);
        host->input_counts[IN_PANE_EXITED] += 1;
        host->pane_exit_counts[MUX_PANE_EXIT_SIGNALED] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    if (connect_client(host, "stdin1", "/dev/pts/4", MUX_CLIENT_TERMINAL, 0, 0,
                       80, 24, MUX_CLIENT_PEER_SERVER_OWNER, 0, NULL) != 0) {
        return -1;
    }
    {
        const char *a[] = { "split-window", "-I", "-t", "work:0" };
        if (submit_cmd(host, 1, 4, a, 4) != 0) { return -1; }
        uint32_t panes[IDS_CAP];
        size_t n = 0;
        if (mux_read_panes(host->engine, panes, IDS_CAP, &n) != MUX_OK || n == 0) {
            return -1;
        }
        uint32_t empty_pane = panes[n - 1];
        int32_t rc = mux_submit_pane_exited(host->engine, host->now_ms, empty_pane,
                                            MUX_PANE_EXIT_EXITED, 0);
        host->input_counts[IN_PANE_EXITED] += 1;
        host->pane_exit_counts[MUX_PANE_EXIT_EXITED] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    if (connect_client(host, "stdin2", "/dev/pts/5", MUX_CLIENT_TERMINAL, 0, 0,
                       80, 24, MUX_CLIENT_PEER_SERVER_OWNER, 0, NULL) != 0) {
        return -1;
    }
    host->hold_next_pane_input = 1;
    {
        const char *a[] = { "split-window", "-I", "-t", "work:0" };
        if (submit_cmd(host, 1, 5, a, 4) != 0) { return -1; }
        uint32_t panes[IDS_CAP];
        size_t n = 0;
        if (mux_read_panes(host->engine, panes, IDS_CAP, &n) != MUX_OK || n == 0) {
            return -1;
        }
        char target_buf[16];
        snprintf(target_buf, sizeof target_buf, "%%%u", (unsigned int)panes[n - 1]);
        const char *kill_a[] = { "kill-pane", "-t", target_buf };
        if (submit_cmd(host, 1, 0, kill_a, 3) != 0) { return -1; }
    }
    {
        const char *a[] = { "select-pane", "-t", "%0" };
        if (submit_cmd(host, 0, 0, a, 3) != 0) { return -1; }
    }
    {
        const char *a[] = {
            "display-message", "-p", "-t", "%0",
            "#{history_all_bytes} #{C:needle} #{C/ri:needle}"
        };
        if (submit_cmd(host, 0, 0, a, 5) != 0) { return -1; }
    }
    {
        const char *a[] = { "show-messages", "-T" };
        if (submit_cmd(host, 0, 0, a, 2) != 0) { return -1; }
    }
    {
        const char *a[] = { "show-messages", "-J" };
        if (submit_cmd(host, 0, 0, a, 2) != 0) { return -1; }
    }
    {
        const char *a[] = { "run-shell", "-E", "echo hi" };
        if (submit_cmd(host, 0, 0, a, 3) != 0) { return -1; }
    }
    {
        const char *a[] = { "if-shell", "true", "set-option -g @ifok yes" };
        if (submit_cmd(host, 0, 0, a, 3) != 0) { return -1; }
    }
    {
        const char *a[] = { "run-shell", "-d", "1", "echo later" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
        uint64_t limit_ms = host->now_ms + 2000;
        int fired = 0;
        for (int i = 0; i < 8; i++) {
            uint64_t at_ms = 0;
            if (mux_deadline(host->engine, &at_ms) != MUX_OK || at_ms > limit_ms) {
                break;
            }
            if (!fired) {
                printf("DEADLINE %llu\n", (unsigned long long)at_ms);
            }
            fired += 1;
            host->now_ms = at_ms;
            int32_t rc = mux_submit_deadline(host->engine, host->now_ms);
            host->input_counts[IN_DEADLINE] += 1;
            host->now_ms += 10;
            if (rc != MUX_OK || drain(host) != 0) { return -1; }
        }
        if (fired == 0) {
            fprintf(stderr, "expected deadline after run-shell -d\n");
            return -1;
        }
    }
    {
        int32_t rc = mux_submit_pane_set_clipboard(host->engine, host->now_ms, 0,
                                                   (const uint8_t *)"osc52-a", 7);
        host->input_counts[IN_PANE_SET_CLIPBOARD] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    {
        int32_t rc = mux_submit_pane_set_clipboard_selection(
            host->engine, host->now_ms, 0, (const uint8_t *)"p", 1,
            (const uint8_t *)"osc52-b", 7);
        host->input_counts[IN_PANE_SET_CLIPBOARD] += 1;
        host->clip_selection_count += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    return 0;
}

static int run_views_and_streaming_section(host_state *host)
{
    section("views_and_streaming");
    {
        const char *a[] = { "set-option", "-g", "status-format[0]", "#(echo stream) #{C:viewneedle}" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        mux_client_view cv;
        uint8_t missing[1024];
        size_t mlen = 0;
        memset(&cv, 0, sizeof cv);
        int32_t rc = mux_build_client_view_with_facts(
            host->engine, host->now_ms, 0, NULL, 0, &cv, missing, sizeof missing, &mlen);
        if (rc != MUX_NEED_FACTS || mlen < 28) {
            fprintf(stderr, "expected MUX_NEED_FACTS from view_with_facts, got %d\n", (int)rc);
            return -1;
        }
        uint32_t q_kind = read_u32_le(missing + 4);
        uint32_t q_pane = read_u32_le(missing + 8);
        uint32_t q_p0 = read_u32_le(missing + 12);
        uint32_t q_p1 = read_u32_le(missing + 16);
        uint32_t q_p2 = read_u32_le(missing + 20);
        uint32_t pat_len = read_u32_le(missing + 24);
        uint8_t pat_copy[64];
        if (pat_len > sizeof pat_copy || mlen < 28u + (size_t)pat_len) {
            return -1;
        }
        if (pat_len > 0) {
            memcpy(pat_copy, missing + 28, (size_t)pat_len);
        }
        mux_pane_fact_answer ans;
        memset(&ans, 0, sizeof ans);
        ans.query.kind = q_kind;
        ans.query.pane_id = q_pane;
        ans.query.param0 = q_p0;
        ans.query.param1 = q_p1;
        ans.query.param2 = q_p2;
        ans.query.pattern.data = pat_len > 0 ? pat_copy : NULL;
        ans.query.pattern.len = (size_t)pat_len;
        ans.value_kind = MUX_FACT_ANSWER_SEARCH;
        ans.has_matched_row = 1;
        ans.matched_row = 3;
        rc = mux_build_client_view_with_facts(
            host->engine, host->now_ms, 0, &ans, 1, &cv, missing, sizeof missing, &mlen);
        if (rc != MUX_OK || mlen != 0) {
            fprintf(stderr, "answered view_with_facts failed: %d\n", (int)rc);
            return -1;
        }
        if (drain(host) != 0) { return -1; }
    }
    {
        const char *a[] = { "refresh-client", "-S", "-t", "term0" };
        if (submit_cmd(host, 1, 0, a, 4) != 0) { return -1; }
    }
    {
        mux_client_view cv;
        uint8_t missing[1024];
        size_t mlen = 0;
        mux_pane_fact_answer ans;
        memset(&cv, 0, sizeof cv);
        memset(&ans, 0, sizeof ans);
        ans.query.kind = MUX_FACT_QUERY_PANE_SEARCH;
        ans.query.pane_id = 0;
        ans.query.param0 = MUX_SEARCH_MATCH_GLOB;
        ans.query.param1 = MUX_SEARCH_CASE_SENSITIVE;
        ans.query.pattern = bytes_of("viewneedle");
        ans.value_kind = MUX_FACT_ANSWER_SEARCH;
        ans.has_matched_row = 1;
        ans.matched_row = 3;
        if (mux_build_client_view_with_facts(
                host->engine, host->now_ms, 0, &ans, 1,
                &cv, missing, sizeof missing, &mlen) != MUX_OK) {
            return -1;
        }
        if (drain(host) != 0) { return -1; }
    }
    {
        const char *a[] = {
            "set-option", "-g", "status-format[0]",
            "#[range=window|0,link=https://st.example]S#[norange,nolink] #{session_name}"
        };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = {
            "display-message", "-c", "term0",
            "#[link=https://msg.example]hello-msg#[nolink]"
        };
        if (submit_cmd(host, 1, 0, a, 4) != 0) { return -1; }
    }
    if (read_base_client_view(host, 0) != 0) { return -1; }
    {
        mux_format_target target;
        mux_pane_fact_answer ans;
        uint8_t out[1024];
        size_t len = 0;
        memset(&target, 0, sizeof target);
        target.has_session = 1;
        target.session_id = 0;
        target.has_window_index = 1;
        target.window_index = 0;
        target.has_pane = 1;
        target.pane_id = 0;
        target.has_client = 1;
        target.client_id = 0;
        memset(&ans, 0, sizeof ans);
        ans.query.kind = MUX_FACT_QUERY_HISTORY_ALL_BYTES;
        ans.query.pane_id = 0;
        ans.value_kind = MUX_FACT_ANSWER_BYTES;
        ans.bytes = bytes_of("4096");
        const char *fmt = "#{session_name}:#{history_all_bytes}";
        int32_t rc = mux_expand_format(host->engine, host->now_ms, &target,
                                       (const uint8_t *)fmt, strlen(fmt),
                                       &ans, 1, out, sizeof out, &len);
        if (rc != MUX_OK || len == 0) { return -1; }
        fputs("EXPAND ", stdout);
        print_escaped(out, len);
        putchar('\n');
    }
    return 0;
}

static int run_input_and_overlays_section(host_state *host)
{
    section("input_and_overlays");
    if (send_key_name(host, 0, "C-b") != 0) { return -1; }
    if (send_key_name(host, 0, ":") != 0) { return -1; }
    if (type_ascii(host, 0, "set-option -g @via_prefix ok") != 0) { return -1; }
    if (send_key_name(host, 0, "Enter") != 0) { return -1; }

    {
        const char *a[] = {
            "command-prompt", "-p", "#[link=https://pr.example]go>#[nolink]",
            "set-option -g @via_prompt %%"
        };
        if (submit_cmd(host, 1, 0, a, 4) != 0) { return -1; }
    }
    if (type_ascii(host, 0, "val") != 0) { return -1; }
    {
        mux_prompt_view pv;
        memset(&pv, 0, sizeof pv);
        if (mux_build_client_prompt_view(host->engine, host->now_ms, 0, 100, &pv) != MUX_OK) {
            return -1;
        }
        if (read_prompt_view_snapshot(host, "client", &pv, 1) != 0) { return -1; }
    }
    if (send_key_name(host, 0, "Enter") != 0) { return -1; }
    {
        const char *a[] = {
            "command-prompt", "-C", "-p", "nf>", "set-option -g @nf %%"
        };
        if (submit_cmd(host, 1, 0, a, 5) != 0) { return -1; }
        if (send_key_name(host, 0, "C-c") != 0) { return -1; }
    }

    if (send_mouse(host, 0, 2, 2, MUX_MOUSE_EVENT_DOWN, MUX_MOUSE_BUTTON_1,
                   MUX_MOUSE_ENCODING_SGR) != 0) { return -1; }
    if (send_mouse(host, 0, 4, 2, MUX_MOUSE_EVENT_DRAG, MUX_MOUSE_BUTTON_1,
                   MUX_MOUSE_ENCODING_SGR) != 0) { return -1; }
    if (send_mouse(host, 0, 4, 2, MUX_MOUSE_EVENT_UP, MUX_MOUSE_BUTTON_1,
                   MUX_MOUSE_ENCODING_SGR) != 0) { return -1; }
    if (send_mouse(host, 0, 3, 2, MUX_MOUSE_EVENT_DOWN, MUX_MOUSE_BUTTON_1,
                   MUX_MOUSE_ENCODING_LEGACY) != 0) { return -1; }
    if (send_mouse(host, 0, 3, 2, MUX_MOUSE_EVENT_UP, MUX_MOUSE_BUTTON_1,
                   MUX_MOUSE_ENCODING_LEGACY) != 0) { return -1; }
    if (send_mouse(host, 0, 3, 2, MUX_MOUSE_EVENT_MOVE, 0,
                   MUX_MOUSE_ENCODING_SGR) != 0) { return -1; }
    if (send_mouse(host, 0, 3, 2, MUX_MOUSE_EVENT_WHEEL_UP, 0,
                   MUX_MOUSE_ENCODING_SGR) != 0) { return -1; }
    if (send_mouse(host, 0, 3, 2, MUX_MOUSE_EVENT_WHEEL_DOWN, 0,
                   MUX_MOUSE_ENCODING_SGR) != 0) { return -1; }
    {
        static const uint32_t extra_buttons[8] = {
            MUX_MOUSE_BUTTON_2, MUX_MOUSE_BUTTON_3, MUX_MOUSE_BUTTON_6,
            MUX_MOUSE_BUTTON_7, MUX_MOUSE_BUTTON_8, MUX_MOUSE_BUTTON_9,
            MUX_MOUSE_BUTTON_10, MUX_MOUSE_BUTTON_11
        };
        for (size_t i = 0; i < 8; i++) {
            if (send_mouse(host, 0, 3, 2, MUX_MOUSE_EVENT_DOWN, extra_buttons[i],
                           MUX_MOUSE_ENCODING_SGR) != 0) { return -1; }
            if (send_mouse(host, 0, 3, 2, MUX_MOUSE_EVENT_UP, extra_buttons[i],
                           MUX_MOUSE_ENCODING_SGR) != 0) { return -1; }
        }
    }
    {
        const char *m_on[] = { "set-option", "-g", "mouse", "on" };
        const char *b_main[] = {
            "bind-key", "-T", "root", "MouseDown2Pane",
            "set-option -g -F @m '#{mouse_word}|#{mouse_line}|#{mouse_hyperlink}'"
        };
        const char *b_mode_em[] = {
            "bind-key", "-T", "copy-mode", "MouseDown2Pane",
            "set-option -g -F @m2 '#{mouse_word}'"
        };
        const char *b_mode_vi[] = {
            "bind-key", "-T", "copy-mode-vi", "MouseDown2Pane",
            "set-option -g -F @m2 '#{mouse_word}'"
        };
        if (submit_cmd(host, 0, 0, m_on, 4) != 0) { return -1; }
        if (submit_cmd(host, 0, 0, b_main, 5) != 0) { return -1; }
        if (submit_cmd(host, 0, 0, b_mode_em, 5) != 0) { return -1; }
        if (submit_cmd(host, 0, 0, b_mode_vi, 5) != 0) { return -1; }
        mux_pane_fact mm;
        memset(&mm, 0, sizeof mm);
        mm.kind = MUX_PANE_FACT_MOUSE_MODES;
        mm.value = 0;
        if (push_pane_fact(host, 0, &mm) != 0) { return -1; }
        const char *cm_q[] = { "copy-mode", "-q", "-t", "%0" };
        if (submit_cmd(host, 0, 0, cm_q, 4) != 0) { return -1; }
        if (send_mouse(host, 0, 3, 20, MUX_MOUSE_EVENT_DOWN, MUX_MOUSE_BUTTON_2,
                       MUX_MOUSE_ENCODING_SGR) != 0) { return -1; }
        if (send_mouse(host, 0, 3, 20, MUX_MOUSE_EVENT_UP, MUX_MOUSE_BUTTON_2,
                       MUX_MOUSE_ENCODING_SGR) != 0) { return -1; }
        host->now_ms += 1000;
        const char *cm[] = { "copy-mode", "-t", "%0" };
        if (submit_cmd(host, 1, 0, cm, 3) != 0) { return -1; }
        if (send_mouse(host, 0, 3, 20, MUX_MOUSE_EVENT_DOWN, MUX_MOUSE_BUTTON_2,
                       MUX_MOUSE_ENCODING_SGR) != 0) { return -1; }
        if (send_mouse(host, 0, 3, 20, MUX_MOUSE_EVENT_UP, MUX_MOUSE_BUTTON_2,
                       MUX_MOUSE_ENCODING_SGR) != 0) { return -1; }
        if (submit_cmd(host, 0, 0, cm_q, 4) != 0) { return -1; }
        mm.value = MUX_MOUSE_MODE_STANDARD | MUX_MOUSE_MODE_BUTTON | MUX_MOUSE_MODE_SGR;
        if (push_pane_fact(host, 0, &mm) != 0) { return -1; }
    }

    {
        const char *a[] = {
            "display-menu", "-c", "term0",
            "-T", "#[link=https://menu.example]Menu#[nolink]",
            "#[link=https://row.example]Pick#[nolink]", "p", "set-option -g @picked yes",
            "",
            "Other", "o", ""
        };
        if (submit_cmd(host, 1, 0, a, 12) != 0) { return -1; }
    }
    if (read_menu_view(host, 0) != 0) { return -1; }
    if (send_key_name(host, 0, "p") != 0) { return -1; }

    {
        const char *a[] = { "display-panes", "-t", "term0" };
        if (submit_cmd(host, 1, 0, a, 3) != 0) { return -1; }
    }
    if (read_display_panes_view(host, 0) != 0) { return -1; }
    {
        mux_view_display_panes dp;
        mux_pane_mode pm;
        memset(&dp, 0, sizeof dp);
        memset(&pm, 0, sizeof pm);
        if (mux_view_display_panes_info(host->engine, &dp) != MUX_OK) { return -1; }
        if (mux_read_pane_mode(host->engine, dp.pane_id, &pm) != MUX_OK
            || pm.top_mode != MUX_PANE_MODE_DISPLAY_PANES) {
            return -1;
        }
        printf("MODE pane=%%%u kind=%u depth=%u\n",
               (unsigned int)dp.pane_id, (unsigned int)pm.top_mode, (unsigned int)pm.depth);
    }
    if (send_key_name(host, 0, "0") != 0) { return -1; }

    {
        const char *a[] = {
            "display-popup", "-c", "term0", "-w", "36", "-h", "10",
            "-T", "#[link=https://pop.example]Pop#[nolink]", "-E", "cat"
        };
        if (submit_cmd(host, 1, 0, a, 11) != 0) { return -1; }
    }
    {
        mux_popup_fact pf;
        memset(&pf, 0, sizeof pf);
        pf.kind = MUX_POPUP_FACT_KEY_MODES;
        pf.key_modes.cursor_keys = MUX_CURSOR_KEYS_NORMAL;
        pf.key_modes.extended_keys_format = MUX_EXTENDED_KEYS_FORMAT_CSI_U;
        if (mux_submit_popup_fact(host->engine, host->now_ms, 0, &pf) != MUX_OK) { return -1; }
        host->input_counts[IN_POPUP_FACT] += 1;
        host->popup_fact_counts[MUX_POPUP_FACT_KEY_MODES] += 1;
        host->now_ms += 10;
        if (drain(host) != 0) { return -1; }

        memset(&pf, 0, sizeof pf);
        pf.kind = MUX_POPUP_FACT_MOUSE_MODES;
        pf.mouse_modes = MUX_MOUSE_MODE_STANDARD | MUX_MOUSE_MODE_SGR;
        if (mux_submit_popup_fact(host->engine, host->now_ms, 0, &pf) != MUX_OK) { return -1; }
        host->input_counts[IN_POPUP_FACT] += 1;
        host->popup_fact_counts[MUX_POPUP_FACT_MOUSE_MODES] += 1;
        host->now_ms += 10;
        if (drain(host) != 0) { return -1; }
    }
    {
        int32_t rc = mux_submit_client_resize(host->engine, host->now_ms, 0, 100, 45);
        host->input_counts[IN_CLIENT_RESIZE] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    if (send_key_name(host, 0, "a") != 0) { return -1; }
    if (read_popup_view(host, 0) != 0) { return -1; }
    {
        const char *a[] = { "display-popup", "-C", "-c", "term0" };
        if (submit_cmd(host, 0, 0, a, 4) != 0) { return -1; }
    }
    {
        const char *a[] = { "display-popup", "-c", "term0", "-k", "-w", "30", "-h", "8", "cat" };
        if (submit_cmd(host, 0, 0, a, 9) != 0) { return -1; }
        int32_t rc = mux_submit_popup_exited(host->engine, host->now_ms, 0,
                                             MUX_PANE_EXIT_EXITED, 0);
        host->input_counts[IN_POPUP_EXITED] += 1;
        host->pane_exit_counts[MUX_PANE_EXIT_EXITED] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
        mux_client_view cv;
        memset(&cv, 0, sizeof cv);
        if (mux_build_client_view(host->engine, host->now_ms, 0, &cv) != MUX_OK) { return -1; }
        mux_fixes fixes;
        uint8_t fbuf[BUFFER_CAP];
        size_t flen = 0;
        memset(&fixes, 0, sizeof fixes);
        int32_t frc = mux_take_fixes(host->engine, &fixes, fbuf, sizeof fbuf, &flen);
        if (frc != MUX_OK || fixes.count == 0) {
            fprintf(stderr, "expected non-empty mux_take_fixes: rc=%d count=%u\n",
                    (int)frc, (unsigned int)fixes.count);
            return -1;
        }
        printf("FIXES count=%u\n", (unsigned int)fixes.count);
        if (send_key_name(host, 0, "q") != 0) { return -1; }
    }
    {
        const char *open_a[] = {
            "display-popup", "-c", "term0", "-w", "24", "-h", "6", "cat"
        };
        const char *close_a[] = { "display-popup", "-C", "-c", "term0" };
        host->hold_next_open_popup = 1;
        host->held_open_popup_id = 0;
        if (submit_cmd(host, 1, 0, open_a, 8) != 0 || host->held_open_popup_id == 0) {
            fprintf(stderr, "B3 case1 open failed held=%llu\n", (unsigned long long)host->held_open_popup_id);
            return -1;
        }
        uint64_t held_ok_id = host->held_open_popup_id;
        if (submit_cmd(host, 0, 0, close_a, 4) != 0) { return -1; }
        int32_t st = mux_complete_popup_opened(host->engine, host->now_ms, held_ok_id);
        if (record_comp(host, COMP_POPUP_OPENED, st, "mux_complete_popup_opened") != 0) {
            return -1;
        }
        if (drain(host) != 0) { return -1; }
        if (mux_complete_popup_opened(host->engine, host->now_ms, held_ok_id) != MUX_ABSENT) {
            fprintf(stderr, "expected MUX_ABSENT after late popup_opened\n");
            return -1;
        }

        host->hold_next_open_popup = 1;
        host->held_open_popup_id = 0;
        if (submit_cmd(host, 1, 0, open_a, 8) != 0 || host->held_open_popup_id == 0) {
            fprintf(stderr, "B3 case2 open failed held=%llu\n", (unsigned long long)host->held_open_popup_id);
            return -1;
        }
        uint64_t held_fail_id = host->held_open_popup_id;
        if (submit_cmd(host, 0, 0, close_a, 4) != 0) { return -1; }
        const char *drop_reason = "popup dropped";
        st = mux_complete_failed(host->engine, host->now_ms, held_fail_id,
                                 (const uint8_t *)drop_reason, strlen(drop_reason));
        if (record_comp(host, COMP_FAILED, st, "mux_complete_failed") != 0) {
            return -1;
        }
        if (drain(host) != 0) { return -1; }
        if (mux_complete_popup_opened(host->engine, host->now_ms, held_fail_id) != MUX_ABSENT) {
            fprintf(stderr, "expected MUX_ABSENT after late popup failed\n");
            return -1;
        }
    }
    return 0;
}

static int run_modes_section(host_state *host)
{
    section("modes");
    {
        const char *c1[] = { "set-option", "-gw", "clock-mode-colour", "red" };
        const char *c2[] = { "set-option", "-gw", "clock-mode-style", "24-with-seconds" };
        const char *c3[] = { "clock-mode", "-t", "%0" };
        if (submit_cmd(host, 0, 0, c1, 4) != 0) { return -1; }
        if (submit_cmd(host, 0, 0, c2, 4) != 0) { return -1; }
        if (submit_cmd(host, 1, 0, c3, 3) != 0) { return -1; }
        mux_pane_clock_settings clk;
        memset(&clk, 0, sizeof clk);
        if (mux_read_pane_clock_settings(host->engine, host->now_ms, 0, &clk) != MUX_OK) {
            return -1;
        }
        printf("CLOCK colour=%d style=%u\n", (int)clk.colour, (unsigned int)clk.style);
        if (send_key_name(host, 0, "q") != 0) { return -1; }
    }
    {
        const char *lk[] = { "list-keys", "-T", "prefix" };
        if (submit_cmd(host, 1, 0, lk, 3) != 0) { return -1; }
        mux_pane_mode pm;
        mux_pane_copy_settings cs;
        memset(&pm, 0, sizeof pm);
        memset(&cs, 0, sizeof cs);
        if (mux_read_pane_mode(host->engine, 0, &pm) != MUX_OK
            || pm.top_mode != MUX_PANE_MODE_VIEW) {
            return -1;
        }
        if (mux_read_pane_copy_settings(host->engine, host->now_ms, 0, &cs) != MUX_OK
            || cs.source != MUX_COPY_SOURCE_VIEW) {
            return -1;
        }
        printf("VIEW_MODE pane=%%0 source=%u\n", (unsigned int)cs.source);
        {
            const char *cd[] = { "send-keys", "-t", "%0", "-X", "cursor-down" };
            if (submit_cmd(host, 1, 0, cd, 5) != 0) { return -1; }
        }
        if (send_key_name(host, 0, "q") != 0) { return -1; }
    }
    {
        const char *mk_em[] = { "set-option", "-gw", "mode-keys", "emacs" };
        const char *cm[] = { "copy-mode", "-t", "%0" };
        const char *sf[] = { "send-keys", "-t", "%0", "-X", "search-forward", "needle" };
        const char *jf[] = { "send-keys", "-t", "%0", "-X", "jump-forward", "z" };
        if (submit_cmd(host, 0, 0, mk_em, 4) != 0) { return -1; }
        if (submit_cmd(host, 1, 0, cm, 3) != 0) { return -1; }
        if (submit_cmd(host, 1, 0, sf, 6) != 0) { return -1; }
        if (submit_cmd(host, 1, 0, jf, 6) != 0) { return -1; }
        mux_pane_copy_settings cs;
        uint8_t buf[BUFFER_CAP];
        size_t len = 0;
        memset(&cs, 0, sizeof cs);
        if (mux_read_pane_copy_settings(host->engine, host->now_ms, 0, &cs) != MUX_OK) {
            return -1;
        }
        printf("COPY source=%u flags=%u", (unsigned int)cs.source, (unsigned int)cs.flags);
        for (uint32_t k = MUX_PANE_COPY_BYTES_SEARCH_TEXT;
             k <= MUX_PANE_COPY_BYTES_POSITION_FORMAT; k++) {
            if (mux_read_pane_copy_bytes(host->engine, 0, k, buf, sizeof buf, &len) != MUX_OK
                || len == 0) {
                fprintf(stderr, "mux_read_pane_copy_bytes(%u) failed\n", (unsigned int)k);
                return -1;
            }
            printf(" c%u=", (unsigned int)k);
            print_escaped(buf, len);
        }
        putchar('\n');
        {
            const char *cap_mode[] = { "capture-pane", "-p", "-M", "-T", "-N", "-t", "%0" };
            const char *np1[] = { "send-keys", "-t", "%0", "-X", "next-prompt" };
            const char *np2[] = { "send-keys", "-t", "%0", "-X", "next-prompt", "-o" };
            const char *sfe[] = { "send-keys", "-F", "-t", "%0", "-X", "search-forward", "a" };
            const char *sbt[] = { "send-keys", "-t", "%0", "-X", "search-backward-text", "b" };
            const char *si1[] = { "send-keys", "-t", "%0", "-X", "search-forward-incremental", "=a" };
            const char *si2[] = { "send-keys", "-t", "%0", "-X", "search-forward-incremental", "+a" };
            const char *si3[] = { "send-keys", "-t", "%0", "-X", "--", "search-forward-incremental", "--", "-a" };
            const char *si4[] = { "send-keys", "-t", "%0", "-X", "search-forward-incremental", "xa" };
            const char *jb[] = { "send-keys", "-t", "%0", "-X", "jump-backward", "y" };
            const char *jtf[] = { "send-keys", "-t", "%0", "-X", "jump-to-forward", "w" };
            const char *jtb[] = { "send-keys", "-t", "%0", "-X", "jump-to-backward", "v" };
            const char *sm_w[] = { "send-keys", "-t", "%0", "-X", "selection-mode", "word" };
            const char *sm_l[] = { "send-keys", "-t", "%0", "-X", "selection-mode", "line" };
            const char *sm_c[] = { "send-keys", "-t", "%0", "-X", "selection-mode", "char" };
            const char *ln_on[] = { "send-keys", "-t", "%0", "-X", "line-numbers-on" };
            const char *ln_off[] = { "send-keys", "-t", "%0", "-X", "line-numbers-off" };
            const char *cd[] = { "send-keys", "-t", "%0", "-X", "cursor-down" };
            if (submit_cmd(host, 0, 0, cap_mode, 7) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, np1, 5) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, np2, 6) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, sfe, 7) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, sbt, 6) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, si1, 6) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, si2, 6) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, si3, 8) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, si4, 6) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, jb, 6) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, jtf, 6) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, jtb, 6) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, sm_w, 6) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, sm_l, 6) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, sm_c, 6) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, ln_on, 5) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, cd, 5) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, ln_off, 5) != 0) { return -1; }
            if (submit_cmd(host, 1, 0, cd, 5) != 0) { return -1; }
        }
        if (send_key_name(host, 0, "q") != 0) { return -1; }
        {
            static const char *const ln_modes[4] = { "default", "absolute", "relative", "hybrid" };
            const char *mk_vi[] = { "set-option", "-gw", "mode-keys", "vi" };
            const char *mk_em[] = { "set-option", "-gw", "mode-keys", "emacs" };
            if (submit_cmd(host, 0, 0, mk_vi, 4) != 0) { return -1; }
            for (size_t i = 0; i < 4; i++) {
                const char *set_ln[] = {
                    "set-option", "-gw", "copy-mode-line-numbers", ln_modes[i]
                };
                const char *cm_other[] = { "copy-mode", "-t", "%0", "-s", "%3" };
                const char *cd[] = { "send-keys", "-t", "%0", "-X", "cursor-down" };
                if (submit_cmd(host, 0, 0, set_ln, 4) != 0) { return -1; }
                if (submit_cmd(host, 1, 0, cm_other, 5) != 0) { return -1; }
                if (submit_cmd(host, 1, 0, cd, 5) != 0) { return -1; }
                if (send_key_name(host, 0, "q") != 0) { return -1; }
            }
            const char *reset_ln[] = { "set-option", "-gw", "copy-mode-line-numbers", "off" };
            if (submit_cmd(host, 0, 0, reset_ln, 4) != 0) { return -1; }
            if (submit_cmd(host, 0, 0, mk_em, 4) != 0) { return -1; }
        }
    }
    return 0;
}

static int run_choosers_section(host_state *host)
{
    section("choosers");
    {
        const char *a[] = {
            "choose-tree", "-t", "%0",
            "-F", "#[link=https://tr.example]#{session_name}#[nolink]"
        };
        if (submit_cmd(host, 1, 0, a, 5) != 0) { return -1; }
    }
    if (send_key_name(host, 0, "f") != 0) { return -1; }
    if (type_ascii(host, 0, "1") != 0) { return -1; }
    if (send_key_name(host, 0, "Enter") != 0) { return -1; }
    if (send_key_name(host, 0, "C-s") != 0) { return -1; }
    if (type_ascii(host, 0, "w") != 0) { return -1; }
    if (send_key_name(host, 0, "Enter") != 0) { return -1; }
    if (send_key_name(host, 0, "t") != 0) { return -1; }
    if (send_key_name(host, 0, "F1") != 0) { return -1; }
    if (read_tree_view_slots_and_help(host, 0) != 0) { return -1; }
    if (send_key_name(host, 0, "F1") != 0) { return -1; }
    if (send_key_name(host, 0, "i") != 0) { return -1; }
    if (read_tree_view_preview_lines(host, 0, "info") != 0) { return -1; }
    if (send_key_name(host, 0, "Enter") != 0) { return -1; }

    {
        const char *a[] = { "choose-buffer", "-t", "%0" };
        if (submit_cmd(host, 1, 0, a, 3) != 0) { return -1; }
    }
    if (read_tree_view_preview_lines(host, 0, "buffer") != 0) { return -1; }
    if (read_tree_view_waiting(host, 0, "none", 0, NULL) != 0) { return -1; }
    {
        uint64_t key = 0;
        if (mux_parse_key((const uint8_t *)"e", 1, &key) != MUX_OK) { return -1; }
        int32_t rc = mux_submit_key(host->engine, host->now_ms, 0, key);
        host->input_counts[IN_KEY] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK) { return -1; }
    }
    if (read_tree_view_waiting(host, 0, "pending", 1, "WAITING FOR EDITOR") != 0) { return -1; }
    if (drain(host) != 0) { return -1; }
    if (read_tree_view_waiting(host, 0, "running", 1, NULL) != 0) { return -1; }
    {
        uint32_t panes[IDS_CAP];
        size_t n = 0;
        if (mux_read_panes(host->engine, panes, IDS_CAP, &n) != MUX_OK || n == 0) {
            return -1;
        }
        uint32_t ed_pane = panes[n - 1];
        int32_t rc = mux_submit_pane_exited(host->engine, host->now_ms, ed_pane,
                                            MUX_PANE_EXIT_EXITED, 0);
        host->input_counts[IN_PANE_EXITED] += 1;
        host->now_ms += 10;
        if (rc != MUX_OK || drain(host) != 0) { return -1; }
    }
    if (read_tree_view_waiting(host, 0, "closed", 0, NULL) != 0) { return -1; }
    if (send_key_name(host, 0, "q") != 0) { return -1; }

    {
        const char *a[] = { "choose-client", "-t", "%0" };
        if (submit_cmd(host, 1, 0, a, 3) != 0) { return -1; }
    }
    if (send_key_name(host, 0, "q") != 0) { return -1; }

    {
        const char *a[] = { "customize-mode", "-t", "%0" };
        if (submit_cmd(host, 1, 0, a, 3) != 0) { return -1; }
    }
    if (send_key_name(host, 0, "C-s") != 0) { return -1; }
    if (type_ascii(host, 0, "default-shell") != 0) { return -1; }
    if (send_key_name(host, 0, "Enter") != 0) { return -1; }
    if (send_key_name(host, 0, "Enter") != 0) { return -1; }
    if (send_key_name(host, 0, "C-a") != 0) { return -1; }
    if (send_key_name(host, 0, "C-k") != 0) { return -1; }
    if (type_ascii(host, 0, "/tmp/bad-shell") != 0) { return -1; }
    if (send_key_name(host, 0, "Enter") != 0) { return -1; }
    if (send_key_name(host, 0, "Enter") != 0) { return -1; }
    if (send_key_name(host, 0, "C-a") != 0) { return -1; }
    if (send_key_name(host, 0, "C-k") != 0) { return -1; }
    if (type_ascii(host, 0, "/bin/zsh") != 0) { return -1; }
    if (send_key_name(host, 0, "Enter") != 0) { return -1; }
    if (send_key_name(host, 0, "q") != 0) { return -1; }

    {
        const char *set_tv[] = { "set-option", "-g", "@tvopt", "#(echo tvjob) #{history_all_bytes}" };
        const char *open_tv[] = { "customize-mode", "-t", "%0", "-f", "#{==:#{option_name},@tvopt}" };
        const char *unset_tv[] = { "set-option", "-gu", "@tvopt" };
        if (submit_cmd(host, 0, 0, set_tv, 4) != 0) { return -1; }
        if (submit_cmd(host, 1, 0, open_tv, 5) != 0) { return -1; }
        if (send_key_name(host, 0, "Down") != 0) { return -1; }
        if (send_key_name(host, 0, "Right") != 0) { return -1; }
        if (send_key_name(host, 0, "Down") != 0) { return -1; }
        if (read_tree_view_with_facts_and_job(host, 0) != 0) { return -1; }
        if (send_key_name(host, 0, "q") != 0) { return -1; }
        if (submit_cmd(host, 0, 0, unset_tv, 3) != 0) { return -1; }
    }

    {
        const char *a[] = { "switch-mode", "-t", "%0" };
        if (submit_cmd(host, 1, 0, a, 3) != 0) { return -1; }
    }
    if (type_ascii(host, 0, "w") != 0) { return -1; }
    if (read_switch_view(host, 0) != 0) { return -1; }
    {
        mux_prompt_view pv;
        memset(&pv, 0, sizeof pv);
        if (mux_build_pane_prompt_view(host->engine, host->now_ms, 0, 100, 45, &pv) != MUX_OK) {
            return -1;
        }
        if (read_prompt_view_snapshot(host, "pane", &pv, 0) != 0) { return -1; }
    }
    if (send_key_name(host, 0, "Escape") != 0) { return -1; }
    return 0;
}

int main(void)
{
    host_state host;
    mux_limits limits;
    mux_startup startup;
    mux_host_info hinfo;
    mux_env_pair env_entry;

    memset(&host, 0, sizeof host);
    host.now_ms = 1700000000000ull;
    host.next_pid = FIRST_PID;

    limits.sessions = 16;
    limits.windows = 32;
    limits.links = 64;
    limits.panes = 64;
    limits.panes_per_window = 16;
    limits.queue_depth = 64;

    env_entry.name = bytes_of("HOST_BOOT");
    env_entry.value = bytes_of("1");
    memset(&startup, 0, sizeof startup);
    startup.shell = bytes_of("/bin/sh");
    startup.editor = bytes_of("vi");
    startup.time_zone = bytes_of("UTC0");
    startup.global_environment = &env_entry;
    startup.global_environment_count = 1;
    startup.has_shell = 1;
    startup.has_editor = 1;
    startup.has_time_zone = 1;

    memset(&hinfo, 0, sizeof hinfo);
    hinfo.host = bytes_of("host.local");
    hinfo.socket_path = bytes_of("/tmp/host.sock");
    hinfo.user = bytes_of("tester");
    hinfo.pid = 4321;
    hinfo.has_pid = 1;
    hinfo.start_time_sec = 1700000000;
    hinfo.has_start_time = 1;
    hinfo.uid = 1000;
    hinfo.has_uid = 1;

    mux_engine *probe = NULL;
    if (mux_engine_create(&limits, &probe) != MUX_OK || probe == NULL) {
        fprintf(stderr, "mux_engine_create failed\n");
        return 1;
    }
    mux_engine_free(probe);

    if (mux_engine_create_with_startup(&limits, &startup, NULL, &host.engine) != MUX_OK) {
        fprintf(stderr, "mux_engine_create_with_startup failed\n");
        return 1;
    }
    if (mux_set_host_info(host.engine, &hinfo) != MUX_OK) {
        fprintf(stderr, "mux_set_host_info failed\n");
        mux_engine_free(host.engine);
        return 1;
    }

    int rc = 0;
    if (rc == 0) { rc = run_startup_section(&host); }
    if (rc == 0) { rc = run_layout_and_clients_section(&host); }
    if (rc == 0) { rc = run_pane_io_section(&host); }
    if (rc == 0) { rc = run_views_and_streaming_section(&host); }
    if (rc == 0) { rc = run_input_and_overlays_section(&host); }
    if (rc == 0) { rc = run_modes_section(&host); }
    if (rc == 0) { rc = run_choosers_section(&host); }

    if (rc == 0) {
        section("teardown");
        if (connect_client(&host, "hup0", "/dev/pts/6", MUX_CLIENT_TERMINAL, 1, 0,
                           80, 24, MUX_CLIENT_PEER_SERVER_OWNER, 0, NULL) != 0) { rc = -1; }
    }
    if (rc == 0) {
        const char *a[] = { "detach-client", "-P", "-t", "hup0" };
        rc = submit_cmd(&host, 1, 0, a, 4);
    }
    if (rc == 0) {
        if (connect_client(&host, "bob0", "/dev/pts/7", MUX_CLIENT_TERMINAL, 1, 0,
                           80, 24, MUX_CLIENT_PEER_CREDENTIALS, 2001, "bob") != 0) { rc = -1; }
    }
    if (rc == 0) {
        const char *a[] = { "server-access", "-d", "bob" };
        rc = submit_cmd(&host, 0, 0, a, 3);
    }
    if (rc == 0) {
        if (connect_client(&host, "susp0", "/dev/pts/8", MUX_CLIENT_TERMINAL, 1, 0,
                           80, 24, MUX_CLIENT_PEER_SERVER_OWNER, 0, NULL) != 0) { rc = -1; }
    }
    if (rc == 0) {
        const char *a[] = { "suspend-client", "-t", "susp0" };
        rc = submit_cmd(&host, 1, 0, a, 3);
    }
    if (rc == 0) {
        int32_t result = mux_submit_client_resume(host.engine, host.now_ms, 8);
        host.input_counts[IN_CLIENT_RESUME] += 1;
        host.now_ms += 10;
        if (result != MUX_OK || drain(&host) != 0) { rc = -1; }
    }
    if (rc == 0) {
        const char *a[] = { "suspend-client", "-t", "susp0" };
        rc = submit_cmd(&host, 1, 0, a, 3);
    }
    if (rc == 0) {
        const char *ns[] = { "new-session", "-d", "-s", "solo" };
        const char *so[] = { "set-option", "-t", "solo", "detach-on-destroy", "on" };
        if (submit_cmd(&host, 0, 0, ns, 4) != 0 || submit_cmd(&host, 0, 0, so, 5) != 0) {
            rc = -1;
        }
    }
    if (rc == 0) {
        uint32_t sids[IDS_CAP], pids[IDS_CAP];
        size_t sn = 0, pn = 0;
        if (mux_read_sessions(host.engine, sids, IDS_CAP, &sn) != MUX_OK || sn == 0
            || mux_read_panes(host.engine, pids, IDS_CAP, &pn) != MUX_OK || pn == 0) {
            rc = -1;
        } else {
            uint32_t solo_sid = sids[0];
            for (size_t i = 1; i < sn; i++) {
                if (sids[i] > solo_sid) { solo_sid = sids[i]; }
            }
            uint32_t solo_pid = pids[pn - 1];
            if (connect_client(&host, "solo0", "/dev/pts/11", MUX_CLIENT_TERMINAL, 1,
                               solo_sid, 80, 24, MUX_CLIENT_PEER_SERVER_OWNER, 0, NULL) != 0) {
                rc = -1;
            }
            if (rc == 0) {
                uint32_t cids[IDS_CAP];
                size_t cn = 0;
                if (mux_read_clients(host.engine, cids, IDS_CAP, &cn) != MUX_OK || cn == 0) {
                    rc = -1;
                } else {
                    uint32_t solo_cid = cids[cn - 1];
                    char pt[16];
                    snprintf(pt, sizeof pt, "%%%u", (unsigned int)solo_pid);
                    const char *smk[] = { "switch-mode", "-k", "-t", pt };
                    if (submit_cmd(&host, 1, solo_cid, smk, 4) != 0) { rc = -1; }
                    if (rc == 0 && send_key_name(&host, solo_cid, "Escape") != 0) { rc = -1; }
                }
            }
        }
    }
    if (rc == 0) {
        uint8_t err_buf[256];
        size_t err_len = 0;
        if (mux_read_pane_fact_bytes(host.engine, 0, 999, err_buf, sizeof err_buf, &err_len)
            != MUX_BAD_ARGUMENT) {
            fprintf(stderr, "expected MUX_BAD_ARGUMENT for invalid pane byte selector\n");
            rc = -1;
        } else if (mux_last_error(host.engine, err_buf, sizeof err_buf, &err_len) != MUX_OK
                   || err_len == 0) {
            fprintf(stderr, "expected non-empty mux_last_error\n");
            rc = -1;
        }
    }
    if (rc == 0) {
        if (!host.client_live[1]) { rc = -1; }
        host.client_live[1] = 0;
        int32_t d1 = mux_submit_client_disconnect(host.engine, host.now_ms, 1);
        host.input_counts[IN_CLIENT_DISCONNECT] += 1;
        host.now_ms += 10;
        if (d1 != MUX_OK || drain(&host) != 0) { rc = -1; }
    }
    if (rc == 0) {
        if (!host.client_live[0]) { rc = -1; }
        host.client_live[0] = 0;
        int32_t d0 = mux_submit_client_disconnect(host.engine, host.now_ms, 0);
        host.input_counts[IN_CLIENT_DISCONNECT] += 1;
        host.now_ms += 10;
        if (d0 != MUX_OK || drain(&host) != 0) { rc = -1; }
    }
    if (rc == 0) {
        const char *ks[] = { "kill-server" };
        rc = submit_cmd(&host, 0, 0, ks, 1);
    }
    if (rc == 0) {
        rc = verify_counts(&host);
    }

    mux_engine_free(host.engine);
    return rc == 0 ? 0 : 1;
}
