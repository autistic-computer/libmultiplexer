#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "multiplexer_layout.h"

enum {
    PANES_CAP = 32,
    LAYOUT_STR_CAP = 16384
};

static int verify_pane_records(const mux_layout *layout, const char *step_name,
                               const mux_layout_pane_state *states,
                               size_t states_len, uint32_t zoomed,
                               uint32_t zoomed_pane_id, int has_modal,
                               uint32_t modal_pane_id)
{
    int has_negative = 0;
    size_t zoomed_matches = 0;
    size_t modal_matches = 0;

    for (size_t i = 0; i < states_len; i++) {
        mux_layout_pane_state single_state;
        memset(&single_state, 0xaa, sizeof single_state);
        if (mux_layout_find_pane_state(layout, states[i].id, &single_state) != MUX_OK
            || memcmp(&single_state, &states[i], sizeof single_state) != 0) {
            fprintf(stderr, "%s: mux_layout_find_pane_state mismatch for %u\n",
                    step_name, states[i].id);
            return -1;
        }
        if ((states[i].flags & MUX_LAYOUT_PANE_ZOOMED) != 0) {
            if (zoomed == 0 || states[i].id != zoomed_pane_id) {
                fprintf(stderr, "%s: zoomed flag mismatch on pane %u\n",
                        step_name, states[i].id);
                return -1;
            }
            zoomed_matches++;
        }
        if ((states[i].flags & MUX_LAYOUT_PANE_MODAL) != 0) {
            if (!has_modal || states[i].id != modal_pane_id) {
                fprintf(stderr, "%s: modal flag mismatch on pane %u\n",
                        step_name, states[i].id);
                return -1;
            }
            modal_matches++;
        }
        if (states[i].x < 0 || states[i].y < 0) {
            has_negative = 1;
            mux_layout_pane sentinel;
            memset(&sentinel, 0x55, sizeof sentinel);
            mux_layout_pane check = sentinel;
            if (mux_layout_find_pane(layout, states[i].id, &check)
                    != MUX_LAYOUT_INVALID_POSITION
                || memcmp(&check, &sentinel, sizeof check) != 0) {
                fprintf(stderr, "%s: expected invalid position on pane %u\n",
                        step_name, states[i].id);
                return -1;
            }
        } else {
            mux_layout_pane single;
            memset(&single, 0xaa, sizeof single);
            if (mux_layout_find_pane(layout, states[i].id, &single) != MUX_OK
                || single.id != states[i].id
                || single.x != (uint32_t)states[i].x
                || single.y != (uint32_t)states[i].y
                || single.width != states[i].width
                || single.height != states[i].height
                || single.active != states[i].active
                || single.flags != states[i].flags
                || single.z_index != states[i].z_index
                || single.unzoomed_width != states[i].unzoomed_width
                || single.unzoomed_height != states[i].unzoomed_height) {
                fprintf(stderr, "%s: mux_layout_find_pane mismatch for %u\n",
                        step_name, states[i].id);
                return -1;
            }
        }
    }

    if ((zoomed != 0 && zoomed_matches != 1) || (zoomed == 0 && zoomed_matches != 0)) {
        fprintf(stderr, "%s: unexpected zoomed pane flag count\n", step_name);
        return -1;
    }
    if ((has_modal && modal_matches != 1) || (!has_modal && modal_matches != 0)) {
        fprintf(stderr, "%s: unexpected modal pane flag count\n", step_name);
        return -1;
    }

    mux_layout_pane panes[PANES_CAP];
    size_t panes_len = 999;
    int32_t rc = mux_layout_panes(layout, panes, PANES_CAP, &panes_len);
    if (has_negative) {
        if (rc != MUX_LAYOUT_INVALID_POSITION || panes_len != 999) {
            fprintf(stderr, "%s: mux_layout_panes should reject negative positions\n",
                    step_name);
            return -1;
        }
    } else {
        if (rc != MUX_OK || panes_len != states_len) {
            fprintf(stderr, "%s: mux_layout_panes failed\n", step_name);
            return -1;
        }
        for (size_t i = 0; i < panes_len; i++) {
            if (panes[i].id != states[i].id
                || panes[i].x != (uint32_t)states[i].x
                || panes[i].y != (uint32_t)states[i].y
                || panes[i].width != states[i].width
                || panes[i].height != states[i].height
                || panes[i].active != states[i].active
                || panes[i].flags != states[i].flags
                || panes[i].z_index != states[i].z_index
                || panes[i].unzoomed_width != states[i].unzoomed_width
                || panes[i].unzoomed_height != states[i].unzoomed_height) {
                fprintf(stderr, "%s: mux_layout_panes mismatch for %u\n",
                        step_name, states[i].id);
                return -1;
            }
        }
    }
    return 0;
}

