use std::cmp::Ordering;

#[inline]
pub(crate) fn sort_unstable<T: Ord>(slice: &mut [T]) {
    sort_unstable_by_dyn(slice, &mut Ord::cmp);
}

#[inline]
pub(crate) fn sort_unstable_by<T>(slice: &mut [T], mut cmp: impl FnMut(&T, &T) -> Ordering) {
    sort_unstable_by_dyn(slice, &mut cmp);
}

#[inline]
pub(crate) fn sort_unstable_by_key<T, K: Ord>(slice: &mut [T], mut key: impl FnMut(&T) -> K) {
    sort_unstable_by_dyn(slice, &mut |a, b| key(a).cmp(&key(b)));
}

#[inline]
pub(crate) fn sort_stable<T: Ord>(slice: &mut [T]) {
    sort_stable_by_dyn(slice, &mut Ord::cmp);
}

#[inline]
pub(crate) fn sort_stable_by<T>(slice: &mut [T], mut cmp: impl FnMut(&T, &T) -> Ordering) {
    sort_stable_by_dyn(slice, &mut cmp);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_and_unstable_match_std_across_sizes_and_duplicates() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as u32
        };
        for len in [0, 1, 2, 3, 7, 16, 24, 25, 26, 47, 64, 127, 257] {
            for modulus in [1u32, 2, 5, 17, 1024] {
                let input: Vec<(u32, usize)> =
                    (0..len).map(|idx| (next() % modulus, idx)).collect();
                let mut std_stable = input.clone();
                std_stable.sort_by_key(|&(k, _)| k);
                let mut ours_stable = input.clone();
                sort_stable_by_key(&mut ours_stable, |&(k, _)| k);
                assert_eq!(ours_stable, std_stable);

                let mut std_unstable: Vec<u32> = input.iter().map(|&(k, _)| k).collect();
                std_unstable.sort_unstable();
                let mut ours_unstable: Vec<u32> = input.iter().map(|&(k, _)| k).collect();
                sort_unstable(&mut ours_unstable);
                assert_eq!(ours_unstable, std_unstable);
            }
        }
    }
}
