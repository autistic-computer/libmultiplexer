use multiplexer_text::key::{BSPACE, CTRL, META};

use super::cell::{KEY_DC, KEY_DOWN, KEY_END, KEY_HOME, KEY_LEFT, KEY_RIGHT, KEY_UP, VI};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViTranslation {
    Drop { redraw: bool },
    Process { key: u64, redraw: bool },
    Append { key: u64 },
}

pub fn translate_vi_insert(key: u64, cursor: &mut u32, command_mode: &mut bool) -> ViTranslation {
    let ctrl_a = u64::from(b'a') | CTRL;
    let ctrl_c = u64::from(b'c') | CTRL;
    let ctrl_e = u64::from(b'e') | CTRL;
    let ctrl_g = u64::from(b'g') | CTRL;
    let ctrl_h = u64::from(b'h') | CTRL;
    let ctrl_k = u64::from(b'k') | CTRL;
    let ctrl_n = u64::from(b'n') | CTRL;
    let ctrl_p = u64::from(b'p') | CTRL;
    let ctrl_t = u64::from(b't') | CTRL;
    let ctrl_u = u64::from(b'u') | CTRL;
    let ctrl_v = u64::from(b'v') | CTRL;
    let ctrl_w = u64::from(b'w') | CTRL;
    let ctrl_y = u64::from(b'y') | CTRL;
    let ctrl_lbracket = u64::from(b'[') | CTRL;
    let ctrl_left = KEY_LEFT | CTRL;
    let ctrl_right = KEY_RIGHT | CTRL;

    if key == ctrl_a
        || key == ctrl_c
        || key == ctrl_e
        || key == ctrl_g
        || key == ctrl_h
        || key == u64::from(b'\t')
        || key == ctrl_k
        || key == ctrl_n
        || key == ctrl_p
        || key == ctrl_t
        || key == ctrl_u
        || key == ctrl_v
        || key == ctrl_w
        || key == ctrl_y
        || key == u64::from(b'\n')
        || key == u64::from(b'\r')
        || key == ctrl_left
        || key == ctrl_right
        || key == BSPACE
        || key == KEY_DC
        || key == KEY_DOWN
        || key == KEY_END
        || key == KEY_HOME
        || key == KEY_LEFT
        || key == KEY_RIGHT
        || key == KEY_UP
    {
        return ViTranslation::Process { key, redraw: false };
    }
    if key == 0x1b || key == ctrl_lbracket {
        *command_mode = true;
        if *cursor != 0 {
            *cursor -= 1;
        }
        return ViTranslation::Drop { redraw: true };
    }
    ViTranslation::Append { key }
}

pub fn translate_vi_command(key: u64, command_mode: &mut bool) -> ViTranslation {
    let ctrl_lbracket = u64::from(b'[') | CTRL;
    let ctrl_u = u64::from(b'u') | CTRL;

    let mut redraw = false;
    match key {
        BSPACE => {
            return ViTranslation::Process {
                key: KEY_LEFT,
                redraw: false,
            };
        }
        0x41 | 0x49 | 0x43 | 0x73 | 0x61 => {
            *command_mode = false;
            redraw = true;
        }
        0x53 => {
            *command_mode = false;
            return ViTranslation::Process {
                key: ctrl_u,
                redraw: true,
            };
        }
        0x69 => {
            *command_mode = false;
            return ViTranslation::Drop { redraw: true };
        }
        0x1b => return ViTranslation::Drop { redraw: false },
        _ if key == ctrl_lbracket => return ViTranslation::Drop { redraw: false },
        _ => {}
    }

    translate_vi_command_action(key, redraw)
}

fn translate_vi_command_action(key: u64, redraw: bool) -> ViTranslation {
    let ctrl_c = u64::from(b'c') | CTRL;
    let ctrl_h = u64::from(b'h') | CTRL;
    let ctrl_k = u64::from(b'k') | CTRL;
    let ctrl_u = u64::from(b'u') | CTRL;
    let ctrl_y = u64::from(b'y') | CTRL;
    let meta_b = u64::from(b'b') | META;

    let translated = match key {
        0x41 | 0x24 => KEY_END,
        0x49 | 0x30 | 0x5e => KEY_HOME,
        0x43 | 0x44 => ctrl_k,
        0x58 => BSPACE,
        0x62 => meta_b,
        0x42 => u64::from(b'B') | VI,
        0x64 => ctrl_u,
        0x65 => u64::from(b'e') | VI,
        0x45 => u64::from(b'E') | VI,
        0x77 => u64::from(b'w') | VI,
        0x57 => u64::from(b'W') | VI,
        0x70 => ctrl_y,
        0x71 => ctrl_c,
        0x73 | 0x78 | KEY_DC => KEY_DC,
        0x6a | KEY_DOWN => KEY_DOWN,
        0x68 | KEY_LEFT => KEY_LEFT,
        0x61 | 0x6c | KEY_RIGHT => KEY_RIGHT,
        0x6b | KEY_UP => KEY_UP,
        0x0a | 0x0d => key,
        _ if key == ctrl_h || key == ctrl_c => key,
        _ => return ViTranslation::Drop { redraw },
    };
    ViTranslation::Process {
        key: translated,
        redraw,
    }
}
