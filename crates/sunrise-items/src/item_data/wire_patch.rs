//! Edits a retained component patch in `DataComponentPatch.DELIMITED_STREAM_CODEC` form without
//! decoding its values.
use sunrise_core::vanilla_bytes::Writer;

/// `patch` without the sets and removals of `kinds`: `Some(None)` when nothing is left, `None` when
/// `patch` is not in the delimited form.
pub(super) fn without(patch: &[u8], kinds: &[i32]) -> Option<Option<Vec<u8>>> {
    let mut rest = patch;
    let (sets, removals) = (varint(&mut rest)?, varint(&mut rest)?);
    let mut kept = Writer::new();
    let mut counts = [0, 0];
    for _ in 0..sets {
        let kind = varint(&mut rest)?;
        let len = usize::try_from(varint(&mut rest)?).ok()?;
        let (value, after) = rest.split_at_checked(len)?;
        rest = after;
        if !kinds.contains(&kind) {
            counts[0] += 1;
            kept.varint(kind);
            kept.byte_array(value);
        }
    }
    for _ in 0..removals {
        let kind = varint(&mut rest)?;
        if !kinds.contains(&kind) {
            counts[1] += 1;
            kept.varint(kind);
        }
    }
    if !rest.is_empty() {
        return None;
    }
    if counts == [0, 0] {
        return Some(None);
    }
    let mut out = Writer::new();
    counts.iter().for_each(|count| out.varint(*count));
    out.bytes(&kept.data);
    Some(Some(out.data))
}

/// `VarInt.read`: at most five bytes.
fn varint(rest: &mut &[u8]) -> Option<i32> {
    let mut value = 0u32;
    for i in 0..5 {
        let (&byte, after) = rest.split_first()?;
        *rest = after;
        value |= u32::from(byte & 0x7F) << (7 * i);
        if byte & 0x80 == 0 {
            return Some(value as i32);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::without;

    #[test]
    fn a_patch_loses_only_the_named_entries() {
        // Sets 1 (two bytes) and 200 (one byte), removes 3 and 200.
        let patch = [2, 2, 1, 2, 7, 8, 200, 1, 1, 9, 3, 200, 1];
        assert_eq!(without(&patch, &[]), Some(Some(patch.to_vec())));
        assert_eq!(
            without(&patch, &[1, 3]),
            Some(Some(vec![1, 1, 200, 1, 1, 9, 200, 1]))
        );
        assert_eq!(
            without(&patch, &[200]),
            Some(Some(vec![1, 1, 1, 2, 7, 8, 3]))
        );
        assert_eq!(without(&patch, &[1, 3, 200]), Some(None));
        assert_eq!(without(&patch[..5], &[1]), None);
        assert_eq!(without(&[0, 0, 0], &[1]), None);
    }
}
