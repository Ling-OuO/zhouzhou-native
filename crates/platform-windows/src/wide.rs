pub(crate) fn to_wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn copy_wide_z(destination: &mut [u16], value: &str) {
    destination.fill(0);
    if destination.len() <= 1 {
        return;
    }

    let max_units = destination.len() - 1;
    let mut written = 0;
    for character in value.chars() {
        let units = character.len_utf16();
        if written + units > max_units {
            break;
        }
        let mut buffer = [0u16; 2];
        let encoded = character.encode_utf16(&mut buffer);
        destination[written..written + encoded.len()].copy_from_slice(encoded);
        written += encoded.len();
    }
}

pub(crate) fn from_wide_nul(buffer: &[u16]) -> String {
    let end = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

#[cfg(test)]
mod tests {
    use super::{copy_wide_z, from_wide_nul, to_wide_null};

    #[test]
    fn wide_helpers_round_trip_unicode() {
        let wide = to_wide_null("舟粥电台-🔐");
        assert_eq!(wide.last(), Some(&0));
        assert_eq!(from_wide_nul(&wide), "舟粥电台-🔐");
    }

    #[test]
    fn copy_wide_z_truncates_without_splitting_surrogates() {
        let mut destination = [0u16; 4];
        copy_wide_z(&mut destination, "ab🔐cd");
        assert_eq!(destination.last(), Some(&0));
        assert_eq!(from_wide_nul(&destination), "ab");
    }
}