static int print_state(const mux_layout *layout, const char *step_name,
                       uint8_t *v1_copy, size_t *v1_copy_len,
                       uint8_t *v2_copy, size_t *v2_copy_len)
{
    uint32_t width = 0;
    uint32_t height = 0;
    uint32_t pane_count = 0;
    uint32_t zoomed = 0;
    uint32_t zoomed_pane_id = 777;
    uint32_t modal_pane_id = 777;

    if (mux_layout_window_size(layout, &width, &height) != MUX_OK) {
        fprintf(stderr, "%s: mux_layout_window_size failed\n", step_name);
        return -1;
    }
    if (mux_layout_pane_count(layout, &pane_count) != MUX_OK) {
        fprintf(stderr, "%s: mux_layout_pane_count failed\n", step_name);
        return -1;
    }
    if (mux_layout_is_zoomed(layout, &zoomed) != MUX_OK) {
        fprintf(stderr, "%s: mux_layout_is_zoomed failed\n", step_name);
        return -1;
    }
    int32_t zpane_rc = mux_layout_zoomed_pane(layout, &zoomed_pane_id);
    if ((zoomed != 0 && zpane_rc != MUX_OK)
        || (zoomed == 0 && (zpane_rc != MUX_ABSENT || zoomed_pane_id != 777))) {
        fprintf(stderr, "%s: mux_layout_zoomed_pane mismatch\n", step_name);
        return -1;
    }
    int32_t modal_rc = mux_layout_modal_pane(layout, &modal_pane_id);
    if (modal_rc != MUX_OK && (modal_rc != MUX_ABSENT || modal_pane_id != 777)) {
        fprintf(stderr, "%s: mux_layout_modal_pane failed\n", step_name);
        return -1;
    }

    uint32_t order[PANES_CAP];
    size_t order_len = 0;
    if (mux_layout_pane_order(layout, order, PANES_CAP, &order_len) != MUX_OK
        || order_len != pane_count) {
        fprintf(stderr, "%s: mux_layout_pane_order failed\n", step_name);
        return -1;
    }

    uint32_t z_order[PANES_CAP];
    size_t z_order_len = 0;
    if (mux_layout_z_order(layout, z_order, PANES_CAP, &z_order_len) != MUX_OK
        || z_order_len != pane_count) {
        fprintf(stderr, "%s: mux_layout_z_order failed\n", step_name);
        return -1;
    }

    mux_layout_pane_state states[PANES_CAP];
    size_t states_len = 0;
    if (mux_layout_pane_states(layout, states, PANES_CAP, &states_len) != MUX_OK
        || states_len != pane_count) {
        fprintf(stderr, "%s: mux_layout_pane_states failed\n", step_name);
        return -1;
    }

    if (verify_pane_records(layout, step_name, states, states_len, zoomed,
                            zoomed_pane_id, modal_rc == MUX_OK, modal_pane_id) != 0) {
        return -1;
    }

    printf("step %s\n", step_name);
    printf("window %ux%u panes=%u zoomed=%u order=",
           width, height, pane_count, zoomed);
    for (size_t i = 0; i < order_len; i++) {
        if (i > 0) {
            putchar(',');
        }
        printf("%u", order[i]);
    }
    printf(" z=");
    for (size_t i = 0; i < z_order_len; i++) {
        if (i > 0) {
            putchar(',');
        }
        printf("%u", z_order[i]);
    }
    putchar('\n');

    for (size_t i = 0; i < states_len; i++) {
        printf("pane %u %d,%d %ux%u unzoomed=%ux%u active=%u flags=0x%x z=%u\n",
               states[i].id, states[i].x, states[i].y,
               states[i].width, states[i].height,
               states[i].unzoomed_width, states[i].unzoomed_height,
               states[i].active, states[i].flags, states[i].z_index);
    }

    uint8_t v1[LAYOUT_STR_CAP];
    size_t v1_len = 0;
    if (mux_layout_dump_v1(layout, v1, sizeof v1, &v1_len) != MUX_OK) {
        fprintf(stderr, "%s: mux_layout_dump_v1 failed\n", step_name);
        return -1;
    }
    printf("v1 %.*s\n", (int)v1_len, (const char *)v1);
    if (v1_copy != NULL && v1_copy_len != NULL) {
        memcpy(v1_copy, v1, v1_len);
        *v1_copy_len = v1_len;
    }

    uint8_t vis_v1[LAYOUT_STR_CAP];
    size_t vis_v1_len = 0;
    if (mux_layout_dump_visible_v1(layout, vis_v1, sizeof vis_v1, &vis_v1_len) != MUX_OK) {
        fprintf(stderr, "%s: mux_layout_dump_visible_v1 failed\n", step_name);
        return -1;
    }
    printf("vis_v1 %.*s\n", (int)vis_v1_len, (const char *)vis_v1);

    uint8_t v2[LAYOUT_STR_CAP];
    size_t v2_len = 0;
    if (mux_layout_dump_v2(layout, 0, v2, sizeof v2, &v2_len) != MUX_OK) {
        fprintf(stderr, "%s: mux_layout_dump_v2 failed\n", step_name);
        return -1;
    }
    printf("v2 %.*s\n", (int)v2_len, (const char *)v2);
    if (v2_copy != NULL && v2_copy_len != NULL) {
        memcpy(v2_copy, v2, v2_len);
        *v2_copy_len = v2_len;
    }

    uint8_t vis_v2[LAYOUT_STR_CAP];
    size_t vis_v2_len = 0;
    if (mux_layout_dump_visible_v2(layout, 0, vis_v2, sizeof vis_v2, &vis_v2_len) != MUX_OK) {
        fprintf(stderr, "%s: mux_layout_dump_visible_v2 failed\n", step_name);
        return -1;
    }
    printf("vis_v2 %.*s\n", (int)vis_v2_len, (const char *)vis_v2);
    return 0;
}

