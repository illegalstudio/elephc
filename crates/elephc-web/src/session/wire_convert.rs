//! Purpose:
//! Converts between one serialized PHP array and the `php` / `php_binary`
//! session formats, so a session is serialized and unserialized as a whole.
//!
//! Called from:
//! - The `--web` prelude's `__elephc_session_encode()` and
//!   `__elephc_session_decode()`, through the C ABI below.
//!
//! Key details:
//! - php-src shares one reference table between every entry of a session: an
//!   object stored under two keys is written once and then as `r:<slot>;`.
//!   Serializing each entry apart would duplicate the object, and a session
//!   written by php would not decode.
//! - The session formats number their values without the enclosing array. The prelude asks the
//!   runtime to serialize and unserialize that array without a reference slot, so the bytes of
//!   each value, `r:` / `R:` slots and `Serializable` payloads included, move unchanged.
//! - Every converted buffer is charged to `memory_limit` before it is allocated.

use super::state::{input_bytes, publish_bytes};
use super::wire_format::{
    skip_serialized_value, walk_session_entries, walk_session_entries_binary,
};
use elephc_memory_contract::{charged_with_capacity, Charged};

/// Largest key a `php_binary` entry can hold (`PS_BIN_MAX`).
const BINARY_KEY_MAX: usize = 127;

/// Reads the decimal number at `pos`, returning it with the position after it.
fn read_number(data: &[u8], pos: usize) -> Option<(usize, usize)> {
    let end = pos + data.get(pos..)?.iter().take_while(|b| b.is_ascii_digit()).count();
    let value = std::str::from_utf8(&data[pos..end]).ok()?.parse().ok()?;
    Some((value, end))
}

/// Rewrites a serialized array with string keys as session entries.
fn array_to_wire(data: &[u8], binary: bool) -> Option<Charged<Vec<u8>>> {
    let (count, brace) = read_number(data, 2)?;
    let mut pos = brace + 2;
    // An entry is never longer than the `s:<len>:"key";value` it comes from.
    let mut out = charged_with_capacity(data.len())?;
    for _ in 0..count {
        let (len, digits_end) = read_number(data, pos + 2)?;
        let key = data.get(digits_end + 2..digits_end.checked_add(2)?.checked_add(len)?)?;
        let value_start = skip_serialized_value(data, pos);
        let value_end = skip_serialized_value(data, value_start);
        if value_end == value_start {
            return None;
        }
        pos = value_end;
        if binary {
            if key.len() > BINARY_KEY_MAX {
                continue;
            }
            out.push(key.len() as u8);
            out.extend_from_slice(key);
        } else {
            out.extend_from_slice(key);
            out.push(b'|');
        }
        out.extend_from_slice(data.get(value_start..value_end)?);
    }
    Some(out)
}

/// Rewrites session data as one serialized array, or returns `None` when any of
/// it is not a well-formed entry.
fn wire_to_array(data: &[u8], binary: bool) -> Option<Charged<Vec<u8>>> {
    let walk = if binary { walk_session_entries_binary } else { walk_session_entries };
    // Sized in a first pass, so the whole array is charged before it is allocated.
    let (mut count, mut size) = (0usize, 0usize);
    let complete = walk(data, &mut |key, value| {
        count += 1;
        size += "s::\"\";".len() + digits(key.len()) + key.len() + value.len();
    });
    if !complete {
        return None;
    }
    let mut out = charged_with_capacity(size + "a::{}".len() + digits(count))?;
    out.extend_from_slice(format!("a:{count}:{{").as_bytes());
    walk(data, &mut |key, value| {
        out.extend_from_slice(format!("s:{}:\"", key.len()).as_bytes());
        out.extend_from_slice(key);
        out.extend_from_slice(b"\";");
        out.extend_from_slice(value);
    });
    out.push(b'}');
    Some(out)
}

/// The number of decimal digits of `number`.
fn digits(number: usize) -> usize {
    number.checked_ilog10().map_or(1, |log| log as usize + 1)
}

/// Publishes the session form (`php`, or `php_binary` when `binary` is not 0) of
/// a serialized array and returns its byte pointer.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_session_array_to_wire(
    data_ptr: *const u8,
    data_len: i64,
    binary: i64,
) -> i64 {
    let wire = array_to_wire(input_bytes(data_ptr, data_len), binary != 0);
    publish_bytes(wire.as_ref().map_or(&[], |bytes| bytes.as_slice()))
}

