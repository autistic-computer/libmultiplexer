use super::cell::Cell;

pub fn is_space(cell: Cell) -> bool {
    cell.len_bytes() == 1 && cell.width() == 1 && cell.single_byte() == Some(b' ')
}

pub fn in_separators(separators: &[u8], cell: Cell) -> bool {
    if cell.len_bytes() != 1 || cell.width() != 1 {
        return false;
    }
    let Some(byte) = cell.single_byte() else {
        return false;
    };
    byte != 0 && separators.contains(&byte)
}

fn cell_is_space(cells: &[Cell], index: usize) -> bool {
    cells.get(index).copied().is_some_and(is_space)
}

fn cell_in_separators(cells: &[Cell], index: usize, separators: &[u8]) -> bool {
    cells
        .get(index)
        .copied()
        .is_some_and(|cell| in_separators(separators, cell))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardWordStyle {
    Emacs,
    Vi,
}

pub fn forward_word(
    cells: &[Cell],
    cursor: u32,
    style: ForwardWordStyle,
    separators: &[u8],
) -> u32 {
    let size = cells.len();
    let mut idx = (cursor as usize).min(size);
    if style == ForwardWordStyle::Emacs {
        while idx != size && cell_is_space(cells, idx) {
            idx += 1;
        }
    }
    if idx == size {
        return u32::try_from(idx).expect("prompt length fits in u32");
    }
    let word_is_separators =
        cell_in_separators(cells, idx, separators) && !cell_is_space(cells, idx);
    loop {
        idx += 1;
        if cell_is_space(cells, idx) {
            if style == ForwardWordStyle::Vi {
                while idx != size && cell_is_space(cells, idx) {
                    idx += 1;
                }
            }
            break;
        }
        if idx == size || word_is_separators != cell_in_separators(cells, idx, separators) {
            break;
        }
    }
    u32::try_from(idx).expect("prompt length fits in u32")
}

pub fn end_word(cells: &[Cell], cursor: u32, separators: &[u8]) -> u32 {
    let size = cells.len();
    let mut idx = (cursor as usize).min(size);
    if idx == size {
        return cursor;
    }
    loop {
        idx += 1;
        if idx == size {
            return u32::try_from(idx).expect("prompt length fits in u32");
        }
        if !cell_is_space(cells, idx) {
            break;
        }
    }
    let word_is_separators = cell_in_separators(cells, idx, separators);
    loop {
        idx += 1;
        if idx == size
            || cell_is_space(cells, idx)
            || word_is_separators != cell_in_separators(cells, idx, separators)
        {
            break;
        }
    }
    u32::try_from(idx - 1).expect("prompt length fits in u32")
}

pub fn backward_word(cells: &[Cell], cursor: u32, separators: &[u8]) -> u32 {
    let mut idx = (cursor as usize).min(cells.len());
    while idx != 0 {
        idx -= 1;
        if !cell_is_space(cells, idx) {
            break;
        }
    }
    let word_is_separators = cell_in_separators(cells, idx, separators);
    while idx != 0 {
        idx -= 1;
        if cell_is_space(cells, idx)
            || word_is_separators != cell_in_separators(cells, idx, separators)
        {
            idx += 1;
            break;
        }
    }
    u32::try_from(idx).expect("prompt length fits in u32")
}

pub fn completion_word_bounds(cells: &[Cell], cursor: u32) -> Option<(u32, u32)> {
    let size = cells.len();
    let idx = (cursor as usize).min(size).saturating_sub(1);
    let mut first = idx;
    while first > 0 && !cell_is_space(cells, first) {
        first -= 1;
    }
    while first < size && cell_is_space(cells, first) {
        first += 1;
    }
    let mut last = idx;
    while last < size && !cell_is_space(cells, last) {
        last += 1;
    }
    while last > 0 && cell_is_space(cells, last) {
        last -= 1;
    }
    if last < size {
        last += 1;
    }
    if last < first {
        return None;
    }
    let first_u32 = u32::try_from(first).expect("prompt length fits in u32");
    let last_u32 = u32::try_from(last).expect("prompt length fits in u32");
    Some((first_u32, last_u32))
}
