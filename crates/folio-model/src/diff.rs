//! A small sequence diff, used to turn a new inline value into the fewest
//! deletions and insertions against the stored one.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Keep,
    Delete,
    Insert,
}

/// Above this many table cells the middle is replaced wholesale.
const MAX_CELLS: usize = 1 << 20;

pub(crate) fn diff<T: PartialEq>(old: &[T], new: &[T]) -> Vec<Op> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old_rest, new_rest) = (&old[prefix..], &new[prefix..]);
    let suffix = old_rest.iter().rev().zip(new_rest.iter().rev()).take_while(|(a, b)| a == b).count();
    let old_mid = &old_rest[..old_rest.len() - suffix];
    let new_mid = &new_rest[..new_rest.len() - suffix];

    let mut ops = vec![Op::Keep; prefix];
    middle(old_mid, new_mid, &mut ops);
    ops.extend(std::iter::repeat_n(Op::Keep, suffix));
    ops
}

fn middle<T: PartialEq>(old: &[T], new: &[T], ops: &mut Vec<Op>) {
    let (n, m) = (old.len(), new.len());
    if n == 0 || m == 0 || n.saturating_mul(m) > MAX_CELLS {
        ops.extend(std::iter::repeat_n(Op::Delete, n));
        ops.extend(std::iter::repeat_n(Op::Insert, m));
        return;
    }
    // lcs[i][j] is the longest common subsequence of old[i..] and new[j..].
    let width = m + 1;
    let mut lcs = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i * width + j] = if old[i] == new[j] {
                lcs[(i + 1) * width + j + 1] + 1
            } else {
                lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if old[i] == new[j] {
            ops.push(Op::Keep);
            i += 1;
            j += 1;
        } else if lcs[(i + 1) * width + j] >= lcs[i * width + j + 1] {
            ops.push(Op::Delete);
            i += 1;
        } else {
            ops.push(Op::Insert);
            j += 1;
        }
    }
    ops.extend(std::iter::repeat_n(Op::Delete, n - i));
    ops.extend(std::iter::repeat_n(Op::Insert, m - j));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(old: &str, new: &str) -> (String, usize) {
        let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
        let (mut i, mut j, mut out, mut kept) = (0, 0, String::new(), 0);
        for op in diff(&a, &b) {
            match op {
                Op::Keep => {
                    assert_eq!(a[i], b[j]);
                    out.push(a[i]);
                    i += 1;
                    j += 1;
                    kept += 1;
                }
                Op::Delete => i += 1,
                Op::Insert => {
                    out.push(b[j]);
                    j += 1;
                }
            }
        }
        assert_eq!((i, j), (a.len(), b.len()));
        (out, kept)
    }

    #[test]
    fn keeps_the_longest_common_subsequence() {
        assert_eq!(apply("**bold*", "bold"), ("bold".into(), 4));
        assert_eq!(apply("abc", "abc"), ("abc".into(), 3));
        assert_eq!(apply("", "abc"), ("abc".into(), 0));
        assert_eq!(apply("abc", ""), (String::new(), 0));
        assert_eq!(apply("a-b-c", "abc"), ("abc".into(), 3));
        assert_eq!(apply("xaby", "aXb"), ("aXb".into(), 2));
    }
}