/// Publishes the serialized array a session payload stands for and returns its
/// byte pointer. Malformed data publishes no byte.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_session_wire_to_array(
    data_ptr: *const u8,
    data_len: i64,
    binary: i64,
) -> i64 {
    let array = wire_to_array(input_bytes(data_ptr, data_len), binary != 0);
    publish_bytes(array.as_ref().map_or(&[], |bytes| bytes.as_slice()))
}

/// Returns 1 when the payload starts with one whole serialized value, which is
/// all the `php_serialize` handler requires of it.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_session_wire_complete(
    data_ptr: *const u8,
    data_len: i64,
) -> i64 {
    i64::from(skip_serialized_value(input_bytes(data_ptr, data_len), 0) > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both formats carry the entries of the array in order.
    #[test]
    fn an_array_becomes_session_entries_and_back() {
        let array = br#"a:2:{s:1:"a";i:1;s:2:"bc";a:1:{i:0;s:3:"r:1";}}"#;
        let php = array_to_wire(array, false).unwrap().into_parts().0;
        assert_eq!(php, br#"a|i:1;bc|a:1:{i:0;s:3:"r:1";}"#);
        assert_eq!(wire_to_array(&php, false).unwrap().as_slice(), array);
        let binary = array_to_wire(array, true).unwrap().into_parts().0;
        assert_eq!(binary, b"\x01ai:1;\x02bca:1:{i:0;s:3:\"r:1\";}");
        assert_eq!(wire_to_array(&binary, true).unwrap().as_slice(), array);
    }

    /// Values move byte for byte: back-reference slots are numbered without the enclosing array
    /// on both sides, and a `Serializable` payload stays what its class wrote.
    #[test]
    fn values_are_copied_unchanged() {
        let array = br#"a:3:{s:1:"a";O:1:"T":1:{s:4:"r:9;";d:1.5;}s:1:"b";r:1;s:1:"c";C:1:"S":4:{r:1;}}"#;
        let php = array_to_wire(array, false).unwrap().into_parts().0;
        assert_eq!(php, br#"a|O:1:"T":1:{s:4:"r:9;";d:1.5;}b|r:1;c|C:1:"S":4:{r:1;}"#);
        assert_eq!(wire_to_array(&php, false).unwrap().as_slice(), array);
    }

    /// Data that is not entirely made of entries is refused (php-src bug72562,
    /// bug73529), and an empty session is an empty array.
    #[test]
    fn malformed_session_data_is_refused() {
        assert!(wire_to_array(b"foo", false).is_none());
        assert!(wire_to_array(b"a|i:1;b", false).is_none());
        assert!(wire_to_array(b"a|i:1", false).is_none());
        assert!(wire_to_array(b"\x01xi:1;\x02y", true).is_none());
        assert!(wire_to_array(br#"a:1:{s:3:"foo";s:3:"bar";}"#, false).is_none());
        assert_eq!(wire_to_array(b"", false).unwrap().as_slice(), b"a:0:{}");
    }

    /// `php_binary` leaves out a key that does not fit its length byte.
    #[test]
    fn php_binary_skips_long_keys() {
        let key = "k".repeat(128);
        let array = format!("a:2:{{s:128:\"{key}\";i:1;s:1:\"a\";i:2;}}");
        assert_eq!(array_to_wire(array.as_bytes(), true).unwrap().as_slice(), b"\x01ai:2;");
    }

    /// The converted buffers are charged while they live, and a refused charge converts nothing.
    #[test]
    fn conversions_are_charged_to_the_memory_limit() {
        use elephc_memory_contract::fake;
        fake::reset();
        let array = br#"a:1:{s:1:"a";i:1;}"#;
        let php = array_to_wire(array, false).unwrap();
        assert_eq!(fake::live(), array.len() as u64);
        let back = wire_to_array(&php, false).unwrap();
        assert_eq!(fake::live(), 2 * array.len() as u64);
        drop((php, back));
        assert_eq!(fake::live(), 0);
        fake::set_limit(4);
        assert!(array_to_wire(array, false).is_none());
        assert!(wire_to_array(b"a|i:1;", false).is_none());
        fake::reset();
    }
}
