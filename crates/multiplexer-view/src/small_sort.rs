use std::cmp::Ordering;

#[inline]
pub(crate) fn sort_unstable_by<T>(slice: &mut [T], mut cmp: impl FnMut(&T, &T) -> Ordering) {
    sort_unstable_by_dyn(slice, &mut cmp);
}

fn insertion_sort_by<T>(slice: &mut [T], cmp: &mut dyn FnMut(&T, &T) -> Ordering) {
    for i in 1..slice.len() {
        let mut j = i;
        while j > 0 && cmp(&slice[j], &slice[j - 1]) == Ordering::Less {
            slice.swap(j - 1, j);
            j -= 1;
        }
    }
}

fn sift_down<T>(
    slice: &mut [T],
    mut root: usize,
    end: usize,
    cmp: &mut dyn FnMut(&T, &T) -> Ordering,
) {
    loop {
        let left = root * 2 + 1;
        if left >= end {
            break;
        }
        let right = left + 1;
        let mut child = left;
        if right < end && cmp(&slice[left], &slice[right]) == Ordering::Less {
            child = right;
        }
        if cmp(&slice[root], &slice[child]) == Ordering::Less {
            slice.swap(root, child);
            root = child;
        } else {
            break;
        }
    }
}

fn sort_unstable_by_dyn<T>(slice: &mut [T], cmp: &mut dyn FnMut(&T, &T) -> Ordering) {
    let n = slice.len();
    if n <= 1 {
        return;
    }
    if n <= 24 {
        insertion_sort_by(slice, cmp);
        return;
    }
    for start in (0..n / 2).rev() {
        sift_down(slice, start, n, cmp);
    }
    for end in (1..n).rev() {
        slice.swap(0, end);
        sift_down(slice, 0, end, cmp);
    }
}
