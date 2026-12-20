//! `vcard-lite`: a small, lenient vCard reader and writer.
//!
//! Reads vCard 2.1, 3.0 and 4.0 (including everything Apple Contacts exports) and
//! writes 3.0 and 4.0. The data model is deliberately thin: a card is a list of
//! properties whose values stay in their escaped text form, so nothing is lost when
//! a card is read and written again. Interpreting values (names, addresses, labels)
//! is left to the caller; [`unescape_text`], [`split_structured`], [`split_list`] and
//! [`decode_binary`] help with that.
//!
//! ```
//! let cards = vcard_lite::parse(b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Erika\r\nEND:VCARD\r\n").unwrap();
//! assert_eq!(cards[0].get("FN").map(|p| p.value.as_str()), Some("Erika"));
//! let text = vcard_lite::write_v4(&cards[0]);
//! assert!(text.starts_with("BEGIN:VCARD\r\nVERSION:4.0\r\n"));
//! ```
#![forbid(unsafe_code)]

mod binary;
mod model;
mod parse;
mod text;
mod write;

pub use binary::{decode_binary, encode_base64};
pub use model::{Param, Property, VCard};
pub use parse::{parse, ParseError};
pub use text::{escape_text, split_list, split_structured, unescape_text};
pub use write::{write, write_all, write_v3, write_v4, Version};