int main(void)
{
    mux_layout *layout = NULL;
    if (mux_layout_create(80, 24, 0, &layout) != MUX_OK || layout == NULL) {
        fprintf(stderr, "mux_layout_create failed\n");
        return 1;
    }

    uint8_t saved_v1[LAYOUT_STR_CAP];
    size_t saved_v1_len = 0;
    uint8_t saved_v2[LAYOUT_STR_CAP];
    size_t saved_v2_len = 0;
    uint8_t saved_floating_v2[LAYOUT_STR_CAP];
    size_t saved_floating_v2_len = 0;

    if (print_state(layout, "create", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    mux_layout_split_options split_lr = {
        MUX_LAYOUT_AXIS_LEFT_RIGHT,
        MUX_LAYOUT_SIDE_AFTER,
        MUX_LAYOUT_FOCUS_ATTACH,
        {MUX_LAYOUT_SIZE_DEFAULT, 0}
    };
    uint32_t pane1 = 0;
    if (mux_layout_split(layout, 0, &split_lr, &pane1) != MUX_OK || pane1 != 1) {
        fprintf(stderr, "split-lr failed\n");
        goto fail;
    }
    if (print_state(layout, "split-lr", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    mux_layout_split_options split_tb = {
        MUX_LAYOUT_AXIS_TOP_BOTTOM,
        MUX_LAYOUT_SIDE_AFTER,
        MUX_LAYOUT_FOCUS_ATTACH,
        {MUX_LAYOUT_SIZE_CELLS, 10}
    };
    uint32_t pane2 = 0;
    if (mux_layout_split(layout, pane1, &split_tb, &pane2) != MUX_OK || pane2 != 2) {
        fprintf(stderr, "split-tb failed\n");
        goto fail;
    }
    if (print_state(layout, "split-tb", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    mux_layout_split_options split_full = {
        MUX_LAYOUT_AXIS_TOP_BOTTOM,
        MUX_LAYOUT_SIDE_BEFORE,
        MUX_LAYOUT_FOCUS_DETACH,
        {MUX_LAYOUT_SIZE_PERCENT, 25}
    };
    uint32_t pane3 = 0;
    if (mux_layout_split_full(layout, &split_full, &pane3) != MUX_OK || pane3 != 3) {
        fprintf(stderr, "split-full failed\n");
        goto fail;
    }
    if (print_state(layout, "split-full", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_resize_pane(layout, 0, MUX_LAYOUT_AXIS_LEFT_RIGHT, 6) != MUX_OK) {
        fprintf(stderr, "resize-pane failed\n");
        goto fail;
    }
    if (print_state(layout, "resize-pane", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    mux_layout_size target_height = {MUX_LAYOUT_SIZE_CELLS, 8};
    if (mux_layout_resize_pane_to(layout, pane2, MUX_LAYOUT_AXIS_TOP_BOTTOM,
                                  &target_height) != MUX_OK) {
        fprintf(stderr, "resize-pane-to failed\n");
        goto fail;
    }
    if (print_state(layout, "resize-pane-to", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_resize_window(layout, 100, 30) != MUX_OK) {
        fprintf(stderr, "resize-window failed\n");
        goto fail;
    }
    if (print_state(layout, "resize-window", saved_v1, &saved_v1_len, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_swap_panes(layout, 0, pane2, MUX_LAYOUT_FOCUS_ATTACH) != MUX_OK) {
        fprintf(stderr, "swap failed\n");
        goto fail;
    }
    if (print_state(layout, "swap", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_rotate(layout, MUX_LAYOUT_ROTATE_DOWN) != MUX_OK) {
        fprintf(stderr, "rotate failed\n");
        goto fail;
    }
    if (print_state(layout, "rotate", NULL, NULL, saved_v2, &saved_v2_len) != 0) {
        goto fail;
    }

    if (mux_layout_spread(layout, pane1) != MUX_OK) {
        fprintf(stderr, "spread failed\n");
        goto fail;
    }
    if (print_state(layout, "spread", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_select_pane(layout, 0) != MUX_OK) {
        fprintf(stderr, "select-pane failed\n");
        goto fail;
    }
    if (print_state(layout, "select-pane", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    mux_layout_preset_options preset_opts = {
        {MUX_LAYOUT_SIZE_CELLS, 40},
        {MUX_LAYOUT_SIZE_CELLS, 24},
        {MUX_LAYOUT_SIZE_CELLS, 0},
        {MUX_LAYOUT_SIZE_CELLS, 0},
        0
    };
    if (mux_layout_set_preset_options(layout, &preset_opts) != MUX_OK) {
        fprintf(stderr, "set-preset-options failed\n");
        goto fail;
    }
    if (mux_layout_select_preset(layout, MUX_LAYOUT_PRESET_MAIN_VERTICAL) != MUX_OK) {
        fprintf(stderr, "select-preset failed\n");
        goto fail;
    }
    if (print_state(layout, "preset-main-v", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    uint32_t preset_id = 0;
    if (mux_layout_select_next_preset(layout, &preset_id) != MUX_OK
        || preset_id != MUX_LAYOUT_PRESET_MAIN_VERTICAL_MIRRORED) {
        fprintf(stderr, "next-preset failed\n");
        goto fail;
    }
    if (print_state(layout, "next-preset", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_select_previous_preset(layout, &preset_id) != MUX_OK
        || preset_id != MUX_LAYOUT_PRESET_MAIN_VERTICAL) {
        fprintf(stderr, "prev-preset failed\n");
        goto fail;
    }
    if (print_state(layout, "prev-preset", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_select_layout(layout, saved_v1, saved_v1_len) != MUX_OK) {
        fprintf(stderr, "select-v1 failed\n");
        goto fail;
    }
    if (print_state(layout, "select-v1", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_select_layout(layout, saved_v2, saved_v2_len) != MUX_OK) {
        fprintf(stderr, "select-v2 failed\n");
        goto fail;
    }
    if (print_state(layout, "select-v2", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_remove(layout, pane2) != MUX_OK) {
        fprintf(stderr, "remove failed\n");
        goto fail;
    }
    if (print_state(layout, "remove", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    mux_layout_floating_options float_add = {
        {MUX_LAYOUT_SIZE_CELLS, 30},
        {MUX_LAYOUT_SIZE_CELLS, 10},
        {MUX_LAYOUT_POSITION_CELLS, 10},
        {MUX_LAYOUT_POSITION_CELLS, 4},
        MUX_LAYOUT_BORDER_BORDERED,
        MUX_LAYOUT_MODAL_REGULAR,
        MUX_LAYOUT_OVER_ZOOM_HIDE,
        MUX_LAYOUT_FOCUS_ATTACH,
        MUX_LAYOUT_ZOOM_UNZOOM
    };
    uint32_t pane4 = 0;
    if (mux_layout_add_floating_pane(layout, pane3, &float_add, &pane4) != MUX_OK
        || pane4 != 4) {
        fprintf(stderr, "add-floating failed\n");
        goto fail;
    }
    if (print_state(layout, "add-floating", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    mux_layout_floating_move move_neg = {
        {MUX_LAYOUT_POSITION_CELLS, -4},
        {MUX_LAYOUT_POSITION_CELLS, -2},
        0,
        0
    };
    if (mux_layout_move_floating_pane(layout, pane4, &move_neg) != MUX_OK) {
        fprintf(stderr, "move-floating failed\n");
        goto fail;
    }
    if (print_state(layout, "move-floating", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_resize_floating_pane(layout, pane4, MUX_LAYOUT_AXIS_LEFT_RIGHT,
                                        4, MUX_LAYOUT_RESIZE_START) != MUX_OK) {
        fprintf(stderr, "resize-floating failed\n");
        goto fail;
    }
    if (print_state(layout, "resize-floating", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    mux_layout_float_options float_opts = {
        {MUX_LAYOUT_SIZE_CELLS, 24},
        {MUX_LAYOUT_SIZE_CELLS, 8},
        {MUX_LAYOUT_POSITION_CELLS, 40},
        {MUX_LAYOUT_POSITION_CELLS, 6},
        MUX_LAYOUT_BORDER_BORDERED,
        MUX_LAYOUT_FOCUS_ATTACH
    };
    if (mux_layout_float_pane(layout, pane1, &float_opts) != MUX_OK) {
        fprintf(stderr, "float-pane failed\n");
        goto fail;
    }
    if (print_state(layout, "float-pane", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_reorder_floating_pane(layout, pane4, MUX_LAYOUT_Z_FRONT) != MUX_OK) {
        fprintf(stderr, "raise-floating failed\n");
        goto fail;
    }
    if (print_state(layout, "raise-floating", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_retile_pane(layout, pane1, MUX_LAYOUT_FOCUS_ATTACH) != MUX_OK) {
        fprintf(stderr, "retile-pane failed\n");
        goto fail;
    }
    if (print_state(layout, "retile-pane", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_zoom(layout, pane3) != MUX_OK) {
        fprintf(stderr, "zoom failed\n");
        goto fail;
    }
    if (print_state(layout, "zoom", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_unzoom(layout) != MUX_OK) {
        fprintf(stderr, "unzoom failed\n");
        goto fail;
    }
    if (print_state(layout, "unzoom", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_toggle_zoom(layout, pane3) != MUX_OK) {
        fprintf(stderr, "toggle-zoom failed\n");
        goto fail;
    }
    if (print_state(layout, "toggle-zoom", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    mux_layout_split_with_options split_zoomed = {
        MUX_LAYOUT_AXIS_TOP_BOTTOM,
        MUX_LAYOUT_SIDE_AFTER,
        MUX_LAYOUT_SPLIT_TARGET,
        MUX_LAYOUT_FOCUS_ATTACH,
        MUX_LAYOUT_ZOOM_PRESERVE,
        MUX_LAYOUT_BORDER_BORDERED,
        {MUX_LAYOUT_SIZE_DEFAULT, 0}
    };
    uint32_t pane5 = 0;
    if (mux_layout_split_with(layout, pane3, &split_zoomed, &pane5) != MUX_OK
        || pane5 != 5) {
        fprintf(stderr, "split-zoomed failed\n");
        goto fail;
    }
    if (print_state(layout, "split-zoomed", NULL, NULL,
                    saved_floating_v2, &saved_floating_v2_len) != 0) {
        goto fail;
    }

    if (mux_layout_unzoom(layout) != MUX_OK) {
        fprintf(stderr, "unzoom-split failed\n");
        goto fail;
    }
    if (print_state(layout, "unzoom-split", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_place_floating_pane(layout, pane4, MUX_LAYOUT_PLACEMENT_CENTER)
            != MUX_OK) {
        fprintf(stderr, "place-floating failed\n");
        goto fail;
    }
    if (print_state(layout, "place-floating", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    if (mux_layout_select_layout(layout, saved_floating_v2, saved_floating_v2_len)
            != MUX_OK) {
        fprintf(stderr, "select-floating-v2 failed\n");
        goto fail;
    }
    if (print_state(layout, "select-floating-v2", NULL, NULL, NULL, NULL) != 0) {
        goto fail;
    }

    mux_layout_free(layout);
    mux_layout_free(NULL);
    return 0;

fail:
    mux_layout_free(layout);
    return 1;
}
