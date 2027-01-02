//! Purpose:
//! Keeps the session ID a response announces outside the cookie: the value of the `SID` constant
//! and the pair that URL rewriting adds.
//!
//! Called from:
//! - The web prelude, when `session_start()` or `session_regenerate_id()` settles an ID.
//! - `crate::trans_sid`, before the response is sent.
//!
//! Key details:
//! - php-src fixes both in `php_session_reset_id()`. Destroying the session or changing its name
//!   afterwards leaves them alone, so they are stored apart from the current ID.
//! - The settings are read when the ID is settled, not when the page ends.

use elephc_memory_contract::Charge;
use std::cell::RefCell;
use std::ffi::{c_char, CString};

/// What the current request announced.
#[derive(Default)]
struct Published {
    /// Whether `SID` carries the ID; settled by `session_start()`.
    defines_sid: bool,
    /// The value of `SID`, absent until a session started.
    sid: Option<CString>,
    /// The name and ID that URL rewriting adds.
    url: Option<(String, String)>,
    /// What the copies above have charged to `memory_limit`.
    charge: Option<Charge>,
}

thread_local! {
    static PUBLISHED: RefCell<Published> = RefCell::new(Published::default());
}

/// Forgets what the previous request announced.
pub(super) fn reset() {
    PUBLISHED.with(|slot| *slot.borrow_mut() = Published::default());
}

/// Returns the session name and ID that URL rewriting must add to this response.
pub(crate) fn url_pair() -> Option<(String, String)> {
    PUBLISHED.with(|slot| slot.borrow().url.clone())
}

/// Announces the current session ID.
///
/// `source` is 1 when `session_start()` settled an ID that did not come from a cookie, 0 when it
/// came from one, and -1 when a running session changed its ID.
///
/// # Safety
/// Reads the bridge's session state, which only the request thread touches.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_session_publish_id(source: i64) {
    let read = |ptr: *const c_char| super::state::cstr_to_string(ptr);
    let name = read(super::elephc_web_session_get_name());
    let id = read(super::elephc_web_session_get_id());
    let id_in_urls = super::elephc_web_session_get_use_only_cookies() == 0;
    let has_cookie = super::elephc_web_session_get_use_cookies() == 1
        && crate::request_state::request_header_owned("cookie")
            .is_some_and(|cookie| crate::trans_sid::cookie_contains_name(&cookie, &name));
    PUBLISHED.with(|slot| {
        let mut published = slot.borrow_mut();
        if source >= 0 {
            published.defines_sid = source == 1 && id_in_urls;
        }
        published.charge = None;
        // `SID` and the URL pair each hold one copy of the name and the ID.
        let Some(charge) = Charge::new(2 * (name.len() + id.len() + 1)) else {
            published.sid = None;
            published.url = None;
            return;
        };
        published.charge = Some(charge);
        let sid = if published.defines_sid { format!("{name}={id}") } else { String::new() };
        published.sid = Some(CString::new(sid.replace('\0', "")).unwrap_or_default());
        if id_in_urls && !has_cookie && super::elephc_web_session_get_use_trans_sid() == 1 {
            published.url = Some((name, id));
        }
    });
}

/// Returns 1 once a session started in this request, which is when PHP defines `SID`.
#[no_mangle]
pub extern "C" fn elephc_web_session_sid_defined() -> i64 {
    PUBLISHED.with(|slot| i64::from(slot.borrow().sid.is_some()))
}

/// Returns the value of `SID`, valid until the next ID is announced.
#[no_mangle]
pub extern "C" fn elephc_web_session_sid() -> *const c_char {
    PUBLISHED.with(|slot| slot.borrow().sid.as_ref().map_or(c"".as_ptr(), |sid| sid.as_ptr()))
}
