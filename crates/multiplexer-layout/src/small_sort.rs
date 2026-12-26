use std::cmp::Ordering;

#[inline]
pub(crate) fn sort_unstable<T: Ord>(slice: &mut [T]) {
    sort_unstable_by_dyn(slice, &mut Ord::cmp);
}

#[inline]
pub(crate) fn sort_unstable_by_key<T, K: Ord>(slice: &mut [T], mut key: impl FnMut(&T) -> K) {
    sort_unstable_by_dyn(slice, &mut |a, b| key(a).cmp(&key(b)));
}

#[inline]
pub(crate) fn sort_stable_by_key<T, K: Ord>(slice: &mut [T], mut key: impl FnMut(&T) -> K) {
    sort_stable_by_dyn(slice, &mut |a, b| key(a).cmp(&key(b)));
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

fn sort_stable_by_dyn<T>(slice: &mut [T], cmp: &mut dyn FnMut(&T, &T) -> Ordering) {
    let n = slice.len();
    if n <= 24 {
        insertion_sort_by(slice, cmp);
        return;
    }
    let mid = n / 2;
    sort_stable_by_dyn(&mut slice[..mid], cmp);
    sort_stable_by_dyn(&mut slice[mid..], cmp);
    if cmp(&slice[mid], &slice[mid - 1]) != Ordering::Less {
        return;
    }
    merge_in_place(slice, mid, cmp);
}

fn merge_in_place<T>(slice: &mut [T], mid: usize, cmp: &mut dyn FnMut(&T, &T) -> Ordering) {
    let n = slice.len();
    if mid == 0 || mid == n {
        return;
    }
    if n <= 24 {
        insertion_sort_by(slice, cmp);
        return;
    }
    if cmp(&slice[mid], &slice[mid - 1]) != Ordering::Less {
        return;
    }
    let (l_cut, r_cut) = if mid >= n - mid {
        let l = mid / 2;
        let mut lo = mid;
        let mut hi = n;
        while lo < hi {
            let m = lo + (hi - lo) / 2;
            if cmp(&slice[m], &slice[l]) == Ordering::Less {
                lo = m + 1;
            } else {
                hi = m;
            }
        }
        (l, lo)
    } else {
        let r = mid + (n - mid) / 2;
        let mut lo = 0;
        let mut hi = mid;
        while lo < hi {
            let m = lo + (hi - lo) / 2;
            if cmp(&slice[r], &slice[m]) == Ordering::Less {
                hi = m;
            } else {
                lo = m + 1;
            }
        }
        (lo, r)
    };
    slice[l_cut..r_cut].rotate_left(mid - l_cut);
    let new_mid = l_cut + (r_cut - mid);
    merge_in_place(&mut slice[..new_mid], l_cut, cmp);
    merge_in_place(&mut slice[new_mid..], r_cut - new_mid, cmp);
}
